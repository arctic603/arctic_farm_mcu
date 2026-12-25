# -*- coding: utf-8 -*-
"""
Arctic603 V1.2 外壳参数化生成器 —— REV2「冰脊 / Ridge」
======================================================
无 CAD 依赖：numpy 体素化 + 贪心网格化 + Steiner 点修补，直接输出水密 STL。

REV2 相对 REV1 的变化
--------------------
REV1 是 90.5 x 58.0 x 14.0 的扁平方盒。REV2 参照 Rlink J2534 的厚实比例重做：
* 外形 92.0 x 59.0 x 26.0 mm（REV1 的 2.0 倍体积感），四角竖直圆角 R6
* 顶面三级层次：分型面 z=12.5 -> 框架 z=21.5 -> 面板 z=26.0，两级各带 1.5mm 倒角
* 中央面板 = 铭牌区（28 x 21 x 1.5 凹槽，可嵌打印铭牌 / 烙画）
* 前框 = 贯穿式导光条槽（23 x 9mm），替代 REV1 的 4 个 Ø4 圆孔
* 侧壁百叶散热（12 条），替代 REV1 的顶部 4 条通风槽
* 分型面加 1.0mm 止口，接缝藏在 1.5mm 深的阴影槽里
* 螺丝全部从顶面沉头锁入，顶面主体干净
* 附带 TPU 按键帽 STL（Ø6.4 轴 x 16 + Ø9 球冠头）

设计要点（尺寸依据 KiCad 3D 模型实测，见 docs/ENCLOSURE.md）
------------------------------------------------------------
* PCB 105.1 x 45.1 x 1.6，板底 z = 5.75（底板 2.5 + 净空 0.5 + B 面 U10 2.75）
* A 面最高件 Y1 HC49-4H_Vertical 4.10mm -> 顶面 z = 11.45
  故盖板底面 z = 12.5（Y1 上方留 1.05mm）
* 宽度 59.0 的下限由 PCB 45.1 + 两侧 M2 自攻柱各 4.5 + 壁厚 2 x 2.5 决定
* 左端开放：J1 OBD 公头本体 17.8mm 高、外伸 17mm，必须穿出
* 右端封闭：U9 ESP32 模组延伸到 x = 97.78，右端壁开 Type-C 插口
* 4 x M2x16 自攻螺丝从上往下锁进底座四角柱（柱在板宽之外 y<0 / y>45.1）

用法
----
    python gen_enclosure.py
输出 stl/Arctic603_Ridge_base.stl、_lid.stl、_button.stl、
     Arctic603_Ridge_drawing.svg、build_log.txt
"""
import os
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
PCB_Z0, PCB_Z1 = 5.75, 7.35   # 板底 5.75 = 底板 2.5 + 净空 0.5 + U10 高 2.75

# --- 外壳外形（REV2）---
CX0, CX1 = 18.0, 110.0        # 92.0 长；左端开放，右端封闭
CY0, CY1 = -7.0, 52.0         # 59.0 宽
CZ0, CZ1 = 0.0, 26.0          # 26.0 高
R_OUT = 6.0                   # 竖直棱圆角

T = 2.5                       # 侧壁 / 端壁厚度
FLOOR_T = 2.5                 # 底板厚度
LID_Z0 = 12.5                 # 分型面（= 底座顶面 = 盖板底面）

IX0, IX1 = CX0 + T, CX1 - T   # 21.0 .. 107.0
IY0, IY1 = CY0 + T, CY1 - T   # -5.0 .. 50.5
R_IN = R_OUT - T              # 内腔圆角 3.0

# --- 分型面止口（接缝藏进 1.5mm 深的阴影槽）---
REBATE_I = 1.0
REBATE_H = 1.5

# --- 底部倒角（让底座"浮"起来，去掉锋利底边）---
BOT_CH = 1.5

# --- 盖板两级层次 ---
FRAME_TOP = 21.5              # 框架顶面
TOP_Z = 26.0                  # 面板顶面（= CZ1）
CH = 1.5                      # 倒角（1 级 1.5 x 1.5，圆润过渡）
SKIN_T = 2.5                  # 上盖顶皮厚度（下腔掏空后剩余）

# 中央面板（圆角矩形 x0, x1, y0, y1, r）
PANEL = (25.0, 103.0, 10.0, 41.0, 4.0)

# --- 螺丝 ---
SCREW_X = [24.0, 104.0]
SCREW_Y = [-2.25, 47.30]      # = 柱体中心（下柱 IY0..PCB_Y0，上柱 PCB_Y1..IY1）
BOSS_W = 6.0                  # 螺丝柱 x 向宽度
M2_CLEAR = 2.2 / 2
M2_PILOT = 1.6 / 2
CBORE_R = 4.2 / 2
CBORE_D = 1.5

# --- 开孔 ---
LED_POS = [(49.5, 6.5), (53.75, 6.5), (58.0, 6.5), (62.5, 6.5)]
LED_R = 2.0                   # Ø4.0 灯珠
SW_POS = (55.0, 32.0)
SW_R = 3.5                    # Ø7.0 按键孔（配 TPU 按键帽）

# 贯穿式导光条槽（前框，替代 REV1 的 4 个圆孔）
LIGHTBAR = (42.0, 65.0, 1.5, 9.5)

# 铭牌凹槽（面板顶面，深 1.5）
NAMEPOCKET = (76.0, 102.0, 18.0, 39.0)
NAMEPOCKET_D = 1.5

# 侧壁百叶散热（对准 TPS54360 buck：x 23.2..30.8 / y 8.1..13.8）
# 注意：必须避开四角螺丝柱（x 21..27 / 101..107），否则会在柱面留下梳状缺口
VENT_XS = [28.0, 30.0, 32.0, 34.0, 36.0, 38.0]
VENT_W = 1.0
VENT_Z0, VENT_Z1 = 4.0, 10.5

# 天线 FPC 凹槽（上盖顶皮内侧；避开 U9 屏蔽罩 x>78 与 Type-C 金属壳 x>95）
ANT_POCKET = (66.0, 82.0, 0.0, 6.0, FRAME_TOP - SKIN_T - 1.25, FRAME_TOP - SKIN_T)

# Type-C 插口（右端壁）
TYPEC_CUT = (32.0, 43.0, 4.5, 9.5)   # y0, y1, z0, z1

# --- 底部脚垫凹槽 ---
FEET = [(32.0, 1.0), (32.0, 44.0), (98.0, 1.0), (98.0, 44.0)]
FOOT_R = 4.5
FOOT_D = 1.0

# ----------------------------------------------------------------------------
# 体素网格
# ----------------------------------------------------------------------------
# 网格原点必须落在 H 的整数倍上，否则所有尺寸会被量化偏移
X0, X1 = 16.0, CX1 + 1.5
Y0, Y1 = CY0 - 3.0, CY1 + 1.5
Z0, Z1 = 0.0, CZ1 + 0.5

NX = int(round((X1 - X0) / H))
NY = int(round((Y1 - Y0) / H))
NZ = int(round((Z1 - Z0) / H))


def _idx(v, o):
    return int(round((v - o) / H))


def _sdf_rrect(xs, ys, x0, x1, y0, y1, r):
    """圆角矩形有符号距离场（<=0 在内部）。"""
    cx, cy = (x0 + x1) * 0.5, (y0 + y1) * 0.5
    hx = (x1 - x0) * 0.5 - r
    hy = (y1 - y0) * 0.5 - r
    qx = np.abs(xs - cx) - hx
    qy = np.abs(ys - cy) - hy
    return (np.hypot(np.maximum(qx, 0.0), np.maximum(qy, 0.0))
            + np.minimum(np.maximum(qx, qy), 0.0) - r)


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


def rbox(s, x0, x1, y0, y1, z0, z1, r, val=True):
    """圆角矩形棱柱（竖直棱圆角 r）。"""
    i0, i1 = max(0, _idx(x0, X0)), min(NX, _idx(x1, X0))
    j0, j1 = max(0, _idx(y0, Y0)), min(NY, _idx(y1, Y0))
    k0, k1 = max(0, _idx(z0, Z0)), min(NZ, _idx(z1, Z0))
    if i1 <= i0 or j1 <= j0 or k1 <= k0:
        return
    xs = X0 + (np.arange(i0, i1) + 0.5) * H
    ys = Y0 + (np.arange(j0, j1) + 0.5) * H
    m = _sdf_rrect(xs[:, None], ys[None, :], x0, x1, y0, y1, r) <= 0.0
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

    # 外形：底部 1.5mm 倒角 + 主体 + 顶部 1.0mm 止口内收（接缝阴影槽）
    rbox(s, CX0 + BOT_CH, CX1 - BOT_CH, CY0 + BOT_CH, CY1 - BOT_CH,
         CZ0, BOT_CH, R_OUT - BOT_CH)
    rbox(s, CX0, CX1, CY0, CY1, BOT_CH, LID_Z0 - REBATE_H, R_OUT)
    rbox(s, CX0 + REBATE_I, CX1 - REBATE_I, CY0 + REBATE_I, CY1 - REBATE_I,
         LID_Z0 - REBATE_H, LID_Z0, R_OUT - REBATE_I)

    # 内腔（圆角必须与止口外弧同心，否则角部会留下薄片导致非流形）
    rbox(s, IX0, IX1, IY0, IY1, FLOOR_T, LID_Z0 + 0.2, R_IN, val=False)

    # 左端开放（只切到 z=5.5，保留 3mm 高的板导入唇）
    box(s, CX0 - 1.0, IX0, CY0 - 1.0, CY1 + 1.0, 5.5, LID_Z0 + 0.3, val=False)

    # 右端 Type-C 插口
    box(s, IX1 - 0.5, CX1 + 1.0, TYPEC_CUT[0], TYPEC_CUT[1],
        TYPEC_CUT[2], TYPEC_CUT[3], val=False)

    # 侧壁百叶散热（前后各 6 条）
    for vx in VENT_XS:
        box(s, vx, vx + VENT_W, CY0 - 0.5, IY0 + 0.5, VENT_Z0, VENT_Z1, val=False)
        box(s, vx, vx + VENT_W, IY1 - 0.5, CY1 + 0.5, VENT_Z0, VENT_Z1, val=False)

    # 四角螺丝柱（板宽之外）
    for sx in SCREW_X:
        for sy in SCREW_Y:
            y0 = IY0 if sy < 0 else PCB_Y1
            y1 = PCB_Y0 if sy < 0 else IY1
            box(s, sx - BOSS_W / 2, sx + BOSS_W / 2, y0, y1, FLOOR_T, LID_Z0)

    # 板支撑：左端导入台 + 右端支撑台 + 两条纵筋（避开 B 面 R36 x 88.3..91.7）
    box(s, IX0, 26.0, IY0, IY1, FLOOR_T, PCB_Z0)
    box(s, 98.0, IX1, PCB_Y0, PCB_Y1, FLOOR_T, PCB_Z0)
    box(s, 26.0, 98.0, PCB_Y0, PCB_Y0 + 2.0, FLOOR_T, PCB_Z0)
    box(s, 26.0, 87.5, PCB_Y1 - 2.0, PCB_Y1, FLOOR_T, PCB_Z0)
    box(s, 92.5, 98.0, PCB_Y1 - 2.0, PCB_Y1, FLOOR_T, PCB_Z0)

    # M2 自攻底孔
    for sx in SCREW_X:
        for sy in SCREW_Y:
            cyl(s, sx, sy, FLOOR_T, LID_Z0 + 0.1, M2_PILOT, val=False)

    # 底部脚垫凹槽
    for (fx, fy) in FEET:
        cyl(s, fx, fy, -0.1, FOOT_D, FOOT_R, val=False)

    return s


# ----------------------------------------------------------------------------
# 上盖
# ----------------------------------------------------------------------------
def build_lid():
    s = np.zeros((NX, NY, NZ), bool)

    # 1) 框架（全外形）
    rbox(s, CX0, CX1, CY0, CY1, LID_Z0, FRAME_TOP - CH, R_OUT)
    # 2) 框架倒角
    rbox(s, CX0 + CH, CX1 - CH, CY0 + CH, CY1 - CH,
         FRAME_TOP - CH, FRAME_TOP, R_OUT - CH)
    # 3) 中央面板
    rbox(s, PANEL[0], PANEL[1], PANEL[2], PANEL[3],
         FRAME_TOP, TOP_Z - CH, PANEL[4])
    # 4) 面板倒角
    rbox(s, PANEL[0] + CH, PANEL[1] - CH, PANEL[2] + CH, PANEL[3] - CH,
         TOP_Z - CH, TOP_Z, PANEL[4] - CH)

    # 5) 下腔掏空（留 2.5mm 顶皮 + 2.5mm 侧壁，减重约 45%）
    rbox(s, CX0 + T, CX1 - T, CY0 + T, CY1 - T,
         LID_Z0, FRAME_TOP - SKIN_T, R_IN, val=False)

    # 贯穿式导光条槽（前框）
    box(s, LIGHTBAR[0], LIGHTBAR[1], LIGHTBAR[2], LIGHTBAR[3],
        LID_Z0 - 0.2, FRAME_TOP + 0.2, val=False)

    # 铭牌凹槽
    box(s, NAMEPOCKET[0], NAMEPOCKET[1], NAMEPOCKET[2], NAMEPOCKET[3],
        TOP_Z - NAMEPOCKET_D, TOP_Z + 0.2, val=False)

    # 按键孔（贯穿面板 + 框架）
    cyl(s, SW_POS[0], SW_POS[1], 9.0, TOP_Z + 0.2, SW_R, val=False)

    # 天线 FPC 凹槽
    box(s, *ANT_POCKET, val=False)

    # 螺丝过孔 + 沉头（沉头在框架顶面，面板主体保持干净）
    for sx in SCREW_X:
        for sy in SCREW_Y:
            cyl(s, sx, sy, LID_Z0 - 0.1, TOP_Z + 0.1, M2_CLEAR, val=False)
            cyl(s, sx, sy, FRAME_TOP - CBORE_D, FRAME_TOP + 0.1, CBORE_R, val=False)

    return s


# ----------------------------------------------------------------------------
# TPU 按键帽（单独打印件）
# ----------------------------------------------------------------------------
CAP_R_SHAFT = 3.2
CAP_R_HEAD = 4.5
CAP_Z_SHAFT = 16.0
CAP_Z_TAPER = 16.75
CAP_Z_HEAD = 18.0
CAP_Z_TOP = 19.0


def _cap_radius(z):
    if z < CAP_Z_SHAFT:
        return CAP_R_SHAFT
    if z < CAP_Z_TAPER:
        t = (z - CAP_Z_SHAFT) / (CAP_Z_TAPER - CAP_Z_SHAFT)
        return CAP_R_SHAFT + (CAP_R_HEAD - CAP_R_SHAFT) * t
    if z < CAP_Z_HEAD:
        return CAP_R_HEAD
    if z < CAP_Z_TOP:
        t = (z - CAP_Z_HEAD) / (CAP_Z_TOP - CAP_Z_HEAD)
        return CAP_R_HEAD * math.sqrt(max(0.0, 1.0 - t * t))
    return 0.0


def build_button():
    """在独立小网格里体素化按键帽。"""
    ox, oy, oz = -5.0, -5.0, 0.0
    nx = int(round(10.0 / H))
    ny = int(round(10.0 / H))
    nz = int(round(19.5 / H))
    s = np.zeros((nx, ny, nz), bool)
    xs = ox + (np.arange(nx) + 0.5) * H
    ys = oy + (np.arange(ny) + 0.5) * H
    zs = oz + (np.arange(nz) + 0.5) * H
    dx = xs[:, None] - 0.0
    dy = ys[None, :] - 0.0
    rr = np.hypot(dx, dy)
    for k, z in enumerate(zs):
        r = _cap_radius(z)
        if r <= 0.0:
            continue
        s[:, :, k] = rr <= r
    return s, (ox, oy, oz)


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
    """在边上插入 Steiner 点（含跨平面 T 型接头），再扇形三角化。"""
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


def greedy_mesh(solid, origin=None):
    """返回 (verts Nx3, faces Mx3)，单位 mm。"""
    ox, oy, oz = origin if origin else (X0, Y0, Z0)
    tris = _tessellate(_extract_quads(solid))
    n = len(tris)
    verts = [t[0] for t in tris] + [t[1] for t in tris] + [t[2] for t in tris]
    faces = [(k, n + k, 2 * n + k) for k in range(n)]
    v = np.array(verts, float)
    v[:, 0] = ox + v[:, 0] * H
    v[:, 1] = oy + v[:, 1] * H
    v[:, 2] = oz + v[:, 2] * H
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
def write_stl(path, verts, faces, header=b"Arctic603 Ridge enclosure"):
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
    P[:, 0] -= 64.0
    P[:, 1] -= 22.75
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
    W, Hh = 1300, 1000
    s = []
    s.append('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" width="%d" height="%d" '
             'font-family="Microsoft YaHei, sans-serif">' % (W, Hh, W, Hh))
    s.append('<rect width="100%" height="100%" fill="#fafafa"/>')
    s.append('<style>text{font-size:12px;fill:#333}'
             '.d{stroke:#c0392b;stroke-width:1;fill:none}'
             '.o{stroke:#1f2937;stroke-width:1.8;fill:none}'
             '.f{fill:#e8eef6;stroke:#1f2937;stroke-width:1}'
             '.p{fill:#d6e4f0;stroke:#1f2937;stroke-width:1}'
             '.t{stroke:#2e7d32;stroke-width:1.2;stroke-dasharray:5 3;fill:none}'
             '.h{fill:#f1c40f;stroke:#b7950b;stroke-width:.8}'
             '.lbl{font-size:11px;fill:#2e7d32}'
             '.ttl{font-size:15px;font-weight:600;fill:#111}</style>')

    def dim(x1, y1, x2, y2, label, dy=-5):
        s.append('<line class="d" x1="%.1f" y1="%.1f" x2="%.1f" y2="%.1f"/>' % (x1, y1, x2, y2))
        s.append('<text x="%.1f" y="%.1f" text-anchor="middle">%s</text>'
                 % ((x1 + x2) / 2, (y1 + y2) / 2 + dy, label))

    # ---- 俯视图 ----
    sc = 8.0
    ox, oy = 150, 90
    bx0 = ox + (CX0 - PCB_X0) * sc
    bx1 = ox + (CX1 - PCB_X0) * sc
    by0 = oy
    by1 = oy + (CY1 - CY0) * sc
    px0 = ox
    px1 = ox + PCB_X1 * sc
    py0 = oy + (PCB_Y0 - CY0) * sc
    py1 = oy + (PCB_Y1 - CY0) * sc

    s.append('<text class="ttl" x="150" y="52">俯视图（含 PCB 轮廓）</text>')
    s.append('<rect class="f" x="%.1f" y="%.1f" width="%.1f" height="%.1f"/>' % (px0, py0, px1 - px0, py1 - py0))
    s.append('<rect class="o" x="%.1f" y="%.1f" width="%.1f" height="%.1f" rx="%.1f"/>'
             % (bx0, by0, bx1 - bx0, by1 - by0, R_OUT * sc))
    # 中央面板
    s.append('<rect class="p" x="%.1f" y="%.1f" width="%.1f" height="%.1f" rx="%.1f"/>'
             % (ox + (PANEL[0] - PCB_X0) * sc, oy + (PANEL[2] - CY0) * sc,
                (PANEL[1] - PANEL[0]) * sc, (PANEL[3] - PANEL[2]) * sc, PANEL[4] * sc))
    # 内腔
    s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="none" stroke="#7f8c8d" '
             'stroke-width="1" stroke-dasharray="5 3"/>'
             % (ox + (IX0 - PCB_X0) * sc, oy + (IY0 - CY0) * sc,
                (IX1 - IX0) * sc, (IY1 - IY0) * sc))
    # 铭牌凹槽
    s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="none" stroke="#8e44ad" '
             'stroke-width="1.2" stroke-dasharray="4 3"/>'
             % (ox + (NAMEPOCKET[0] - PCB_X0) * sc, oy + (NAMEPOCKET[2] - CY0) * sc,
                (NAMEPOCKET[1] - NAMEPOCKET[0]) * sc, (NAMEPOCKET[3] - NAMEPOCKET[2]) * sc))
    # 导光条槽
    s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="#f1c40f" stroke="#b7950b" stroke-width="1"/>'
             % (ox + (LIGHTBAR[0] - PCB_X0) * sc, oy + (LIGHTBAR[2] - CY0) * sc,
                (LIGHTBAR[1] - LIGHTBAR[0]) * sc, (LIGHTBAR[3] - LIGHTBAR[2]) * sc))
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
    # 按键
    s.append('<circle cx="%.1f" cy="%.1f" r="%.1f" fill="#ecf0f1" stroke="#7f8c8d" stroke-width="1.2"/>'
             % (ox + SW_POS[0] * sc, oy + (SW_POS[1] - CY0) * sc, SW_R * sc))
    # 侧百叶
    for vx in VENT_XS:
        for yy in (CY0 - 0.5, IY1 - 0.5):
            s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="#bdc3c7" stroke="#7f8c8d" stroke-width=".8"/>'
                     % (ox + vx * sc, oy + (yy - CY0) * sc, VENT_W * sc, 3.0 * sc))
    # 脚垫
    for (fx, fy) in FEET:
        s.append('<circle cx="%.1f" cy="%.1f" r="%.1f" fill="none" stroke="#16a085" '
                 'stroke-width="1" stroke-dasharray="3 2"/>'
                 % (ox + fx * sc, oy + (fy - CY0) * sc, FOOT_R * sc))

    dim(bx0, by1 + 30, bx1, by1 + 30, "外壳 92.0 mm")
    dim(bx0 - 20, by0, bx0 - 20, by1, "59.0")
    s.append('<text class="lbl" x="%.1f" y="%.1f">PCB 105.1 × 45.1</text>' % (px0, py0 - 10))
    s.append('<text class="lbl" x="%.1f" y="%.1f">J1 OBD 公头（外露，左端开放）</text>' % (ox - 17 * sc, by1 + 56))
    s.append('<text class="lbl" x="%.1f" y="%.1f">J4 Type-C（右端壁开孔）</text>' % (ox + 80 * sc, by1 + 56))
    s.append('<text class="lbl" x="%.1f" y="%.1f">黄=导光条槽  紫虚=铭牌凹槽  绿虚=脚垫  灰虚=内腔</text>'
             % (ox + 20 * sc, by1 + 76))

    # ---- 侧视图（x-z）----
    sy0 = 900
    sc2 = 8.0
    ox2 = 150

    def SX(x):
        return ox2 + (x - PCB_X0) * sc2

    def SY(z):
        return sy0 - z * sc2

    s.append('<text class="ttl" x="150" y="%d">侧视图（x-z 剖面，Z 向分层）</text>' % (sy0 - 225))
    # 外轮廓（左端 z=5.5..12.5 为开口）
    sil = [(CX0, 0.0), (CX1, 0.0), (CX1, FRAME_TOP), (PANEL[1], FRAME_TOP),
           (PANEL[1], TOP_Z), (PANEL[0], TOP_Z), (PANEL[0], FRAME_TOP),
           (CX0, FRAME_TOP), (CX0, LID_Z0), (IX0, LID_Z0),
           (IX0, 5.5), (CX0, 5.5)]
    s.append('<polygon class="o" points="%s" fill="#f4f7fb"/>'
             % " ".join("%.1f,%.1f" % (SX(x), SY(z)) for (x, z) in sil))
    # 内腔
    s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="#dce8f4" stroke="#7f8c8d" '
             'stroke-width="1" stroke-dasharray="5 3"/>'
             % (SX(IX0), SY(FRAME_TOP), (IX1 - IX0) * sc2, (FRAME_TOP - FLOOR_T) * sc2))
    # PCB
    s.append('<rect x="%.1f" y="%.1f" width="%.1f" height="%.1f" fill="#e8eef6" stroke="#1f2937" stroke-width="1.4"/>'
             % (SX(PCB_X0), SY(PCB_Z1), PCB_X1 * sc2, (PCB_Z1 - PCB_Z0) * sc2))
    # 分型面
    s.append('<line x1="%.1f" y1="%.1f" x2="%.1f" y2="%.1f" stroke="#8e44ad" stroke-width="1.2" '
             'stroke-dasharray="6 3"/>' % (SX(CX0) - 12, SY(LID_Z0), SX(CX1) + 12, SY(LID_Z0)))
    s.append('<line x1="120" y1="%d" x2="1240" y2="%d" stroke="#999" stroke-width="1"/>' % (sy0, sy0))
    dim(SX(CX0), sy0 + 26, SX(CX1), sy0 + 26, "92.0")
    dim(SX(CX0) - 24, SY(CZ1), SX(CX0) - 24, sy0, "26.0")
    dim(SX(CX0) - 24, sy0, SX(PCB_X0), sy0, "18.0", dy=14)
    # 右侧分层标注
    notes = [
        (CZ1, "面板顶 z=%.1f（三级阶梯最高面）" % TOP_Z),
        (FRAME_TOP, "框架顶 z=%.1f（四周平台）" % FRAME_TOP),
        (LID_Z0, "分型面 z=%.1f（Y1 4.10mm 上方留 1.05mm）" % LID_Z0),
        (PCB_Z1, "PCB z %.2f..%.2f（B 面 U10 让位 2.75mm）" % (PCB_Z0, PCB_Z1)),
        (FLOOR_T, "底板 z=0..%.1f" % FLOOR_T),
    ]
    for (z, txt) in notes:
        yy = SY(z)
        s.append('<line x1="%.1f" y1="%.1f" x2="%.1f" y2="%.1f" stroke="#95a5a6" stroke-width=".8"/>'
                 % (SX(CX1) + 4, yy, SX(CX1) + 18, yy))
        s.append('<text class="lbl" x="%.1f" y="%.1f">%s</text>' % (SX(CX1) + 22, yy + 4, txt))
    s.append('<text class="lbl" x="%.1f" y="%.1f">← 左端开放（J1 OBD 公头插出）</text>'
             % (SX(CX0) - 40, SY(0.0) + 46))

    s.append('</svg>')
    open(path, "w", encoding="utf-8").write("\n".join(s))


# ----------------------------------------------------------------------------
def _volume(v, f):
    vol = 0.0
    for t in f:
        a, b, c = v[t[0]], v[t[1]], v[t[2]]
        vol += float(np.dot(a, np.cross(b, c))) / 6.0
    return abs(vol)


def _nonmanifold(f):
    e = {}
    for t in f:
        for a, b in ((t[0], t[1]), (t[1], t[2]), (t[2], t[0])):
            k = (min(a, b), max(a, b))
            e[k] = e.get(k, 0) + 1
    return sum(1 for c in e.values() if c != 2)


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    out = os.path.join(here, "stl")
    os.makedirs(out, exist_ok=True)

    log = []
    log.append("Arctic603 Ridge (REV2) enclosure generator")
    log.append("grid %d x %d x %d = %.2f M voxels @ %.2fmm  origin(%.2f, %.2f, %.2f)"
               % (NX, NY, NZ, NX * NY * NZ / 1e6, H, X0, Y0, Z0))
    log.append("enclosure %.1f x %.1f x %.1f mm | wall %.1f | floor %.1f | split z=%.1f | panel z=%.1f"
               % (CX1 - CX0, CY1 - CY0, CZ1, T, FLOOR_T, LID_Z0, TOP_Z))

    for name, fn in (("base", build_base), ("lid", build_lid)):
        s = fn()
        v, f = greedy_mesh(s)
        log.append("%-4s %5.1f%% filled | %5d verts %5d tris | vol %9.1f mm3 | "
                   "bbox [%.2f %.2f %.2f]..[%.2f %.2f %.2f] | non-manifold %d"
                   % (name, 100.0 * s.sum() / s.size, len(v), len(f), _volume(v, f),
                      v[:, 0].min(), v[:, 1].min(), v[:, 2].min(),
                      v[:, 0].max(), v[:, 1].max(), v[:, 2].max(), _nonmanifold(f)))
        p = os.path.join(out, "Arctic603_Ridge_%s.stl" % name)
        write_stl(p, v, f)
        log.append("     -> %s  %.1f KB" % (p, os.path.getsize(p) / 1024))
        try:
            render_jpg(os.path.join(out, "preview_%s.jpg" % name), v, f,
                       title="Arctic603 Ridge %s" % name)
        except Exception as ex:
            log.append("     render skipped: %s" % ex)

    # 按键帽
    sb, org = build_button()
    vb, fb = greedy_mesh(sb, org)
    log.append("btn  %5.1f%% filled | %5d verts %5d tris | vol %9.1f mm3 | non-manifold %d"
               % (100.0 * sb.sum() / sb.size, len(vb), len(fb), _volume(vb, fb), _nonmanifold(fb)))
    pb = os.path.join(out, "Arctic603_Ridge_button.stl")
    write_stl(pb, vb, fb, header=b"Arctic603 Ridge TPU button cap")
    log.append("     -> %s  %.1f KB" % (pb, os.path.getsize(pb) / 1024))

    write_drawing(os.path.join(out, "Arctic603_Ridge_drawing.svg"))
    log.append("done")
    txt = "\n".join(log)
    open(os.path.join(out, "build_log.txt"), "w", encoding="utf-8").write(txt)
    print(txt)


if __name__ == "__main__":
    main()