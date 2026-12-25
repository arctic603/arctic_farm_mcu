# -*- coding: utf-8 -*-
"""
正交三视图 + 装配图（JPEG 输出）

top   : 俯视，叠加 PCB 轮廓 / 器件包围盒 —— 校验开孔对齐
front : 前视（沿 -y 看），叠加 PCB 侧剖面 —— 校验 Z 向分层与净空
side  : 侧视（沿 +x 看），叠加 PCB —— 校验壁厚与裙边
asm   : 等轴测装配图（底座 + PCB + 器件 + 上盖半透明）
"""
import sys, os
import numpy as np
from PIL import Image, ImageDraw, ImageFont

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_enclosure as G

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "stl")

FONT = "C:/Windows/Fonts/msyh.ttc"


def F(sz):
    try:
        return ImageFont.truetype(FONT, sz)
    except Exception:
        return ImageFont.load_default()


# 关键器件包围盒（KiCad 实测 bbox + STEP 实测高度，mm）
PARTS = [
    ("U9 ESP32-C3", 78.04, 97.78, 7.83, 22.68, G.PCB_Z1, G.PCB_Z1 + 3.24, "A"),
    ("U10 ADuM4160", 80.05, 91.96, 31.26, 42.23, G.PCB_Z0 - 2.75, G.PCB_Z0, "B"),
    ("Y1 8MHz", 42.65, 48.36, 11.45, 23.56, G.PCB_Z1, G.PCB_Z1 + 4.10, "A"),
    ("L2 电感", 33.53, 42.48, 5.43, 12.58, G.PCB_Z1, G.PCB_Z1 + 2.80, "A"),
    ("U1 STM32", 49.28, 62.73, 14.78, 28.23, G.PCB_Z1, G.PCB_Z1 + 1.50, "A"),
    ("U7 buck", 23.23, 30.78, 8.11, 13.78, G.PCB_Z1, G.PCB_Z1 + 1.50, "A"),
    ("SW1 按键", 50.23, 59.78, 29.88, 34.13, G.PCB_Z1, G.PCB_Z1 + 2.55, "A"),
    ("C15 220uF", 70.18, 74.83, 21.33, 23.68, G.PCB_Z1, G.PCB_Z1 + 2.50, "A"),
    ("J1 OBD", -17.03, 17.33, 2.68, 42.33, G.PCB_Z0, G.PCB_Z0 + 17.80, "A"),
    ("J4 Type-C", 95.73, 105.20, 32.16, 42.85, G.PCB_Z0, G.PCB_Z0 + 3.26, "A"),
]


def _proj(verts, view):
    if view == "top":
        return verts[:, 0], -verts[:, 1], verts[:, 2]
    if view == "front":
        return verts[:, 0], -verts[:, 2], -verts[:, 1]
    return verts[:, 1], -verts[:, 2], verts[:, 0]


def _fit(sx, sy, size, pad, hfrac):
    xmin, xmax = float(np.min(sx)), float(np.max(sx))
    ymin, ymax = float(np.min(sy)), float(np.max(sy))
    sc = min((size - 2 * pad) / max(xmax - xmin, 1e-6),
             (size * hfrac - 2 * pad) / max(ymax - ymin, 1e-6))
    ox = (size - (xmax - xmin) * sc) / 2 - xmin * sc
    oy = (size * hfrac - (ymax - ymin) * sc) / 2 - ymin * sc
    return sc, ox, oy


def ortho(path, verts, faces, view, title="", size=1500, hfrac=0.60):
    img = Image.new("RGB", (size, int(size * hfrac)), (252, 252, 253))
    dr = ImageDraw.Draw(img)
    sx, sy, depth = _proj(verts, view)
    sc, ox, oy = _fit(sx, sy, size, 70, hfrac)

    light = np.array([0.3, -0.5, 0.8]); light /= np.linalg.norm(light)
    order = np.argsort(depth[faces].mean(axis=1))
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
        # 不描边：否则大面三角化的扇形对角线会形成难看的条纹
        dr.polygon([(ox + sx[k] * sc, oy + sy[k] * sc) for k in tri],
                   fill=(g, g, min(255, g + 12)))

    def P(x, y, z):
        a, b, _ = _proj(np.array([[x, y, z]], float), view)
        return (ox + float(a[0]) * sc, oy + float(b[0]) * sc)

    # PCB 轮廓
    pcb = [(G.PCB_X0, G.PCB_Y0, G.PCB_Z0), (G.PCB_X1, G.PCB_Y0, G.PCB_Z0),
           (G.PCB_X1, G.PCB_Y1, G.PCB_Z0), (G.PCB_X0, G.PCB_Y1, G.PCB_Z0)]
    dr.line([P(*q) for q in pcb] + [P(*pcb[0])], fill=(0, 140, 70), width=3)
    # 器件包围盒
    for (nm, x0, x1, y0, y1, z0, z1, side) in PARTS:
        col = (205, 95, 40) if side == "A" else (150, 60, 160)
        for zz in (z0, z1):
            q = [(x0, y0, zz), (x1, y0, zz), (x1, y1, zz), (x0, y1, zz)]
            dr.line([P(*t) for t in q] + [P(*q[0])], fill=col, width=2)
        for t in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]:
            dr.line([P(t[0], t[1], z0), P(t[0], t[1], z1)], fill=col, width=1)

    bar = 20 * sc
    yb = size * hfrac - 26
    dr.line([(70, yb), (70 + bar, yb)], fill=(200, 60, 60), width=3)
    dr.text((70, yb - 20), "20 mm", fill=(200, 60, 60), font=F(20))
    dr.text((70, 12), "%s   [%s]" % (title, view), fill=(20, 20, 30), font=F(26))
    dr.text((70, 44), "绿=PCB   橙=A面器件   紫=B面器件", fill=(90, 90, 100), font=F(19))
    img.save(path, "JPEG", quality=92)


def assembly(path, vb, fb, vl, fl, size=1500, hfrac=0.68):
    """等轴测装配图：底座 + PCB/器件（裁剪到外壳内）+ 上盖半透明"""
    img = Image.new("RGB", (size, int(size * hfrac)), (250, 250, 252))
    dr = ImageDraw.Draw(img, "RGBA")

    az, el = np.radians(-56), np.radians(26)
    ca, sa, ce, se = np.cos(az), np.sin(az), np.cos(el), np.sin(el)

    def proj(P):
        P = np.asarray(P, float).copy()
        P[:, 0] -= 55.0
        P[:, 1] -= 22.0
        x = P[:, 0] * ca - P[:, 1] * sa
        y = P[:, 0] * sa + P[:, 1] * ca
        z = P[:, 2]
        return x, -z * ce + y * se, y * ce + z * se

    allv = np.vstack([vb, vl])
    sx, sy, _ = proj(allv)
    sc, ox, oy = _fit(sx, sy, size, 90, hfrac)

    light = np.array([0.35, -0.55, 0.76]); light /= np.linalg.norm(light)

    def draw_mesh(v, f, alpha, tint):
        sx, sy, dep = proj(v)
        order = np.argsort(dep[f].mean(axis=1))
        for fi in order:
            tri = f[fi]
            a, b, c = v[tri[0]], v[tri[1]], v[tri[2]]
            n = np.cross(b - a, c - a)
            ln = np.linalg.norm(n)
            if ln < 1e-12:
                continue
            n /= ln
            lam = abs(float(np.dot(n, light)))
            g = int(104 + 108 * lam)
            col = (int(g * tint[0]), int(g * tint[1]), int(g * tint[2]), alpha)
            dr.polygon([(ox + sx[k] * sc, oy + sy[k] * sc) for k in tri], fill=col)

    def draw_box(x0, x1, y0, y1, z0, z1, col, clip=True):
        if clip:
            x0, x1 = max(x0, G.CX0), min(x1, G.CX1)
            y0, y1 = max(y0, G.CY0), min(y1, G.CY1)
            z0, z1 = max(z0, G.CZ0), min(z1, G.CZ1)
            if x1 <= x0 or y1 <= y0 or z1 <= z0:
                return
        c = [(x0, y0, z0), (x1, y0, z0), (x1, y1, z0), (x0, y1, z0),
             (x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)]
        E = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4),
             (0, 4), (1, 5), (2, 6), (3, 7)]
        for i, j in E:
            x, y, _ = proj(np.array([c[i], c[j]], float))
            dr.line([(ox + x[0] * sc, oy + y[0] * sc),
                     (ox + x[1] * sc, oy + y[1] * sc)], fill=col, width=2)

    draw_mesh(vb, fb, 255, (0.60, 0.64, 0.70))
    draw_box(G.PCB_X0, G.PCB_X1, G.PCB_Y0, G.PCB_Y1, G.PCB_Z0, G.PCB_Z1, (0, 150, 75, 255))
    for (nm, x0, x1, y0, y1, z0, z1, side) in PARTS:
        draw_box(x0, x1, y0, y1, z0, z1,
                 (215, 105, 45, 255) if side == "A" else (150, 60, 160, 255))
    draw_mesh(vl, fl, 96, (0.52, 0.60, 0.80))

    dr.text((90, 14), "Arctic603 Ridge (REV2) — 装配等轴测（上盖半透明）", fill=(20, 20, 30), font=F(28))
    dr.text((90, 50), "绿=PCB   橙=A面器件   紫=B面器件   灰=底座   蓝=上盖   J1/J4 仅显示壳内段",
            fill=(90, 90, 100), font=F(19))
    bar = 20 * sc
    yb = size * hfrac - 28
    dr.line([(90, yb), (90 + bar, yb)], fill=(200, 60, 60), width=3)
    dr.text((90, yb - 20), "20 mm", fill=(200, 60, 60), font=F(20))
    img.save(path, "JPEG", quality=92)


if __name__ == "__main__":
    vb = fb = vl = fl = None
    for name, fn in (("base", G.build_base), ("lid", G.build_lid)):
        s = fn()
        v, f = G.greedy_mesh(s)
        if name == "base":
            vb, fb = v, f
        else:
            vl, fl = v, f
        for view in ("top", "front", "side"):
            p = os.path.join(OUT, "diag_%s_%s.jpg" % (name, view))
            ortho(p, v, f, view, title="Arctic603 Ridge (REV2) %s" % name)
            print("ok", p)
    p = os.path.join(OUT, "assembly.jpg")
    assembly(p, vb, fb, vl, fl)
    print("ok", p)