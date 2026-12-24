# 正式版归档（releases）

一版一目录。每个版本目录里放**该版本对外的全部交付物** + `SHA256SUMS.txt` 校验和，
目录内容一旦归档就不再修改；改版请新开 `vX.Y/`。

| 版本 | 日期 | 说明 | DRC | 目录 |
|---|---|---|---|---|
| V1.2 | 2026-12-24 | USB 隔离改版（ADuM4160）、DRC/ERC 归零、协议与外壳文档、嘉立创 SMT 包 | 0 violation / 0 unconnected | [v1.2/](v1.2/) |
| V1.1 | — | 已被 V1.2 取代（去排针 + 去隔离）。选型记录见 [`docs/V1.1_SELECTION.md`](../docs/V1.1_SELECTION.md) | — | 未归档 |

## 每个版本目录里有什么

| 文件 | 用途 |
|---|---|
| `v1.2/Arctic603_V1.2_fab.zip` | **制板包**：Gerber + 钻孔 + Pos + BOM + 预览图 + DRC/ERC 报告 |
| `v1.2/Arctic603_V1.2_jlcpcb_smt.zip` | **嘉立创 SMT 上传包**：Gerber + 钻孔 + BOM + CPL + 下单说明 |
| `v1.2/jlc/Arctic603_BOM_V1.2.csv` | 嘉立创 BOM（74 贴装位） |
| `v1.2/jlc/Arctic603_CPL_V1.2.csv` | 贴片坐标（Y 轴已翻转，单位 mm） |
| `v1.2/source/Arctic603_V1.2_source.zip` | 源码归档（`git archive` 导出，与 tag 一致） |
| `v1.2/SHA256SUMS.txt` | 上述文件的 SHA-256 |
| `v1.2/RELEASE_NOTES.md` | 本版说明、交付物清单、已知问题 |

## 校验

```bash
# Windows
certutil -hashfile Arctic603_V1.2_fab.zip SHA256

# Linux / macOS（在版本目录内执行）
sha256sum -c SHA256SUMS.txt
```

## 重新生成

```bash
python tools/scripts/package_release.py              # 默认 v1.2，源码归档取 tag v1.2
python tools/scripts/package_release.py --no-source  # 无 git 环境时跳过源码归档
```

打包脚本会先调用 `tools/scripts/jlc_bom_cpl.py` 生成嘉立创 BOM/CPL，
再把 `fab/`、`docs/preview/`、DRC/ERC 报告打成制板包，最后统一计算校验和。

> `fab/` 里的 Gerber/钻孔/Pos/BOM 由 `tools/export_v12.ps1` 从 KiCad 工程直接导出，
> 打包前若改过板子，请先跑一次导出脚本，保证归档内容与工程一致。