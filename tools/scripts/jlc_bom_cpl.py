# -*- coding: utf-8 -*-
"""
生成嘉立创 SMT 贴片用的 BOM 与 CPL 坐标文件
============================================

依据嘉立创 DFM 格式规范：
  BOM 必需列  Comment / Designator / Footprint（+ Quantity / 嘉立创元件编号）
  CPL 必需列  Designator / Mid X / Mid Y / Layer / Rotation

关键处理
--------
* 坐标 Y 翻转：KiCad 的 PosY 是负值（Y 向下），嘉立创要求 Y 向上为正
  -> MidY = PCB_H + PosY
* 排除插件件（J1 OBD 公头、Y1 HC-49S）、无实体焊盘（J5 pogo）、DNP（Y2）
* 位号范围展开（R33-R35 -> R33,R34,R35），保证 Quantity 与实际位号数一致
* 旋转角归一化到 0~360

用法
----
    python tools/scripts/jlc_bom_cpl.py

输出
----
    releases/v1.2/jlc/Arctic603_BOM_V1.2.csv
    releases/v1.2/jlc/Arctic603_CPL_V1.2.csv
    releases/v1.2/Arctic603_V1.2_jlcpcb_smt.zip
"""
import csv
import os
import re
import sys
import zipfile

# 项目根 = 本文件的上三级
PRJ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
REL = os.path.join(PRJ, "releases", "v1.2")
OUTDIR = os.path.join(REL, "jlc")

PCB_H = 45.1          # 板高 mm，用于 Y 翻转
PCB_W = 105.1

# 排除：THT 插件 / 无实体焊盘 / DNP
EXCLUDE = {"J1", "J5", "Y1", "Y2"}
EXCLUDE_WHY = {
    "J1": "THT 插件（OBD-II 16P 公头），需手工焊",
    "J5": "PCB 焊盘（SWD pogo），无实体元件",
    "Y1": "THT 插件（HC-49S 立式晶振），需手工焊",
    "Y2": "DNP（32.768kHz 两脚悬空，RTC 不可用）",
}

# 嘉立创元件编号（只填 BOM.md 中明确给出的，其余留空避免错配）
LCSC = {
    "U1": "C8345",
    "U2,U3": "C5329491",
    "U4": "C25273",
    "U5": "C109528",
    "U7": "C44377",
    "U9": "C2926676",
    "U10": "C7519",
}

# KiCad 封装 -> 嘉立创常用封装名
FP_MAP = {
    "C_0805_2012Metric": "0805",
    "C_1206_3216Metric": "1206",
    "C_1210_3225Metric": "1210",
    "R_0805_2012Metric": "0805",
    "LED_0805_2012Metric": "LED-0805",
    "D_SMB": "SMB",
    "D_SMA": "SMA",
    "D_SMC": "SMC",
    "SOIC-8_3.9x4.9mm_P1.27mm": "SOP-8",
    "SO-8_3.9x4.9mm_P1.27mm": "SOP-8",
    "SOIC-16W_7.5x10.3mm_P1.27mm": "SOIC-16W",
    "LQFP-64_10x10mm_P0.5mm": "LQFP-64",
    "TI_SO-PowerPAD-8_ThermalVias": "SO-PowerPAD-8",
    "SOT-223-3_TabPin2": "SOT-223",
    "L_Changjiang_FXL0630": "FXL0630",
    "ESP32-C3-WROOM-02U": "ESP32-C3-WROOM",
    "USB_C_Receptacle_HRO_TYPE-C-31-M-12": "Type-C-31-M-12",
    "SW_Tactile_SPST_NO_Straight_CK_PTS636Sx25SMTRLFS": "SW-6x3.5",
}


def short_fp(fp):
    name = fp.split(":")[-1]
    return FP_MAP.get(name, name)


def expand_refs(s):
    """R33-R35 -> R33,R34,R35（嘉立创要求 Quantity 与实际位号数一致）"""
    out = []
    for part in s.split(","):
        part = part.strip()
        if not part:
            continue
        m = re.match(r"^([A-Za-z]+)(\d+)-(?:[A-Za-z]+)?(\d+)$", part)
        if m:
            pre, a, b = m.group(1), int(m.group(2)), int(m.group(3))
            out.extend("%s%d" % (pre, i) for i in range(a, b + 1))
        else:
            out.append(part)
    return out


def load_csv(path):
    with open(path, encoding="utf-8-sig") as f:
        return list(csv.DictReader(f))


def main():
    os.makedirs(OUTDIR, exist_ok=True)

    bom_src = os.path.join(PRJ, "fab", "bom", "Arctic603-bom.csv")
    pos_src = os.path.join(PRJ, "fab", "pos", "Arctic603-pos.csv")
    for p in (bom_src, pos_src):
        if not os.path.exists(p):
            print("ERROR: 找不到 %s（请先跑 tools/export_v12.ps1 导出）" % p)
            return 1

    # ---------------- BOM ----------------
    bom_out = os.path.join(OUTDIR, "Arctic603_BOM_V1.2.csv")
    skipped = []
    with open(bom_out, "w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Comment", "Designator", "Footprint", "Quantity", "嘉立创元件编号"])
        for r in load_csv(bom_src):
            refs = expand_refs(r["Refs"])
            if all(x in EXCLUDE for x in refs):
                skipped.append((r["Refs"], r["Value"], EXCLUDE_WHY.get(refs[0], "")))
                continue
            keep = [x for x in refs if x not in EXCLUDE]
            w.writerow([
                r["Value"],
                ",".join(keep),
                short_fp(r["Footprint"]),
                len(keep),
                LCSC.get(r["Refs"], ""),
            ])

    # ---------------- CPL ----------------
    cpl_out = os.path.join(OUTDIR, "Arctic603_CPL_V1.2.csv")
    n_top = n_bot = 0
    with open(cpl_out, "w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Designator", "Mid X", "Mid Y", "Layer", "Rotation"])
        for r in sorted(load_csv(pos_src), key=lambda x: x["Ref"]):
            ref = r["Ref"]
            if ref in EXCLUDE:
                continue
            x = float(r["PosX"])
            y = PCB_H + float(r["PosY"])          # Y 翻转
            rot = float(r["Rot"]) % 360
            layer = "B" if r["Side"].lower() == "bottom" else "T"
            n_top += layer == "T"
            n_bot += layer == "B"
            w.writerow([ref, "%.3f" % x, "%.3f" % y, layer, "%.0f" % rot])

    # ---------------- 打包 ----------------
    zip_out = os.path.join(REL, "Arctic603_V1.2_jlcpcb_smt.zip")
    if os.path.exists(zip_out):
        os.remove(zip_out)
    with zipfile.ZipFile(zip_out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for sub, arc in (("gerber", "gerber/"), ("drill", "drill/")):
            d = os.path.join(PRJ, "fab", sub)
            for n in sorted(os.listdir(d)):
                z.write(os.path.join(d, n), arc + n)
        z.write(bom_out, "Arctic603_BOM_V1.2.csv")
        z.write(cpl_out, "Arctic603_CPL_V1.2.csv")
        rd = os.path.join(PRJ, "docs", "JLC_SMT_ORDER.md")
        if os.path.exists(rd):
            z.write(rd, "README_嘉立创SMT下单说明.md")

    # ---------------- 报告 ----------------
    bom_total = sum(int(x["Quantity"]) for x in load_csv(bom_out))
    cpl_total = n_top + n_bot
    print("PCB %.1f x %.1f mm" % (PCB_W, PCB_H))
    print("BOM: %s" % bom_out)
    print("CPL: %s" % cpl_out)
    print("ZIP: %s (%.0f KB)" % (zip_out, os.path.getsize(zip_out) / 1024))
    print("CPL  Top=%d  Bottom=%d  Total=%d" % (n_top, n_bot, cpl_total))
    print("一致性: BOM Quantity 合计=%d  CPL 行数=%d  -> %s"
          % (bom_total, cpl_total, "OK" if bom_total == cpl_total else "MISMATCH"))
    print("")
    print("已排除：")
    for a, b, c in skipped:
        print("  %-10s %-14s %s" % (a, b, c))
    return 0 if bom_total == cpl_total else 2


if __name__ == "__main__":
    sys.exit(main())