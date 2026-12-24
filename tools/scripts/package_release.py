# -*- coding: utf-8 -*-
"""
生成正式版归档交付物
====================

从仓库工作区直接打包，产出 releases/<版本>/ 下的全部交付物与校验和：

    releases/v1.2/
    ├── Arctic603_V1.2_fab.zip            制板包（gerber/drill/pos/bom + 预览 + DRC/ERC 报告）
    ├── Arctic603_V1.2_jlcpcb_smt.zip     嘉立创 SMT 上传包（由 jlc_bom_cpl.py 生成）
    ├── jlc/Arctic603_BOM_V1.2.csv        嘉立创 BOM
    ├── jlc/Arctic603_CPL_V1.2.csv        贴片坐标
    ├── source/Arctic603_V1.2_source.zip  源码归档（git archive，与 tag 一致）
    └── SHA256SUMS.txt                    上述文件（除自身）的 SHA-256

用法
----
    python tools/scripts/package_release.py                 # 默认版本 v1.2，tag 缺失时退回 HEAD
    python tools/scripts/package_release.py --no-source     # 不生成源码归档（无 git 环境）
    python tools/scripts/package_release.py --ref HEAD      # 指定 git 归档引用

依赖：仅标准库 + git（可选，仅 --source 需要）。
"""
import argparse
import hashlib
import os
import subprocess
import sys
import zipfile

PRJ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
GIT = r"G:\Git\cmd\git.exe"

VERSION = "v1.2"
TAG = "V1.2"


def sha256(path, chunk=1 << 20):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            b = f.read(chunk)
            if not b:
                break
            h.update(b)
    return h.hexdigest()


def zip_dir(z, src_dir, arc_prefix, patterns=None):
    """把 src_dir 下的文件写入 zip，arc_prefix 为包内目录（如 'gerber/'）。"""
    if not os.path.isdir(src_dir):
        print("  ! 跳过（不存在）：%s" % src_dir)
        return 0
    n = 0
    for name in sorted(os.listdir(src_dir)):
        p = os.path.join(src_dir, name)
        if not os.path.isfile(p):
            continue
        if patterns and not any(name.endswith(x) for x in patterns):
            continue
        z.write(p, arc_prefix + name)
        n += 1
    return n


def zip_files(z, pairs):
    """pairs: [(绝对路径, 包内路径)]，只写入存在的文件。"""
    n = 0
    for src, arc in pairs:
        if os.path.isfile(src):
            z.write(src, arc)
            n += 1
        else:
            print("  ! 跳过（不存在）：%s" % src)
    return n


def build_fab_zip(rel):
    out = os.path.join(rel, "Arctic603_%s_fab.zip" % TAG)
    if os.path.exists(out):
        os.remove(out)
    pv = os.path.join(PRJ, "docs", "preview")
    preview = [
        (os.path.join(pv, "Arctic603_v12_front.pdf"), "preview/Arctic603_v12_front.pdf"),
        (os.path.join(pv, "Arctic603_v12_bottom.pdf"), "preview/Arctic603_v12_bottom.pdf"),
        (os.path.join(pv, "pcb_front.jpg"), "preview/pcb_front.jpg"),
        (os.path.join(pv, "pcb_back.jpg"), "preview/pcb_back.jpg"),
    ]
    total = 0
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        total += zip_dir(z, os.path.join(PRJ, "fab", "gerber"), "gerber/")
        total += zip_dir(z, os.path.join(PRJ, "fab", "drill"), "drill/")
        total += zip_dir(z, os.path.join(PRJ, "fab", "pos"), "pos/")
        total += zip_dir(z, os.path.join(PRJ, "fab", "bom"), "bom/")
        total += zip_files(z, preview)
        total += zip_files(z, [
            (os.path.join(PRJ, "docs", "drc_report.json"), "report/drc_report.json"),
            (os.path.join(PRJ, "docs", "erc_report.json"), "report/erc_report.json"),
            (os.path.join(PRJ, "BOM.md"), "BOM.md"),
        ])
    return out, total


def build_source_zip(rel, ref):
    """用 git archive 导出源码，保证与版本库内容一致。

    * 排除 releases/：交付物单独分发，且避免把上一版源码包再打进来（自引用膨胀）
    * git archive 自带的 zip 后端压缩率很低（同样内容能差一倍），
      所以先出 tar 流，再用 zipfile 以 level 9 重打。
    """
    src_dir = os.path.join(rel, "source")
    os.makedirs(src_dir, exist_ok=True)
    out = os.path.join(src_dir, "Arctic603_%s_source.zip" % TAG)
    if os.path.exists(out):
        os.remove(out)
    exe = GIT if os.path.exists(GIT) else "git"
    cmd = [exe, "-C", PRJ, "archive", "--format=tar",
           "--prefix", "Arctic603_%s/" % TAG, ref,
           "--", ".", ":(exclude)releases"]
    r = subprocess.run(cmd, capture_output=True)
    if r.returncode != 0:
        print("  ! git archive 失败：%s" % r.stderr.decode("utf-8", "replace").strip())
        return None
    import io
    import tarfile
    n = 0
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        with tarfile.open(fileobj=io.BytesIO(r.stdout)) as tf:
            for m in tf:
                if not m.isfile():
                    continue
                data = tf.extractfile(m).read()
                zi = zipfile.ZipInfo(m.name, date_time=(2026, 12, 24, 0, 0, 0))
                zi.compress_type = zipfile.ZIP_DEFLATED
                zi.external_attr = 0o644 << 16
                z.writestr(zi, data, compress_type=zipfile.ZIP_DEFLATED,
                           compresslevel=9)
                n += 1
    return out, n


def build_sums(rel):
    out = os.path.join(rel, "SHA256SUMS.txt")
    lines = []
    for root, dirs, files in os.walk(rel):
        dirs.sort()
        for name in sorted(files):
            p = os.path.join(root, name)
            rp = os.path.relpath(p, rel).replace("\\", "/")
            if rp == "SHA256SUMS.txt":
                continue
            lines.append("%s  %s" % (sha256(p), rp))
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        f.write("# Arctic603 %s 交付物 SHA-256 校验和\n" % TAG)
        f.write("# 校验：certutil -hashfile <文件> SHA256  或  sha256sum -c SHA256SUMS.txt\n")
        f.write("\n".join(lines) + "\n")
    return out, len(lines)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ref", default=VERSION,
                    help="git archive 引用（tag/分支/commit），默认 v1.2")
    ap.add_argument("--no-source", action="store_true", help="跳过源码归档")
    args = ap.parse_args()

    rel = os.path.join(PRJ, "releases", VERSION)
    os.makedirs(rel, exist_ok=True)
    print("输出目录：%s" % rel)

    # 1) 嘉立创 BOM / CPL / SMT 包
    print("\n[1/3] 生成嘉立创 BOM + CPL + SMT 包 ...")
    r = subprocess.run([sys.executable, os.path.join(PRJ, "tools", "scripts",
                                                     "jlc_bom_cpl.py")],
                       capture_output=True, text=True)
    sys.stdout.write(r.stdout)
    if r.returncode != 0:
        print("  ! jlc_bom_cpl.py 返回 %d" % r.returncode)
        sys.stderr.write(r.stderr)

    # 2) 制板包
    print("\n[2/3] 打制板包 ...")
    fab, n = build_fab_zip(rel)
    print("  %s  (%d 个文件, %.0f KB)" % (os.path.basename(fab), n,
                                          os.path.getsize(fab) / 1024))

    # 3) 源码归档
    if not args.no_source:
        print("\n[3/3] 导出源码归档（git archive %s）..." % args.ref)
        src = build_source_zip(rel, args.ref)
        if src:
            print("  %s  (%d 个文件, %.0f KB)" % (os.path.basename(src[0]), src[1],
                                                  os.path.getsize(src[0]) / 1024))

    # 校验和
    sums, cnt = build_sums(rel)
    print("\nSHA256SUMS.txt：%d 个文件" % cnt)
    print("\n完成。releases/%s/ 内容：" % VERSION)
    for name in sorted(os.listdir(rel)):
        p = os.path.join(rel, name)
        if os.path.isfile(p):
            print("  %-38s %8.0f KB" % (name, os.path.getsize(p) / 1024))
        else:
            print("  %-38s <dir>" % name)
    return 0


if __name__ == "__main__":
    sys.exit(main())