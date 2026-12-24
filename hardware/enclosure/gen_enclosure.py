# -*- coding: utf-8 -*-
"""
Arctic603 V1.2 外壳参数化生成器
================================
无 CAD 依赖：numpy 体素化 + 贪心网格化 + Steiner 点修补，直接输出水密 STL。

设计要点（尺寸依据 KiCad 3D 模型实测，见 docs/ENCLOSURE.md）
------------------------------------------------------------
* PCB 105.1 x 45.1 x 1.6，板底 z = 5.25（让位 B 面 U10 SOIC-16W 2.75mm）
* A 面最高件 Y1 HC49-4H_Vertical 4.10mm -> 顶面 z = 10.95
  故盖板上表面 z = 14.0，盖板底面 z = 11.5（Y1 上方留 0.55mm）
* 左端开放：J1 OBD 公头本体 17.8mm 高、外伸 17mm，必须穿出
* 右端封闭：U9 ESP32 模组延伸到 x = 97.78，右端壁开 Type-C 插口
* 4 x M2x12 自攻螺丝从上往下锁进底座四角柱（柱在板宽之外 y<0 / y>45.1）
* 通风槽对准 TPS54360 buck（x 23..31 / y 8..14）
* 上盖内侧 FPC 天线凹槽（H7 U.FL 天线，避开 U9 屏蔽罩与 Type-C 金属壳）

用法
----
    python gen_enclosure.py
输出 stl/Arctic603_V1.2_base.stl、_lid.stl、_enclosure_drawing.svg、build_log.txt
"""
import os
import sys
import math
import struct
import numpy as np

# ----------------------------------------------------------------------------
# 参数（全部取 H 的整数倍，保证 STL 尺寸与文档完全一致）
# ----------------------------------------------------------------------------
H = 0.25                      # 体素边长 mm

# --- PCB（KiCad 实测 bbox）---
PCB_X0, PCB_X1 = 0.0, 105.1
PCB_Y0, PCB_Y1 = 0.0, 45.1
PCB_Z0, PCB_Z1 = 5.25, 6.85   # 板底 5.25 = 底板 2.0 + U10 净空 0.5 + U10 高 2.75

# --- 外壳外形 ---
CX0, CX1 = 17.5, 108.0        # 90.5 长；左端开放，右端封闭
CY0, CY1 = -6.5, 51.5         # 58.0 宽
CZ0, CZ1 = 0.0, 14.0          # 14.0 高
T = 2.5                       # 侧壁 / 端壁厚度
FLOOR_T = 2.0                 # 底板厚度
LID_Z0 = 11.5                 # 盖板底面（= 底座顶面）

IX0, IX1 = CX0 + T, CX1 - T   # 20.0 .. 105.5
IY0, IY1 = CY0 + T, CY1 - T   # -4.0 .. 49.0

# --- 螺丝 ---
SCREW_X = [22.5, 102.5]
SCREW_Y = [-2.0, 47.0]
BOSS_W = 5.0                  # 螺丝柱 x 向宽度
M2_CLEAR = 2.2 / 2
M2_PILOT = 1.6 / 2
CBORE_R = 4.2 / 2
CBORE_D = 1.5

# --- 开孔 ---
LED_POS = [(49.5, 6.5), (53.75, 6.5), (58.0, 6.5), (62.5, 6.5)]
LED_R = 2.0                   # Ø4.0 透光窗
SW_POS = (55.0, 32.0)
SW_R = 2.25                   # Ø4.5 按键孔

# 通风槽（对准 TPS54360 buck：x 23.2..30.8 / y 8.1..13.8）
VENT_XS = [23.5, 25.5, 27.5, 29.5]
VENT_W = 1.0
VENT_Y0, VENT_Y1 = 8.0, 14.0

# 天线 FPC 凹槽（上盖内侧；避开 U9 屏蔽罩 x>78 与 Type-C 金属壳 x>95）
ANT_POCKET = (64.0, 80.0, 1.0, 7.0, LID_Z0, LID_Z0 + 1.25)

# Type-C 插口（右端壁）
TYPEC_CUT = (31.0, 44.0, 4.0, 9.0)   # y0, y1, z0, z1

# --- 盖子侧裙 ---
SKIRT_T = 1.25
SKIRT_CLR = 0.25              # 裙边与底座外壁的配合间隙
LID_Y0 = CY0 - SKIRT_CLR - SKIRT_T   # -8.0
LID_Y1 = CY1 + SKIRT_CLR + SKIRT_T   # 53.0
SKIRT_Z0 = 7.0

# ----------------------------------------------------------------------------
# 体素网格
# ----------------------------------------------------------------------------
# 网格原点必须落在 H 的整数倍上，否则所有尺寸会被量化偏移
X0, X1 = 15.0, CX1 + 1.0
Y0, Y1 = -10.0, LID_Y1 + 1.0
Z0, Z1 = 0.0, CZ1 + 0.5

NX = int(round((X1 - X0) / H))
NY = int(round((Y1 - Y0) / H))
NZ = int(round((Z1 - Z0) / H))


def _idx(v, o):
    return int(round((v - o) / H))


def box(s, x0, x1, y0, y1, z0, z1, val=True):
    i0, i1 = max(0, _idx(x0, X0)), min(NX, _idx(x1, X0))
    j0, j1 = max(0, _idx(y0, Y0)), min(NY, _idx(y1, Y0))
    k0, k1 = max(0, _idx(z0, Z0)), min(NZ, _idx(z1, Z0))
    if i1 > i0 and j1 > j0 and k1 > k0:
        s[i0:i1, j0:j1, k0:k1] = val


def cyl(s, cx, cy, z0, z1, r, val=True, n=48):
    i0, i1 = max(0, _idx(cx - r, X0)), min(NX, _idx(cx + r, X0))
    j0, j1 = max(0, _idx(cy - r, Y0)), min(NY, _idx(cy + r, Y0))
    k0, k1 = max(0, _idx(z0, Z0)), min(NZ, _idx(z1, Z0))
    if i1 <= i0 or j1 <= j0 or k1 <= k0:
        return
    xs = X0 + (np.arange(i0, i1) + 0.5) * H
    ys = Y0 + (np.arange(j0, j1) + 0.5) * H
    dx = xs[:, None] - cx
    dy = ys[None, :] - cy
    m = (dx * dx + dy * dy) <= r * r
    sub = s[i0:i1, j0:j1, k0:k1]
    if val:
        sub |= m[:, :, None]
    else:
        sub &= ~m[:, :, None]


# ----------------------------------------------------------------------------
# 底座
# ----------------------------------------------------------------------------
def build_base():
    s = np.zeros((NX, NY, NZ), bool)

    # 底板
    box(s, CX0, CX1, CY0, CY1, CZ0, FLOOR_T)
    # 两侧壁（全长）
    box(s, CX0, CX1, CY0, IY0, FLOOR_T, LID_Z0)
    box(s, CX0, CX1, IY1, CY1, FLOOR_T, LID_Z0)
    # 右端壁（封闭，带 Type-C 插口）
    box(s, IX1, CX1, IY0, IY1, FLOOR_T, LID_Z0)
    box(s, IX1 - 0.5, CX1 + 0.5, TYPEC_CUT[0], TYPEC_CUT[1],
        TYPEC_CUT[2], TYPEC_CUT[3], val=False)

    # 四角螺丝柱（板宽之外）
    for sx in SCREW_X:
        for sy in SCREW_Y:
            y0 = IY0 if sy < 0 else PCB_Y1
            y1 = PCB_Y0 if sy < 0 else IY1
            box(s, sx - BOSS_W / 2, sx + BOSS_W / 2, y0, y1, FLOOR_T, LID_Z0)

    # 板支撑筋（避开 B 面 R36 x 88.3..91.7 / y 42.4..44.4）
    box(s, IX0, IX1, PCB_Y0, PCB_Y0 + 2.0, FLOOR_T, PCB_Z0)
    box(s, IX0, 87.5, PCB_Y1 - 2.0, PCB_Y1, FLOOR_T, PCB_Z0)
    box(s, 92.5, 100.0, PCB_Y1 - 2.0, PCB_Y1, FLOOR_T, PCB_Z0)
    # 右端板支撑台（板尾抵住）
    box(s, 100.0, IX1, PCB_Y0, PCB_Y1, FLOOR_T, PCB_Z0)
    # 左端板定位唇
    box(s, IX0, IX0 + 1.25, PCB_Y0, PCB_Y1, FLOOR_T, PCB_Z0)

    # M2 自攻底孔
    for sx in SCREW_X:
        for sy in SCREW_Y:
            cyl(s, sx, sy, FLOOR_T, LID_Z0 + 0.1, M2_PILOT, val=False)

    return s


# ----------------------------------------------------------------------------
# 上盖
# ----------------------------------------------------------------------------
def build_lid():
    s = np.zeros((NX, NY, NZ), bool)

    # 顶板
    box(s, CX0, CX1, LID_Y0, LID_Y1, LID_Z0, CZ1)
    # 两侧裙边（罩在底座外壁外，留 0.25 配合间隙）
    box(s, CX0, CX1, LID_Y0, CY0 - SKIRT_CLR, SKIRT_Z0, LID_Z0)
    box(s, CX0, CX1, CY1 + SKIRT_CLR, LID_Y1, SKIRT_Z0, LID_Z0)

    # LED 透光窗
    for lx, ly in LED_POS:
        cyl(s, lx, ly, LID_Z0 - 0.1, CZ1 + 0.1, LED_R, val=False)
    # 按键孔
    cyl(s, SW_POS[0], SW_POS[1], LID_Z0 - 0.1, CZ1 + 0.1, SW_R, val=False)

    # 通风槽
    for vx in VENT_XS:
        box(s, vx, vx + VENT_W, VENT_Y0, VENT_Y1, LID_Z0 - 0.1, CZ1 + 0.1, val=False)

    # 天线 FPC 凹槽
    box(s, *ANT_POCKET, val=False)

    # 螺丝让位 + 沉头
    for sx in SCREW_X:
        for sy in SCREW_Y:
            cyl(s, sx, sy, LID_Z0 - 0.1, CZ1 + 0.1, M2_CLEAR, val=False)
            cyl(s, sx, sy, CZ1 - CBORE_D, CZ1 + 0.1, CBORE_R, val=False)

    return s


# ----------------------------------------------------------------------------
# 贪心网格化
# ----------------------------------------------------------------------------
def _extract_quads(solid):
    """贪心合并 -> 平面四边形列表 (d, a0, [4 个整数格点])。"""
    quads = []
    UV = {0: (1, 2), 1: (0, 2), 2: (0, 1)}

    for d in range(3):
        u, v = UV[d]
        for sign in (1, -1):
            # 边界掩码：sh[i] = solid[i+1]（+d 面）/ solid[i-1]（-d 面）
            sh = np.zeros_like(solid)
            if sign == 1:
                sl = [slice(None)] * 3
                sl[d] = slice(None, -1)
                dl = [slice(None)] * 3
                dl[d] = slice(1, None)
                sh[tuple(sl)] = solid[tuple(dl)]
            else:
                sl = [slice(None)] * 3
                sl[d] = slice(1, None)
                dl = [slice(None)] * 3
                dl[d] = slice(None, -1)
                sh[tuple(sl)] = solid[tuple(dl)]
            mask = solid & ~sh

            for i in range(mask.shape[d]):
                sl = [slice(None)] * 3
                sl[d] = i
                m = mask[tuple(sl)]
                if not m.any():
                    continue
                m = m.copy()
                nu, nv = m.shape
                for j in range(nu):
                    col = m[j]
                    if not col.any():
                        continue
                    jj = 0
                    while jj < nv:
                        if not col[jj]:
                            jj += 1
                            continue
                        ve = jj
                        while ve < nv and col[ve]:
                            ve += 1
                        ue = j + 1
                        while ue < nu and m[ue, jj:ve].all():
                            ue += 1
                        m[j:ue, jj:ve] = False

                        a0 = i + 1 if sign == 1 else i
                        p = []
                        for (uu, vv) in ((j, jj), (ue, jj), (ue, ve), (j, ve)):
                            c = [0, 0, 0]
                            c[d] = a0
                            c[u] = uu
                            c[v] = vv
                            p.append(tuple(c))
                        # 绕序：保证法线朝外（d=1 时 (x,z) 叉积为 -y，需额外翻转）
                        if (sign == -1) != (d == 1):
                            p.reverse()
                        quads.append((d, a0, p))
                        jj = ve
    return quads


def _tessellate(quads):
    """在边上插入 Steiner 点（含跨平面 T 型接头），再扇形三角化。

    所有四边形边都轴对齐，按 (轴, 另两轴坐标) 建线索引即可 O(1) 查到同一直线上的
    全部顶点 —— 同时覆盖「同一平面内」与「垂直面/水平面交界处」（孔壁、圆柱壁、
    凹槽）两类 T 型接头。
    """
    from collections import defaultdict
    lines = defaultdict(set)
    for d, a0, p in quads:
        for q in p:
            for ax in range(3):
                o = [q[k] for k in range(3) if k != ax]
                lines[(ax, o[0], o[1])].add(q[ax])
    lines = {k: sorted(v) for k, v in lines.items()}

    tris = []
    for d, a0, p in quads:
        poly = []
        for i in range(4):
            A, B = p[i], p[(i + 1) % 4]
            poly.append(A)
            axs = [k for k in range(3) if A[k] != B[k]]
            if not axs:
                continue
            ax = axs[0]
            o = [A[k] for k in range(3) if k != ax]
            lo, hi = (A[ax], B[ax]) if A[ax] < B[ax] else (B[ax], A[ax])
            ins = [c for c in lines[(ax, o[0], o[1])] if lo < c < hi]
            if B[ax] < A[ax]:
                ins.reverse()
            for c in ins:
                q = list(A)
                q[ax] = c
                poly.append(tuple(q))
        for k in range(1, len(poly) - 1):
            tris.append((poly[0], poly[k], poly[k + 1]))
    return tris


def greedy_mesh(solid):
    """返回 (verts Nx3, faces Mx3)，单位 mm。"""
    tris = _tessellate(_extract_quads(solid))
    n = len(tris)
    verts = [t[0] for t in tris] + [t[1] for t in tris] + [t[2] for t in tris]
    faces = [(k, n + k, 2 * n + k) for k in range(n)]
    v = np.array(verts, float)
    v[:, 0] = X0 + v[:, 0] * H
    v[:, 1] = Y0 + v[:, 1] * H
    v[:, 2] = Z0 + v[:, 2] * H
    f = np.array(faces, int)
    # 顶点焊接（按 0.001mm 量化），让相邻面共享顶点
    key = np.round(v / 1e-3).astype(np.int64)
    _, first, inv = np.unique(key, axis=0, return_index=True, return_inverse=True)
    v2 = v[np.sort(first)]
    remap = np.zeros(len(v), int)
    order = np.argsort(first)
    remap[order] = np.arange(len(first))
    f2 = remap[inv[f]]
    return v2, f2


# ----------------------------------------------------------------------------
# STL
# ----------------------------------------------------------------------------
def write_stl(path, verts, faces, header=b"Arctic603 V1.2 enclosure"):
    with open(path, "wb") as f:
        f.write(header.ljust(80, b" ")[:80])
        f.write(struct.pack("<I", len(faces)))
        for tri in faces:
            a, b, c = verts[tri[0]], verts[tri[1]], verts[tri[2]]
            n = np.cross(b - a, c - a)
            ln = np.linalg.norm(n)
            n = n / ln if ln > 1e-12 else np.array([0.0, 0.0, 1.0])
            f.write(struct.pack("<3f", *n))
            for p in (a, b, c):
                f.write(struct.pack("<3f", *p))
            f.write(struct.pack("<H", 0))


# ----------------------------------------------------------------------------
# 预览渲染（画家算法 + 平面着色）
# ----------------------------------------------------------------------------
def render_jpg(path, verts, faces, size=1100, title=""):
    from PIL import Image, ImageDraw, ImageFont
    try:
        font = ImageFont.truetype("C:/Windows/Fonts/msyh.ttc", 22)
    except Exception:
        font = ImageFont.load_default()

    img = Image.new("RGB", (size, int(size * 0.62)), (250, 250, 252))
    dr = ImageDraw.Draw(img)

    az, el = math.radians(-58), math.radians(28)
    ca, sa = math.cos(az), math.sin(az)
    ce, se = math.cos(el), math.sin(el)

    P = verts.copy()
    P[:, 0] -= 56.0
    P[:, 1] -= 22.0
    x = P[:, 0] * ca - P[:, 1] * sa
    y = P[:, 0] * sa + P[:, 1] * ca
    z = P[:, 2]
    sx = x
    sy = -z * ce + y * se
    depth = y * ce + z * se

    xmin, xmax = float(sx.min()), float(sx.max())
    ymin, ymax = float(sy.min()), float(sy.max())
    sc = min(size * 0.92 / max(xmax - xmin, 1e-6),
             size * 0.62 * 0.88 / max(ymax - ymin, 1e-6))
    ox = size * 0.04 - xmin * sc
    oy = size * 0.62 * 0.07 - ymin * sc

    order = np.argsort(depth[faces].mean(axis=1))
    light = np.array([0.35, -0.55, 0.76])
    light /= np.linalg.norm(light)

    for fi in order:
        tri = faces[fi]
        a, b, c = verts[tri[0]], verts[tri[1]], verts[tri[2]]
        n = np.cross(b - a, c - a)
        ln = np.linalg.norm(n)
        if ln < 1e-12:
            continue
        n /= ln
        lam = abs(float(np.dot(n, light)))
        g = int(104 + 112 * lam)
        pts = [(ox + sx[k] * sc, oy + sy[k] * sc) for k in tri]
        dr.polygon(pts, fill=(g, g, min(255, g + 12)))

    if title:
        dr.text((14, 12), title, fill=(30, 30, 36), font=font)
    img.convert("RGB").save(path, "JPEG", quality=92)


# ----------------------------------------------------------------------------
# 尺寸标注图（SVG 三视图）
# ----------------------------------------------------------------------------
def write_drawing(path):
    W, Hh = 1240, 620
    s = []
    s.append('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" width="%d" height="%d" font-family="Microsoft YaHei, sans-serif">' % (W, Hh, W, Hh))
    s.append('<rect width="100%" height="100%" fill="#fafafa"/>')
    s.append('<style>text{font-size:12px;fill:#333}.d{stroke:#c0392b;stroke-width:1;fill:none}'
             '.o{stroke:#1f2937;stroke-width:1.8;fill:none}.f{fill:#e8eef6;stroke:#1f2937;stroke-width:1}'
             '.t{stroke:#2e7d32;stroke-width:1.2;stroke-dasharray:5 3;fill:none}'
             '.h{fill:#f1c40f;stroke:#b7950b;stroke-width:.8}.lbl{font-size:11px;fill:#2e7d32}</style>')

    def dim(x1, y1, x2, y2, label, dy=-5):
        s.append('<line class="d" x1="%.1f" y1="%.1f" x2="%.1f" y2="%.1f"/>' % (x1, y1, x2, y2))
        s.append('<text x="%.1f" y="%.1f" text-anchor="middle">%s</text>'
                 % ((x1 + x2) / 2, (y1 + y2) / 2 + dy, label))

    # ---- 俯视图 ----
    sc = 8.0
    ox, oy = 120, 70
    bx0 = ox + (CX0 - PCB_X0) * sc
    bx1 = ox + (CX1 - PCB_X0) * sc
    by0 = oy + (CY0 - CY0) * sc
    by1 = oy + (CY1 - CY0) * sc
    px0 = ox
    px1 = ox + PCB_X1 * sc
    py0 = oy + (PCB_Y0 - CY0) * sc
    py1 = oy + (PCB_Y1 - CY0) * sc

    s.append('<text x="120" y="42" style="font-size:15px;font-weight:600">俯视图（含 PCB 轮廓）</text>')
    s.append('<rect class="f" x="%.1f" y="%.1f" width="%.1f" height="%.1f"/>' % (px0, py0, px1 - px0, py1 - py0))
    s.append('<rect class="o" x="%.1f" y="%.1f" width="%.1f" height="%.1f"/>' % (bx0, by0, bx1 - bx0, by1 - by0))
    # J1 OBD 公头
    s.append('<rect class="t" x="%.1f" y="%.1f" width="%.1f" height="%.1f"/>'
             % (ox - 17.3 * sc, oy + (2.7 - CY0) * sc, 34.7 * sc, 39.7 * sc))
    # J4 Type-C
    s.append('<rect class="t" x="%.1f" y="%.1f" width="%.1f" height="%.1f"/>'
             % (ox + 95.7 * sc, oy + (32.2 - CY0) * sc, 9.5 * sc, 10.7 * sc))
    # 螺丝孔
    for sx in SCREW_X:
        for sy in SCREW_Y:
            s.append('<circle cx="%.1f" cy="%.1f" r="%.1f" fill="none" stroke="#c0392b" stroke-width="1.3"/>'
                     % (ox + sx * sc, oy + (sy - CY0) * sc, CBORE_R * sc))
    # LED
    for lx, ly in LED_POS:
        s.append('<circle class="h" cx="%.1f" cy="%.1f" r="%.1f"/>'
                 % (ox + lx * sc, oy + (ly - CY0) * sc, LED_R * sc))
    # 按键
    s.append('<circle cx="%.1f" cy="%.1f" r="%.1f" fill="#ecf0f1" stroke="#7f8c8d" stroke-width="1.2"/>'
             % (ox + SW_POS[0] * sc, oy + (SW_POS[1] - CY0) * sc, SW_R * sc))
    # 通风槽
    for vx in VENT_XS:
        s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="#bdc3c7" stroke="#7f8c8d" stroke-width=".8"/>'
                 % (ox + vx * sc, oy + (VENT_Y0 - CY0) * sc, VENT_W * sc, (VENT_Y1 - VENT_Y0) * sc))
    # 天线凹槽
    s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="none" stroke="#8e44ad" stroke-width="1.2" stroke-dasharray="4 3"/>'
             % (ox + ANT_POCKET[0] * sc, oy + (ANT_POCKET[2] - CY0) * sc,
                (ANT_POCKET[1] - ANT_POCKET[0]) * sc, (ANT_POCKET[3] - ANT_POCKET[2]) * sc))

    dim(bx0, by1 + 30, bx1, by1 + 30, "外壳 90.5 mm")
    dim(bx0 - 18, by0, bx0 - 18, by1, "58.0")
    s.append('<text class="lbl" x="%.1f" y="%.1f">PCB 105.1 × 45.1</text>' % (px0, py0 - 10))
    s.append('<text class="lbl" x="%.1f" y="%.1f">J1 OBD 公头（外露）</text>' % (ox - 17 * sc, by1 + 56))
    s.append('<text class="lbl" x="%.1f" y="%.1f">J4 Type-C（右端壁开孔）</text>' % (ox + 78 * sc, by1 + 56))
    s.append('<text class="lbl" x="%.1f" y="%.1f">紫虚线 = 天线 FPC 凹槽</text>' % (ox + 30 * sc, by1 + 56))

    # ---- 侧视图（x-z）----
    sy0 = 470
    sc2 = 8.0
    ox2 = 120
    s.append('<text x="120" y="%d" style="font-size:15px;font-weight:600">侧视图（Z 向分层）</text>' % (sy0 - 30))
    s.append('<rect class="o" x="%.1f" y="%.1f" width="%.1f" height="%.1f"/>'
             % (ox2 + (CX0 - PCB_X0) * sc2, sy0 - CZ1 * sc2, (CX1 - CX0) * sc2, CZ1 * sc2))
    s.append('<rect class="f" x="%.1f" y="%.1f" width="%.1f" height="%.1f"/>'
             % (ox2, sy0 - PCB_Z1 * sc2, PCB_X1 * sc2, (PCB_Z1 - PCB_Z0) * sc2))
    s.append('<line x1="90" y1="%d" x2="1200" y2="%d" stroke="#999" stroke-width="1"/>' % (sy0, sy0))
    dim(ox2 + (CX0 - PCB_X0) * sc2, sy0 + 24, ox2 + (CX1 - PCB_X0) * sc2, sy0 + 24, "90.5")
    dim(ox2 + (CX1 - PCB_X0) * sc2 + 20, sy0 - CZ1 * sc2, ox2 + (CX1 - PCB_X0) * sc2 + 20, sy0, "14.0")
    s.append('<text class="lbl" x="%.1f" y="%.1f">板底 z=5.25（让位 B 面 U10 2.75mm）</text>'
             % (ox2 + 250, sy0 - PCB_Z0 * sc2 - 8))
    s.append('<text class="lbl" x="%.1f" y="%.1f">盖板 z=11.5（Y1 4.10mm 上方留 0.55mm）</text>'
             % (ox2 + 250, sy0 - LID_Z0 * sc2 - 8))

    s.append('</svg>')
    open(path, "w", encoding="utf-8").write("\n".join(s))


# ----------------------------------------------------------------------------
def main():
    here = os.path.dirname(os.path.abspath(__file__))
    out = os.path.join(here, "stl")
    os.makedirs(out, exist_ok=True)

    log = []
    log.append("grid %d x %d x %d = %.2f M voxels @ %.2fmm  origin(%.2f, %.2f, %.2f)"
               % (NX, NY, NZ, NX * NY * NZ / 1e6, H, X0, Y0, Z0))
    log.append("enclosure %.1f x %.1f x %.1f mm | wall %.1f | floor %.1f | lid %.1f"
               % (CX1 - CX0, CY1 - CY0, CZ1, T, FLOOR_T, CZ1 - LID_Z0))

    for name, fn in (("base", build_base), ("lid", build_lid)):
        s = fn()
        v, f = greedy_mesh(s)
        e = {}
        for t in f:
            for a, b in ((t[0], t[1]), (t[1], t[2]), (t[2], t[0])):
                k = (min(a, b), max(a, b))
                e[k] = e.get(k, 0) + 1
        bad = sum(1 for c in e.values() if c != 2)
        vol = 0.0
        for t in f:
            a, b, c = v[t[0]], v[t[1]], v[t[2]]
            vol += float(np.dot(a, np.cross(b, c))) / 6.0
        log.append("%-4s %5.1f%% filled | %5d verts %5d tris | vol %9.1f mm3 | "
                   "bbox [%.2f %.2f %.2f]..[%.2f %.2f %.2f] | non-manifold %d"
                   % (name, 100.0 * s.sum() / s.size, len(v), len(f), vol,
                      v[:, 0].min(), v[:, 1].min(), v[:, 2].min(),
                      v[:, 0].max(), v[:, 1].max(), v[:, 2].max(), bad))
        p = os.path.join(out, "Arctic603_V1.2_%s.stl" % name)
        write_stl(p, v, f)
        log.append("     -> %s  %.1f KB" % (p, os.path.getsize(p) / 1024))
        try:
            render_jpg(os.path.join(out, "preview_%s.jpg" % name), v, f,
                       title="Arctic603 V1.2 %s" % name)
        except Exception as ex:
            log.append("     render skipped: %s" % ex)

    write_drawing(os.path.join(out, "Arctic603_V1.2_enclosure_drawing.svg"))
    log.append("done")
    txt = "\n".join(log)
    open(os.path.join(out, "build_log.txt"), "w", encoding="utf-8").write(txt)
    print(txt)


if __name__ == "__main__":
    main()