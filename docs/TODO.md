# 项目待办清单（唯一入口）

> 更新时间：2026-12-31（A 项全部完成）
> 规则：**从上往下按顺序做，做完就勾掉；不再每轮问用户选哪项**。
> 只有遇到「需要用户决策 / 需要烧录或编译硬件 / 需要物理板子 / 涉及提交 SVN」时才停下来问。

---

## A. 纯软件 —— ✅ 全部完成（2026-12-31 晚）

### A1

- [x] **A1.1 原始 SLIP 字节流录制（回放闭环）**
  - `raw_start(path)` / `raw_stop()`：串口 / TCP 的原始读入字节写 `.bin`（回放文件本身不再录；VCI 兼容卡无 SLIP 不录）
  - CAN 视图工具条加「原始流」按钮（录制中变「停止原始流」）；`poll` 返回 `rawRecording` / `rawBytes`
- [x] **A1.2 周期发送改进：失败策略 + UDS 保活**
  - `periodic_add` 增 `failContinue`（失败重试 / 失败即停用），定时列表显示策略
  - `set_keepalive(intervalMs)`：空闲时按周期自动发 `3E 00`（扩展会话保活），设备管理「UDS 事务」里设
- [x] **A1.3 UDS 视图补常用子功能下拉**
  - UDS 视图工具条「常用服务」下拉：`10 01/02/03`、`11 01/02/03`、`19 02`、`14`、`27 01`、`3E 00`
  - `uds_request_from` 新增 `session_programming` / `reset_hard` / `reset_keyoff` / `reset_soft` / `security_seed`
- [x] **A1.4 ISO-TP 发送侧细节参数**
  - `isotp::{encode_single_pad, encode_consecutive_pad}` + `Sender::set_pad`
  - `Tester::{set_fill, set_stmin_override}`；设备管理「ISO-TP 发送选项」：填充 `0xCC`/`0x00`、STmin 覆盖（留空跟随 FC）、29 位开关
- [x] **A1.5 29 位 ISO-TP 寻址（`0x18DAxxF1` / `0x18DAF1xx`）**
  - `isotp::{is_obd29_id, obd29_peer}`；`Session` 对 `0x18DA..` 扩展帧走 ISO-TP（不当 J1939），自动 FC 交换末两字节
  - `Tester::set_extended(true)` 用扩展帧收发；`with_ids(0x18DA00F1, 0x18DAF100)`
- [x] **A1.6 过滤器持久化 + 窗口尺寸记忆**
  - 过滤条件 / 分类显示存 `localStorage`（`af-prefs`），按视图类型共享
  - 窗口宽高存 `%LOCALAPPDATA%\ArcticFarmer\window.txt`（`Builder::setup` 恢复、`on_window_event` 保存）
- [x] **A1.7 CAN 视图体验：列宽拖拽 + 右键菜单**
  - 表头右缘拖动列宽，存 `af-view.widths`；表体右键：复制该行 / 只看此 ID / 只看此通道 / 清除过滤
  - 新增「源通道」过滤输入（`ch`）
- [x] **A1.8 抓包线程（`CaptureJob` 思路）**
  - `Recorder` 改为后台线程 + `mpsc` 通道写 CSV（`poll` 只发文本不阻塞）；停止时 `join` 拿写入行数 / 错误
- [x] **A1.9 J1939 / UDS 故障码汇总视图**
  - 新增「故障汇总」视图：DM1 / DM2 按 `SA + PGN + SPN + FMI + OC + CM` 去重计数（次数 / 首次 / 最近），可清空
  - `note_dm_faults` 在收到 `0xFECA` / `0xFECB` 时累计；`poll` 返回 `faults`
- [x] **A1.10 J1939 数值/信号扩展**
  - 新增 `dbc` 模块（轻量 DBC 解析：`BO_`/`SG_`、Intel/Motorola、有符号/系数/偏移/单位、跳过多路复用）
  - 设备管理「DBC 信号库」加载/卸载；J1939「解析」列追加信号值（如 `EngSpeed=605.50 rpm`）

### A2

- [x] **A2.1 时序校验 P2 / P3**
  - `uds::TimingWarn { P2, P2Star }` + `Tester::{set_p2, poll_timing}`（默认 50 ms / 5000 ms，每事务每级一次）
  - `drive_check` 把超阈告警写成 `warn` 行（报文表告警色）；设备管理「UDS 事务」可改 P2 / P2*
- [x] **A2.2 多设备支持（Transport 多实例）**
  - `Inner.devs: Vec<Device>`（每台自带 `Session` / 链路统计）；`connect` 追加并设为活动；`disconnect(devId?)`；`select_device`
  - `poll` 遍历所有设备读入；`PollOut.devs` / `activeDev`；设备管理「已连接设备」列表：设为活动 / 断开
- [x] **A2.3 可选加载 DBC**
  - 见 A1.10；`load_dbc(path)` / `unload_dbc()`，`poll` 返回 `dbcInfo`；`dbc.rs` 带 5 个单测
- [x] **A2.4 `vci-host` CLI 补 DM1/UDS 解析**
  - 依赖 `vci-bridge`；CAN1 上 J1939 扩展帧输出 PGN 名 + DM1/DM2 故障码 + 仪表数值；11 位 OBD / 29 位 `0x18DA..` 经 ISO-TP 重组输出 UDS 正/负响应 / 读码条数
  - CSV 增加 `note` 列（转义）
- [x] **A2.5 应用打包**
  - `tauri.conf.json`：`bundle.active = true`、`targets = ["nsis"]`；新增 `docs/PACKAGING.md`（开发运行 / 只出 exe / NSIS 安装包 / 发布检查清单）

---

## B. 需要固件改动 / 烧录 / 物理板子（助手可写代码，用户来编译或烧录）

- [ ] **B1 固件补 USB CDC（Type-C 直连）**
  - 硬件通路已通（Type-C → U10 ADuM4160 → PA11/PA12），固件缺 USB 设备栈
  - 要开 `embassy-stm32` 的 `usb` feature + `embassy-usb` / `embassy-usb-serial`（CDC ACM），加 USB 任务收发同一套 SLIP 字节流
- [ ] **B2 固件补设备 SN**（J2534 `PassThruOpen` / `PassThruGetDevice` 需要；命令号在 link 协议里新增）
- [ ] **B3 ESP32-C3 固件（WiFi / TCP 透传）**
  - 仓库目前没有 `esp32/` 工程；决定后建独立工程（ESP-IDF 或 Rust esp-hal）
  - 烧录方法见 `docs/ESP32_FLASH.md`
- [ ] **B4 实机验证（板子到货后）**
  - ① UDS：`0x7DF` / `0x7E0` 请求 → `0x7E8` 应答（默认 250k，必要时 `SET_CAN1_BITRATE` 改 500k）
  - ② J1939：`J1939_CLAIM_ADDRESS` 抓包、250k 收 ECU 报文
  - 注意 V1.4 已删 120Ω 终端电阻
- [ ] **B5 跑马灯实机验证**（上电约 2.76 s 流水 + 往返 + 齐闪，之后 PWR 常亮）
- [ ] **B6 老上位机兼容确认**（`Status` 27→23 字节是破坏性变更；按 `payload_len` 判版本）
- [ ] **B7 PA9 VBUS 检测**（`/USB_VBUS_SENSE` 未用；做「插 USB 才开 CDC」或供电状态上报）

---

## C. 需要用户决策 / 以后

- [ ] **C1 安卓 APP（老丈人用的检测端）** —— **第一版代码完成（2026-12-31），待用户构建 APK 验证**
  - 已做：`android/`（Kotlin 2.2 + Jetpack Compose，Material3）；三页签 仪表 / 故障 / 连接；**用户端不显示报文，只显示仪表 + 人话故障**
  - 已做：WiFi TCP 透传数据源（默认 192.168.4.1:9000，断线重连 / 心跳超时 / 无响应判定）、演示模式、`.bin` 回放
  - 已做：Kotlin 协议子集（SLIP / link / J1939 TP / DM1 / Signals）+ 37 个 JVM 单测（向量与 Rust 测试同源）
  - 待用户：`android>` 下 `gradlew.bat testDebugUnitTest`、`gradlew.bat assembleDebug`；真机联调等 B3（ESP32 固件）
  - 后续：BLE 数据源（等 B3 定义 GATT UUID）、UDS 主动诊断走 **Rust UniFFI 共享 `vci-bridge`**（不扩写 Kotlin 协议栈）；详见 `docs/ANDROID_APP.md`
- [ ] **C2 J2534 兼容层（`PassThru*.dll`，15 个函数）**
  - 农机/重卡更常用 **RP1210**，做之前先确认目标第三方软件用哪个标准；固件另需 B2（SN）
- [ ] **C3 硬件安全提示**：`PROBE_CH1/CH2`（PC0/PC1）直通 ADC 无限流钳位，误碰 12/24V 打穿 MCU；上车前确认终端电阻
- [ ] **C4 ESP32 自动烧录 / IAP**（当前 EN/IO9 不受 STM32 控制，需飞线或改板）

---

## D. 诊断六项基本功能（2026-12-31：PC 端已做，安卓端暂缓）

> 用户明确「先不做安卓，这几项先在 PC 上实现」。
> PC 入口：顶部「新建视图 → 诊断功能」（`diag` 视图），6 个卡片一一对应。
> 安卓将来仍按 §C1 的约定走 **Rust `vci-bridge` + UniFFI**，不在 Kotlin 里另写一套。

**PC 端（`arctic-farmer`）已完成：**

- [x] **读版本信息**：`read_versions` 按 F187 / F188 / F189 / F18A / F18B / F190 / F191 / F195 / F199 依次 `0x22` 读，结果表（值 hex / 文本 / NRC / 超时）进 `poll.versions`，扫描进度 `poll.verScan`
- [x] **读故障码**：UDS `19 02`（UDS 诊断视图 + 诊断功能页按钮）；J1939 DM1（当前）/ DM2（历史）自动累计到故障汇总；诊断功能页显示两边条数
- [x] **清故障码**：UDS `10 03` → `14 FF FF FF`；J1939 `j1939_clear` 发 **PGN 59904 请求** DM11（65235，清当前）/ DM3（65228，清历史）给具体 SA，等 59392 ACK/NACK（1.5 s 超时提示）
  - ✅ 已核实（2026-12-31）：清码不是直接发 DM11，而是发「请求」59904（数据域 3 字节小端 `D3 FE 00` / `CC FE 00`）；`HOST_PROTOCOL.md` 与 `pgn_db` 里旧的「58112 = DM11」写法已改
- [x] **读数据流**：J1939 实时信号（诊断功能页表格，含电瓶电压）+ UDS DID 周期轮询（数据流视图）
- [x] **动作测试**：`io_control` → `0x2F` DID + 控制参数（00 交还 / 01 恢复默认 / 02 冻结 / 03 短期调整）+ 控制状态字节；正响应 `6F` 解析
- [x] **特殊功能**：`routine_control` → `0x31` 子功能 01 启动 / 02 停止 / 03 查结果 + RID + 例程数据；正响应 `71` 解析
- 结果查看：诊断功能页「最近应答」（`poll.udsLast`）+ ISO-TP 行 note

**安卓端（暂缓，D0–D7 保留待办）：**

- [ ] **D0 基础设施**：新建 `vci-uniffi` crate（cdylib，UniFFI 导出 `Session::feed/build_command` + `Tester` 事务 + `Event/AckOutcome`）；
  需要 `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`、`cargo-ndk`、`uniffi-bindgen`；
  Gradle 加 native 构建任务产出 `.so` 并接入生成的 Kotlin 绑定（NDK：`D:\android-ndk-r25c`）
- [ ] **D1 诊断页签**：底部导航改成 仪表 / 故障 / 诊断 / 连接；诊断页 6 个入口卡片
- [ ] **D2–D7 六项功能**：按 PC 端同口径移植（读版本 / 读故障码 / 清故障码 / 读数据流 / 动作测试 `0x2F` / 特殊功能 `0x31`），UDS 事务走 UniFFI，J1939 清码复用 `TX_CAN_FRAME`

---

## 已完成（归档，供对照）

**A 项（2026-12-31 晚，全部完成，见上）**

- [x] A1.1 原始 SLIP 字节流录制 · A1.2 周期失败策略 + UDS 保活 · A1.3 常用服务下拉 · A1.4 ISO-TP 填充/STmin · A1.5 29 位 ISO-TP · A1.6 过滤持久化 + 窗口尺寸 · A1.7 列宽拖拽 + 右键菜单 · A1.8 CSV 后台线程 · A1.9 故障汇总视图 · A1.10 DBC 加载与信号解码
- [x] A2.1 P2/P2* 时序告警 · A2.2 多设备 · A2.3 DBC · A2.4 vci-host DM1/UDS · A2.5 打包配置与文档

**更早**

- [x] J1708 从硬件/固件/协议/上位机全链路删除；`Status` 23 字节（2026-12-30）
- [x] V1.4 固件裁剪（3 路 ADC、删按键、删 j1708 任务）
- [x] `vci-core::isotp`（SF/FF/CF/FC 编解码 + Reassembler + Sender）与 `vci-bridge::Session` 接入、自动 FC
- [x] `vci-core::dm` DM1/DM2 解析（SPN/FMI/OC/CM + 灯状态）
- [x] `vci-bridge` 异常路径测试（半帧 / 截断 / 溢出 / 坏帧恢复等）
- [x] `vci-bridge::uds`（请求编码、应答解析、`Tester` 事务器 + 多帧发送 + 超时/时序可配）
- [x] `vci-bridge::signals`（J1939 数值换算：转速 / 水温 / 机油温度 / 车速 / 油耗 / 油压 / 小时）
- [x] 仪表视图（HUD：转速表 + 数值卡 + DM1 四灯）
- [x] 一键诊断（扩展会话 → 读故障码 → 读 VIN → 回默认会话）
- [x] DID 数据流监控视图（`did_add/toggle/remove/clear`，变化高亮，NRC 显示）
- [x] 实时保存 CSV（`record_start/record_stop`，后台线程）
- [x] CAN / J1939 视图显示设置（绝对/相对首帧/增量时间、周期列、列显隐、列宽，`af-view` 持久化）
- [x] 定时发送（周期帧）列表、UDS 原始请求、状态栏速率
- [x] VCI 兼容卡（旧版 VCI 接口驱动库 `ControlCAN.dll`）数据源、串口 / TCP / 文件回放数据源
- [x] 主题（日间 / 夜间）、多视图 MDI 界面、K 线预留（V1.4 U5 为 DNP）
