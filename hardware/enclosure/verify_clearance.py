# -*- coding: utf-8 -*-
"""
Arctic603 Ridge (REV2) 外壳 / PCB 净空校验
------------------------------------------
逐项检查外壳与板上器件是否干涉，输出可直接放进文档的表格。
"""
import sys, os
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_enclosure as G

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "stl", "clearance_report.txt")

# (名称, x0, x1, y0, y1, 高度, 面)
PARTS = [
    ("U1  STM32F105RCT6", 49.275, 62.725, 14.775, 28.225, 1.50, "A"),
    ("U2  TJA1051T/3", 38.275, 45.725, 24.475, 30.060, 1.75, "A"),
    ("U3  TJA1051T/3", 39.275, 46.725, 37.275, 42.860, 1.75, "A"),
    ("U4  SN65HVD1782", 39.275, 46.725, 30.275, 35.860, 1.75, "A"),
    ("U5  L9637D", 28.275, 35.725, 24.475, 30.060, 1.75, "A"),
    ("U7  TPS54360DDAR", 23.225, 30.775, 8.110, 13.775, 1.50, "A"),
    ("U8  AMS1117-3.3", 75.575, 84.425, 34.800, 42.125, 1.60, "A"),
    ("U9  ESP32-C3-WROOM-02U", 78.040, 97.775, 7.825, 22.675, 3.24, "A"),
    ("U10 ADuM4160BRWZ", 80.045, 91.955, 31.260, 42.225, 2.75, "B"),
    ("Y1  8MHz HC49-4H", 42.645, 48.355, 11.445, 23.555, 4.10, "A"),
    ("Y2  32.768kHz", 64.275, 67.725, 35.475, 38.525, 1.30, "A"),
    ("L2  10uH/3A", 33.525, 42.475, 5.425, 12.575, 2.80, "A"),
    ("C15 220uF", 70.175, 74.825, 21.325, 23.675, 2.50, "A"),
    ("C9  100uF", 77.175, 81.825, 30.325, 32.675, 2.50, "A"),
    ("C6  22uF/63V", 19.075, 22.325, 9.475, 14.125, 2.50, "A"),
    ("C18 10uF", 72.825, 75.175, 37.675, 42.325, 2.00, "B"),
    ("C17 100nF", 75.995, 78.005, 38.275, 41.725, 0.85, "B"),
    ("C16 100nF", 92.475, 95.925, 35.895, 37.905, 0.85, "B"),
    ("R36 1M", 88.295, 91.705, 42.425, 44.375, 0.50, "B"),
    ("D3  B560C", 22.030, 31.925, 15.925, 22.675, 1.20, "A"),
    ("SW1 FAULT_INJ", 50.225, 59.775, 29.875, 34.125, 2.55, "A"),
    ("J5  SWD_POGO", 61.475, 68.525, 12.775, 14.825, 2.50, "A"),
    ("J1  OBD-II 16P", -17.025, 17.325, 2.675, 42.325, 17.80, "A"),
    ("J4  USB_C_16P", 95.725, 105.195, 32.155, 42.845, 3.26, "A"),
]

lines = []


def w(s=""):
    lines.append(s)


w("Arctic603 Ridge (REV2) 外壳净空校验")
w("=" * 78)
w("外壳 %.1f x %.1f x %.1f mm   壁厚 %.1f   底板 %.1f   分型面 z=%.1f   面板 z=%.1f"
  % (G.CX1 - G.CX0, G.CY1 - G.CY0, G.CZ1, G.T, G.FLOOR_T, G.LID_Z0, G.TOP_Z))
w("PCB  z %.2f..%.2f   内腔 x %.2f..%.2f  y %.2f..%.2f  z %.2f..%.2f"
  % (G.PCB_Z0, G.PCB_Z1, G.IX0, G.IX1, G.IY0, G.IY1, G.FLOOR_T, G.LID_Z0))
w()

# --- 1. Z 向净空 ---
w("[1] Z 向净空（A 面器件顶面 vs 盖板底面 %.2f）" % G.LID_Z0)
w("%-26s %8s %8s %8s  %s" % ("器件", "顶面 z", "净空", "判定", ""))
worst = None
for (nm, x0, x1, y0, y1, h, side) in PARTS:
    if side != "A":
        continue
    top = G.PCB_Z1 + h
    clr = G.LID_Z0 - top
    if nm.startswith("J1"):
        # J1 是 OBD 公头，本体 17.8mm 高，必须从外壳左端开放口穿出 —— 设计如此
        w("%-26s %8.2f %8.2f %8s" % (nm, top, clr, "设计如此"))
        continue
    ok = "OK" if clr >= 0.25 else ("** 干涉 **" if clr < 0 else "** 过紧 **")
    w("%-26s %8.2f %8.2f %8s" % (nm, top, clr, ok))
    if worst is None or clr < worst[1]:
        worst = (nm, clr)
w()
w("  A 面最紧：%s  净空 %.2f mm" % worst)
w()

w("[2] Z 向净空（B 面器件底面 vs 底板顶面 %.2f）" % G.FLOOR_T)
w("%-26s %8s %8s %8s" % ("器件", "底面 z", "净空", "判定"))
worstb = None
for (nm, x0, x1, y0, y1, h, side) in PARTS:
    if side != "B":
        continue
    bot = G.PCB_Z0 - h
    clr = bot - G.FLOOR_T
    ok = "OK" if clr >= 0.25 else ("** 干涉 **" if clr < 0 else "** 过紧 **")
    w("%-26s %8.2f %8.2f %8s" % (nm, bot, clr, ok))
    if worstb is None or clr < worstb[1]:
        worstb = (nm, clr)
w()
w("  B 面最紧：%s  净空 %.2f mm" % worstb)
w()

# --- 2. 板是否在内腔里 ---
w("[3] PCB 与内腔")
w("  板 x %.2f..%.2f  内腔 x %.2f..%.2f   左端伸出 %.2f（J1 公头区，开放）"
  % (G.PCB_X0, G.PCB_X1, G.IX0, G.IX1, G.IX0 - G.PCB_X0))
w("  板 y %.2f..%.2f  内腔 y %.2f..%.2f   间隙 %.2f / %.2f"
  % (G.PCB_Y0, G.PCB_Y1, G.IY0, G.IY1, G.PCB_Y0 - G.IY0, G.IY1 - G.PCB_Y1))
w("  板尾 x=%.2f  右端壁内面 x=%.2f  间隙 %.2f"
  % (G.PCB_X1, G.IX1, G.IX1 - G.PCB_X1))
w()

# --- 3. 开孔对齐 ---
w("[4] 导光条槽 / 按键孔 / 铭牌凹槽 对齐")
lx0, lx1, ly0, ly1 = G.LIGHTBAR
w("  导光条槽 x %.1f..%.1f  y %.1f..%.1f（%.1f x %.1f mm，贯穿框架 %.1f mm）"
  % (lx0, lx1, ly0, ly1, lx1 - lx0, ly1 - ly0, G.FRAME_TOP - G.LID_Z0))
for i, (px, py) in enumerate(G.LED_POS, 1):
    inside = (lx0 <= px - G.LED_R and px + G.LED_R <= lx1
              and ly0 <= py - G.LED_R and py + G.LED_R <= ly1)
    w("    LED%d 心 (%.2f, %.2f) r=%.2f  -> %s"
      % (i, px, py, G.LED_R, "完全落在槽内" if inside else "** 超出槽 **"))
w("  按键孔心 (%.2f, %.2f) r=%.2f  SW1 本体 x 50.23..59.78 y 29.88..34.13"
  % (G.SW_POS[0], G.SW_POS[1], G.SW_R))
w("    孔深 %.2f mm（面板顶 %.1f -> 分型面 %.1f），配 Ø%.1f TPU 按键帽"
  % (G.TOP_Z - G.LID_Z0, G.TOP_Z, G.LID_Z0, G.CAP_R_SHAFT * 2))
w("  铭牌凹槽 x %.1f..%.1f y %.1f..%.1f 深 %.1f（%.1f x %.1f mm）"
  % (G.NAMEPOCKET[0], G.NAMEPOCKET[1], G.NAMEPOCKET[2], G.NAMEPOCKET[3],
     G.NAMEPOCKET_D, G.NAMEPOCKET[1] - G.NAMEPOCKET[0], G.NAMEPOCKET[3] - G.NAMEPOCKET[2]))
w("  侧壁百叶 x %s（宽 %.1f） z %.1f..%.1f  -> U7 buck x 23.23..30.78 y 8.11..13.78"
  % (G.VENT_XS, G.VENT_W, G.VENT_Z0, G.VENT_Z1))
w()

# --- 4. 螺丝柱干涉 ---
w("[5] 螺丝柱与器件干涉")
for sx in G.SCREW_X:
    for sy in G.SCREW_Y:
        y0 = G.IY0 if sy < 0 else G.PCB_Y1
        y1 = G.PCB_Y0 if sy < 0 else G.IY1
        bx0, bx1 = sx - G.BOSS_W / 2, sx + G.BOSS_W / 2
        hit = []
        for (nm, x0, x1, y0p, y1p, h, side) in PARTS:
            if x1 > bx0 and x0 < bx1 and y1p > y0 and y0p < y1:
                hit.append(nm)
        w("  柱 (%.1f, %.1f) x %.1f..%.1f y %.1f..%.1f  -> %s"
          % (sx, sy, bx0, bx1, y0, y1, "无干涉" if not hit else "干涉: " + ", ".join(hit)))
w()

# --- 5. 支撑筋与 B 面器件 ---
w("[6] 板支撑台 / 筋与 B 面器件")
ribs = [("左端导入台", G.IX0, 26.0, G.IY0, G.IY1),
        ("右端支撑台", 98.0, G.IX1, G.PCB_Y0, G.PCB_Y1),
        ("纵筋 y0..2", 26.0, 98.0, 0.0, 2.0),
        ("纵筋 y43.1..45.1 a", 26.0, 87.5, 43.1, 45.1),
        ("纵筋 y43.1..45.1 b", 92.5, 98.0, 43.1, 45.1)]
for (nm, x0, x1, y0, y1) in ribs:
    hit = []
    for (pnm, px0, px1, py0, py1, h, side) in PARTS:
        if side != "B":
            continue
        if px1 > x0 and px0 < x1 and py1 > y0 and py0 < y1:
            hit.append(pnm)
    w("  %-20s x %.1f..%.1f y %.1f..%.1f -> %s"
      % (nm, x0, x1, y0, y1, "无干涉" if not hit else "干涉: " + ", ".join(hit)))
w()

# --- 6. 天线凹槽 ---
w("[7] 天线 FPC 凹槽（上盖内侧）")
ax0, ax1, ay0, ay1, az0, az1 = G.ANT_POCKET
w("  凹槽 x %.1f..%.1f y %.1f..%.1f z %.2f..%.2f（深 %.2f）"
  % (ax0, ax1, ay0, ay1, az0, az1, az1 - az0))
hit = []
for (pnm, px0, px1, py0, py1, h, side) in PARTS:
    if side != "A":
        continue
    if px1 > ax0 and px0 < ax1 and py1 > ay0 and py0 < ay1:
        hit.append("%s(顶面 %.2f)" % (pnm, G.PCB_Z1 + h))
w("  凹槽正下方器件：%s" % ("无" if not hit else ", ".join(hit)))
w()

# --- 7. 脚垫凹槽 ---
w("[8] 底部脚垫凹槽 vs B 面器件")
for (fx, fy) in G.FEET:
    hit = []
    for (pnm, px0, px1, py0, py1, h, side) in PARTS:
        if side != "B":
            continue
        if px1 > fx - G.FOOT_R and px0 < fx + G.FOOT_R and py1 > fy - G.FOOT_R and py0 < fy + G.FOOT_R:
            hit.append(pnm)
    w("  脚垫 (%.1f, %.1f) r=%.1f 深 %.1f -> %s"
      % (fx, fy, G.FOOT_R, G.FOOT_D, "无干涉" if not hit else "干涉: " + ", ".join(hit)))
w()

# --- 8. 体积 / 重量估算 ---
w("[9] 材料估算（实体体积，不含填充率）")
for nm, fn in (("底座", G.build_base), ("上盖", G.build_lid)):
    s = fn()
    v, f = G.greedy_mesh(s)
    vol = G._volume(v, f)
    w("  %s 实体 %.1f cm3   -> 100%% 实心重量：PETG %.0f g / ASA %.0f g / PLA %.0f g"
      % (nm, vol / 1000.0, vol * 1.27 / 1000, vol * 1.07 / 1000, vol * 1.24 / 1000))
w("  注：实际 FDM 打印 15% 填充 + 3 层壁，重量约为实心值的 35%~45%")
w()
w("  按键帽（TPU）Ø%.1f x %.1f mm，约 0.4 cm3" % (G.CAP_R_HEAD * 2, G.CAP_Z_TOP))

txt = "\n".join(lines)
open(OUT, "w", encoding="utf-8").write(txt)
print(txt)