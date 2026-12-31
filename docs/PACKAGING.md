# 打包与发布（ArcticFarmer / Tauri 2）

> 对应 `arctic-farmer/`。前端是静态 `web/`（无 Node 依赖），只需 Rust 侧工具链。

## 1. 开发运行（不打包）

```bash
cd F:\farmer
cargo run -p arctic-farmer -j 1
```

首次编译会拉 Tauri / wry / WebView2 绑定，几分钟；之后增量。本机需装 WebView2 Runtime（Win10/11 自带，或之前已确认 148.x）。

## 2. 只出 exe（最快）

```bash
cargo build -p arctic-farmer --release -j 1
# 产物：target\release\ArcticFarmer.exe
```

Tauri 把 `web/` 资源编进 exe，单文件可拷走运行（目标机需 WebView2 Runtime）。

⚠️ 工作区根 `Cargo.toml` 的 `[profile.release]` 开了 `lto = true` + `codegen-units = 1`，
全量编译较慢。想快可临时：

```bash
set CARGO_PROFILE_RELEASE_LTO=false && cargo build -p arctic-farmer --release -j 1
```

## 3. 打安装包（NSIS）

需要 Tauri CLI（一次性）：

```bash
cargo install tauri-cli --version "^2"
```

然后在 `arctic-farmer` 目录（或 `--manifest-path`）：

```bash
cd F:\farmer\arctic-farmer
cargo tauri build --bundles nsis
```

产物：

- `F:\farmer\target\release\ArcticFarmer.exe`
- `F:\farmer\target\release\bundle\nsis\ArcticFarmer_0.1.0_x64-setup.exe`

说明：

- `tauri.conf.json` 里 `bundle.active = true`、`targets = ["nsis"]`、图标为 `icons/`（32/128/256 PNG + icon.ico）。
- 首次打 NSIS 时 Tauri CLI 会联网下载 NSIS 工具，**离线环境请先在联网机器上跑通一次**，或改用 `cargo tauri build --no-bundle` 只出 exe。
- 版本号来自 `tauri.conf.json` 的 `version`（当前 `0.1.0`）；发版前同步改 `Cargo.toml` 的 `version`（workspace 继承 `0.1.0`）。
- 卸载/升级由 NSIS 安装器负责；应用数据只在 `%LOCALAPPDATA%\ArcticFarmer\window.txt`（窗口尺寸记忆），不写注册表。

## 4. 发布前检查清单

- [ ] `cargo test -p vci-core -j 1` / `-p vci-bridge -j 1` / `-p arctic-farmer -j 1` 全绿
- [ ] `cargo fw -j 1`（固件仍可编译）
- [ ] `cargo build -p vci-host -j 1`
- [ ] `cargo tauri build` 出安装包，在干净机器（仅 WebView2 Runtime）上安装运行
- [ ] 版本号 / 图标 / `identifier = com.arctic.farmer` 确认
- [ ] 不要把 `target/` 提交进版本库

## 5. 无 Tauri CLI 的替代

没有 `cargo tauri` 时也可以：

```bash
cargo build -p arctic-farmer --release -j 1
```

把 `ArcticFarmer.exe` 单独分发（绿色版），用压缩包或 zip 自解压分发；安装包只是体验更好。
