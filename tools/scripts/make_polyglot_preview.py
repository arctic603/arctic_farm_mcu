# -*- coding: utf-8 -*-
"""
生成「表面是 MP4、实际是 ZIP」的双格式文件（polyglot）
====================================================

原理
----
* MP4 是 box 结构，播放器顺序读 ftyp -> moov -> mdat，读完 mdat 就停，
  后面的字节它根本不看。
* ZIP 读取器从文件末尾向前找 EOCD（PK\x05\x06），
  并用 EOCD 位置减去中央目录偏移自动算出"前置字节数"，因此前面塞多少数据都能解压。

所以：一个真正的 MP4 视频 + 末尾追加一个 ZIP = 既能播、又能解压。

产物
----
    docs/media/Arctic603_3D_preview.mp4
        - 双击 / 播放器打开：播放 3D 预览轮播视频（真实 H.264/MPEG-4 流）
        - 右键 -> 解压 / unzip：得到 3 张原始 PNG

用法
----
    python tools/scripts/make_polyglot_preview.py
"""
import io
import os
import struct
import zipfile

import cv2
import numpy as np

PRJ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
IMG_DIR = os.path.join(PRJ, "docs", "images")
OUT_DIR = os.path.join(PRJ, "docs", "media")

IMAGES = [
    ("Arctic603_V1.0_Stick_3D_iso.png", "ISO"),
    ("Arctic603_V1.0_Stick_3D_top.png", "TOP"),
    ("Arctic603_V1.0_Stick_3D_bottom.png", "BOTTOM"),
]

W, H = 1600, 900
FPS = 30
HOLD = 2.6      # 每张停留秒数
FADE = 0.6      # 转场秒数
BG = (18, 20, 24)


def load(path):
    img = cv2.imread(path, cv2.IMREAD_COLOR)
    if img is None:
        raise RuntimeError("读图失败: %s" % path)
    return img


def fit(img):
    """等比缩放到 WxH 画布，居中，深灰底。"""
    h, w = img.shape[:2]
    scale = min(W / w, H / h) * 0.92
    nw, nh = int(w * scale), int(h * scale)
    small = cv2.resize(img, (nw, nh), interpolation=cv2.INTER_AREA)
    canvas = np.full((H, W, 3), BG, dtype=np.uint8)
    x, y = (W - nw) // 2, (H - nh) // 2
    canvas[y:y + nh, x:x + nw] = small
    return canvas


def caption(canvas, text):
    """左上角标题条。"""
    cv2.rectangle(canvas, (0, 0), (W, 74), (0, 0, 0), -1)
    cv2.putText(canvas, "Arctic603  V1.0-Stick  3D Preview",
                (30, 34), cv2.FONT_HERSHEY_SIMPLEX, 0.62, (235, 235, 235), 2, cv2.LINE_AA)
    cv2.putText(canvas, text, (30, 62), cv2.FONT_HERSHEY_SIMPLEX,
                0.5, (120, 190, 255), 1, cv2.LINE_AA)


def patch_zip_offsets(zbuf, prefix):
    """把 ZIP 内部所有偏移量加上 prefix，使其成为"绝对偏移"的标准 ZIP。

    Python / Info-ZIP 能容忍"文件开头有附加数据"（会自动算差值），
    但 .NET ZipArchive 和资源管理器不会。补上偏移后两边都能解。
    """
    b = bytearray(zbuf)

    # EOCD: 中央目录起始偏移在 +16
    i = b.rfind(b"PK\x05\x06")
    if i < 0:
        raise RuntimeError("找不到 EOCD")
    cd_off = struct.unpack_from("<I", b, i + 16)[0]
    struct.pack_into("<I", b, i + 16, cd_off + prefix)

    # 逐个中央目录条目: 本地头偏移在 +42
    p = cd_off
    n = 0
    while b[p:p + 4] == b"PK\x01\x02":
        lho = struct.unpack_from("<I", b, p + 42)[0]
        struct.pack_into("<I", b, p + 42, lho + prefix)
        nlen = struct.unpack_from("<H", b, p + 28)[0]
        elen = struct.unpack_from("<H", b, p + 30)[0]
        clen = struct.unpack_from("<H", b, p + 32)[0]
        p += 46 + nlen + elen + clen
        n += 1
    print("  已修正 %d 个中央目录条目的偏移 (+%d)" % (n, prefix))
    return bytes(b)


def build_video(out_path, frames):
    fourcc = cv2.VideoWriter_fourcc(*"mp4v")
    vw = cv2.VideoWriter(out_path, fourcc, FPS, (W, H))
    if not vw.isOpened():
        raise RuntimeError("VideoWriter 打开失败（缺 mp4v 编码器）")

    n_hold = int(HOLD * FPS)
    n_fade = int(FADE * FPS)
    n = len(frames)

    for i in range(n):
        cur = frames[i]
        nxt = frames[(i + 1) % n]
        for _ in range(n_hold):
            vw.write(cur)
        for k in range(1, n_fade + 1):
            a = k / (n_fade + 1)
            vw.write(cv2.addWeighted(cur, 1 - a, nxt, a, 0))
    vw.release()


def main():
    os.makedirs(OUT_DIR, exist_ok=True)
    out_mp4 = os.path.join(OUT_DIR, "Arctic603_3D_preview.mp4")

    frames = []
    for name, label in IMAGES:
        p = os.path.join(IMG_DIR, name)
        if not os.path.isfile(p):
            raise RuntimeError("缺图: %s" % p)
        c = fit(load(p))
        caption(c, "%s   %s" % (label, name))
        frames.append(c)
        print("  载入 %-38s %s" % (name, str(load(p).shape[1::-1])))

    print("\n生成视频流 ...")
    build_video(out_mp4, frames)
    size_mp4 = os.path.getsize(out_mp4)
    print("  MP4 %d 字节 (%.0f KB)" % (size_mp4, size_mp4 / 1024))

    # 打 ZIP 到内存
    print("\n打包 PNG ...")
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name, _ in IMAGES:
            z.write(os.path.join(IMG_DIR, name), name)
        z.writestr("README.txt",
                   "Arctic603 V1.0-Stick 3D 预览图\r\n"
                   "================================\r\n\r\n"
                   "本文件是 MP4 与 ZIP 的双格式（polyglot）文件：\r\n"
                   "  * 用播放器打开 -> 播放 3D 预览轮播视频\r\n"
                   "  * 用解压软件打开 -> 得到这 3 张原始 PNG\r\n")
    zip_bytes = buf.getvalue()
    print("  ZIP %d 字节 (%.0f KB)" % (len(zip_bytes), len(zip_bytes) / 1024))

    # 修正偏移，使其成为标准 ZIP（Windows 也能解）
    zip_bytes = patch_zip_offsets(zip_bytes, size_mp4)

    # 追加到 MP4 末尾
    with open(out_mp4, "ab") as f:
        f.write(zip_bytes)
    total = os.path.getsize(out_mp4)
    print("\n合成完成: %s" % out_mp4)
    print("  总计 %d 字节 (%.0f KB) = MP4 %d + ZIP %d"
          % (total, total / 1024, size_mp4, len(zip_bytes)))
    return out_mp4


if __name__ == "__main__":
    main()