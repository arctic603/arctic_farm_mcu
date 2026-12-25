# -*- coding: utf-8 -*-
"""
生成嘉立创 SMT 贴片用的 BOM 与 CPL 坐标文件（V1.3）
====================================================

依据嘉立创 DFM 格式规范：
  BOM 必需列  Comment / Designator / Footprint（+ Quantity / 嘉立创元件编号）
  CPL 必需列  Designator / Mid X / Mid Y / Layer / Rotation

关键处理
--------
* 坐标 Y 翻转：KiCad 的 PosY 向下，嘉立创要求向上为正 -> MidY = PCB_H + PosY
* 排除插件件（J1 OBD 公头、Y1 HC-49S）、无实体焊盘（J5/J6 pogo、J7 焊锡跳线）、DNP（Y2）
* 位号范围展开（R33-R35 -> R33,R34,R35）
* 所有嘉立创元件编号均逐项在立创商城核实（2026-12-25）

用法
----
    python tools/scripts/jlc_bom_cpl.py

输出
----
    releases/v1.3/jlc/Arctic603_BOM_V1.3.csv
    releases/v1.3/jlc/Arctic603_CPL_V1.3.csv
    releases/v1.3/Arctic603_V1.3_jlcpcb_smt.zip
"""
import csv
import os
import re
import sys
import zipfile

PRJ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
REL = os.path.join(PRJ, "releases", "v1.3")
OUTDIR = os.path.join(REL, "jlc")
VER = "V1.3"

PCB_H = 45.1
PCB_W = 105.1

EXCLUDE = {"J1", "J5", "J6", "J7", "Y1", "Y2"}
EXCLUDE_WHY = {
    "J1": "THT 插件（OBD-II 16P 公头），需手工焊",
    "J5": "PCB 焊盘（SWD pogo），无实体元件",
    "J6": "PCB 焊盘（+3V3/NRST/BOOT0 pogo），无实体元件",
    "J7": "2 焊盘焊锡跳线，无实体元件",
    "Y1": "THT 插件（HC-49S 立式晶振），需手工焊",
    "Y2": "DNP（32.768kHz 悬空）",
}

# 按 (Value, 嘉立创封装) 索引，经过立创商城逐项核实
LCSC = {
    ("100nF", "0805"): "C49678",
    ("22pF", "0805"): "C2181057",
    ("4.7uF", "0805"): "C98195",
    ("2.2uF/100V", "1210"): "C338133",
    ("22uF", "0805"): "C45783",
    ("100uF", "1206"): "C2911415",
    ("6.8nF", "0805"): "C2224024",
    ("39pF", "0805"): "C107117",
    ("10uF", "0805"): "C33546010",
    ("220uF", "1206"): "C5357184",
    ("10uF", "1206"): "C5449000",
    ("1n", "0805"): "C726579",
    ("100nF", "0402"): "C343042",
    ("SMBJ33A", "SMB"): "C353366",
    ("SS36", "SMA"): "C86927",
    ("B560C", "SMC"): "C6807784",
    ("1.5A/72V", "1206"): "C2924986",
    ("10uH/3A", "FXL0630"): "C132141",
    ("PWR", "LED-0805"): "C497948",
    ("CAN1", "LED-0805"): "C84256",
    ("CAN2", "LED-0805"): "C2296",
    ("BT", "LED-0805"): "C389525",
    ("120R", "0805"): "C103955",
    ("1k", "0805"): "C881062",
    ("510R", "0805"): "C25317",
    ("100k", "0805"): "C702859",
    ("10k", "0805"): "C859140",
    ("33k", "0805"): "C334972",
    ("53.6k", "0805"): "C21398",
    ("10.2k", "0805"): "C5140218",
    ("300k", "0805"): "C137448",
    ("51.1k", "0805"): "C17731",
    ("162k", "0805"): "C17486",
    ("13k", "0805"): "C101940",
    ("5.1k", "0805"): "C702837",
    ("1M", "0805"): "C229154",
    ("10k", "0402"): "C60489",
    ("20k", "0805"): "C114233",
    ("FAULT_INJ", "SW-6x3.5"): "C319341",
    ("B3U-1000P", "SW-3x2.5"): "C49234121",
    ("STM32F105RCT6", "LQFP-64"): "C8345",
    ("TJA1051T/3", "SOP-8"): "C38695",
    ("SN65HVD1782", "SOP-8"): "C183092",
    ("L9637D", "SOP-8"): "C153038",
    ("TPS54360DDAR", "SO-PowerPAD-8"): "C44377",
    ("AMS1117-3.3", "SOT-223"): "C6186",
    ("ESP32-C3-WROOM-02U", "ESP32-C3-WROOM"): "C2926676",
    ("ADuM4160BRWZ", "SOIC-16W"): "C579406",
    ("USB_C_16P", "Type-C-31-M-12"): "C165948",
}

# 料号换型后，BOM 里的 Comment 要写**实际采购型号**，不能写原理图 Value。
# 键是 fab/bom 里的 Value，值是嘉立创实际在售型号。
COMMENT = {
    "FAULT_INJ": "1TS002C-2400-4300-CT",   # 原 C&K RS-032G05A3-SMRT，换国产
    "B3U-1000P": "HX-B3U-1000P-1.6N",      # 原 OMRON B3U-1000P-B，换国产
    "L9637D": "E-L9637D013TR",             # 原 L9637D 缺货，换现货
}

FP_MAP = {
    "C_0402_1005Metric": "0402",
    "C_0805_2012Metric": "0805",
    "C_1206_3216Metric": "1206",
    "C_1210_3225Metric": "1210",
    "R_0402_1005Metric": "0402",
    "R_0805_2012Metric": "0805",
    "LED_0805_2012Metric": "LED-0805",
    "D_SMB": "SMB",
    "D_SMA": "SMA",
    "D_SMC": "SMC",
    "Fuse_1206_3216Metric": "1206",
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
    "SW_SPST_B3U-1000P": "SW-3x2.5",
}


def short_fp(fp):
    return FP_MAP.get(fp.split(":")[-1], fp.split(":")[-1])


def expand_refs(s):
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
            print("ERROR: 找不到 %s" % p)
            return 1

    bom_out = os.path.join(OUTDIR, "Arctic603_BOM_%s.csv" % VER)
    skipped, missing = [], []
    with open(bom_out, "w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Comment", "Designator", "Footprint", "Quantity", "嘉立创元件编号"])
        for r in load_csv(bom_src):
            refs = expand_refs(r["Refs"])
            if all(x in EXCLUDE for x in refs):
                skipped.append((r["Refs"], r["Value"], EXCLUDE_WHY.get(refs[0], "")))
                continue
            keep = [x for x in refs if x not in EXCLUDE]
            fp = short_fp(r["Footprint"])
            code = LCSC.get((r["Value"], fp), "")
            if not code:
                missing.append((r["Refs"], r["Value"], fp))
            comment = COMMENT.get(r["Value"], r["Value"])
            w.writerow([comment, ",".join(keep), fp, len(keep), code])

    cpl_out = os.path.join(OUTDIR, "Arctic603_CPL_%s.csv" % VER)
    n_top = n_bot = 0
    with open(cpl_out, "w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Designator", "Mid X", "Mid Y", "Layer", "Rotation"])
        for r in sorted(load_csv(pos_src), key=lambda x: x["Ref"]):
            ref = r["Ref"]
            if ref in EXCLUDE:
                continue
            x = float(r["PosX"])
            y = PCB_H + float(r["PosY"])
            rot = float(r["Rot"]) % 360
            layer = "B" if r["Side"].lower() == "bottom" else "T"
            n_top += layer == "T"
            n_bot += layer == "B"
            w.writerow([ref, "%.3f" % x, "%.3f" % y, layer, "%.0f" % rot])

    zip_out = os.path.join(REL, "Arctic603_%s_jlcpcb_smt.zip" % VER)
    if os.path.exists(zip_out):
        os.remove(zip_out)
    with zipfile.ZipFile(zip_out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for sub, arc in (("gerber", "gerber/"), ("drill", "drill/")):
            d = os.path.join(PRJ, "fab", sub)
            for n in sorted(os.listdir(d)):
                z.write(os.path.join(d, n), arc + n)
        z.write(bom_out, "Arctic603_BOM_%s.csv" % VER)
        z.write(cpl_out, "Arctic603_CPL_%s.csv" % VER)
        rd = os.path.join(PRJ, "docs", "JLC_SMT_ORDER.md")
        if os.path.exists(rd):
            z.write(rd, "README_嘉立创SMT下单说明.md")

    bom_rows = load_csv(bom_out)
    bom_total = sum(int(x["Quantity"]) for x in bom_rows)
    cpl_total = n_top + n_bot
    print("BOM: %s (%d 行, %d 个器件)" % (bom_out, len(bom_rows), bom_total))
    print("CPL: %s (Top=%d Bottom=%d Total=%d)" % (cpl_out, n_top, n_bot, cpl_total))
    print("ZIP: %s (%.0f KB)" % (zip_out, os.path.getsize(zip_out) / 1024))
    print("一致性: BOM=%d CPL=%d -> %s" % (bom_total, cpl_total, "OK" if bom_total == cpl_total else "MISMATCH"))
    print("缺料号行: %d" % len(missing))
    for m in missing:
        print("  MISSING", m)
    print("已排除：")
    for a, b, c in skipped:
        print("  %-10s %-14s %s" % (a, b, c))
    return 0 if (bom_total == cpl_total and not missing) else 2


if __name__ == "__main__":
    sys.exit(main())
