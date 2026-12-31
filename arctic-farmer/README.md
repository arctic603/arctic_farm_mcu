# ArcticFarmer

ArcticFarmer —— Arctic603 V1.4 农机诊断 PC 端。**Tauri 2 后端（Rust）+ 纯静态 Web 前端**，不需要 Node / npm。

界面为**多视图窗口**风格：深蓝顶栏（品牌块 + 图标工具条：设备管理 / 新建视图 / 发送数据 /
通道和利用率 / 高级功能 / 工具 / 设置&帮助）+ 可并排、可关闭的视图窗格
（标题栏为「视图N: CAN」等）+ 每个视图自己的工具条 + 表头下过滤行 + 底部状态栏。

```
arctic-farmer/
├── Cargo.toml          # bin 名 ArcticFarmer；tauri 2 + tauri-build + serialport + libloading
├── build.rs            # tauri_build::build()
├── tauri.conf.json     # 窗口 1320x860，frontendDist = ./web
├── icons/              # 32/128/256 PNG + icon.ico（Tauri 必须的文件）
├── vci/                # VCI 兼容驱动库（x64，不入库）：ControlCAN.dll + kerneldlls/
├── src/
│   ├── main.rs         # Tauri command + Event→Row 折算 + DM1 摘要 + UDS 事务 / 一键诊断
│   ├── transport.rs    # 字节通道：文件回放 / TCP / 串口（921600）/ VCI 兼容卡
│   └── vci.rs          # VCI 兼容卡（ControlCAN.dll）FFI：打开 / 收发 / 改波特率
└── web/                # 静态前端（index.html / style.css / app.js）
```

## 运行

在仓库根目录 `F:\farmer`：

```
cargo run -p arctic-farmer -j 1
```

⚠️ **首次编译很重**（Tauri 2 + wry + WebView2 绑定，几百个 crate）。用 `-j 1` 串行，
否则可能把内存吃满。编译通过后第二次起是增量。

## 四种数据源

| 方式 | 说明 | 能发命令？ |
|---|---|---|
| **串口** | USB-TTL 飞线接 USART2（921600 8N1），或以后的 USB CDC 虚拟串口 | ✅ |
| **TCP** | ESP32-C3 WiFi 透传（默认 `192.168.4.1:9000`，按实际改） | ✅ |
| **文件回放** | 抓好的 SLIP 字节流 `.bin` | ❌ |
| **VCI 兼容卡** | 经旧版 VCI 接口驱动库（`ControlCAN.dll`）直连 CAN 总线，板子还没到货时的替代硬件（见下） | ✅ 仅 CAN |

### VCI 兼容卡（USB-CAN）

- 走旧版 **VCI 接口**驱动库（文件名 `ControlCAN.dll`，x64，第三方版权件**不入库**，需自备）：
  `VCI_OpenDevice(4, 0, 0)` → `VCI_InitCAN` + `VCI_StartCAN`（通道 0/1 = CAN1/CAN2，全通滤波）
  → `VCI_Transmit` / `VCI_Receive`。
- 上行 CAN 帧走 `Session::feed_can()`，与串口/TCP 的 `CAN_FRAME` 路径**共用**全部解析：
  J1939（EEC1/ET1/CCVS1/LFE1/DM1…）、ISO-TP 与自动流控、UDS 事务 / 一键诊断。
- 下行：`send_can`、`set_can_bitrate`（改波特率 = 关设备重开重新 Init）、
  `claim_address`（自己拼 `0x18EEFF00 | sa` 的地址声明帧）都能用。
- **不支持**：K 线（`set_kline_baud` / `send_kline` 返回明确错误）、PING/软件复位（无意义）、
  ADC 电池电压（仪表显示 `—`）。`poll` 的 CRC/SLIP 计数恒 0。
- 驱动库查找顺序（按优先级）：
  1. 环境变量 `ARCTIC_VCI_DLL`（任意路径 / 任意文件名）；
  2. exe 同目录的 `vci_dll.dll` 或 `ControlCAN.dll`；
  3. 仓库 `arctic-farmer/vci/` 下的 `vci_dll.dll` 或 `ControlCAN.dll`
     （开发时 exe 在 `target/debug|release`，上两级即仓库根）；
  4. 当前目录的 `arctic-farmer/vci/`、`vci/`；
  5. 系统 PATH / System32。
  驱动库可原样用 `ControlCAN.dll`，也可改名为中立的 `vci_dll.dll` 存放（两者都认，改名优先）。
  `vci/` 里另有 `kerneldlls/kerneldll.ini`、`kerneldlls/USBCAN.dll`（内核 DLL，由驱动库自己加载）。
- 初始波特率两通道都是 250k（J1939 默认）；要跑 500k 的 UDS ECU，连上后在
  「设备管理 → CAN 通道波特率」里把 CAN1 改成 500k 即可（会重开设备生效）。
- 设备类型固定旧版 VCI 接口的 `4`（双通道 USB-CAN 兼容卡）；设备索引固定 0（一次一台）。

⚠️ 别把 USART2 当成 PC 口：它是 STM32 ↔ ESP32 的**内部**串口。PC 直连 Type-C 走
PA11/PA12 的 USB CDC，但 `vci-fw` 目前**没有实现 USB CDC**（见 `docs/PROTOCOLS.md`）。

## 功能

- **仪表视图**（灵感来自农机 HUD）：大圆转速表（0–6000 r/min）+ 6 张数值卡片（车速 / 冷却液温度 / 机油压力 / 燃油消耗 / 发动机小时 / 电池电压）+ 顶部 DM1 四灯（MIL / 停机 / 警告 / 保护）与故障条数；水温 >105 °C 标黄、>110 °C 标红
- **多视图**：`新建视图` 里可开 仪表 / CAN 报文 / SAE J1939 / UDS 诊断 / 诊断功能 / 数据流 / 故障汇总 / 设备管理 / 发送数据；每格带标题栏与关闭按钮，并排显示（启动时默认打开 仪表 + CAN + J1939）
- **CAN 视图**：列 `序号 / 时间标识 / 源通道 / 帧ID / CAN类型 / 方向 / 长度 / 数据`（可选 `周期(ms)` 列），表头下带逐列过滤（时间 / 帧ID / 通道 / 类型 / 方向 / 长度 / 数据）；表头右缘**拖动调列宽**（记住）；表体**右键**：复制该行 / 只看此 ID / 只看此通道 / 清除过滤
- **SAE J1939 视图**：列 `序号 / 帧ID / 时间标识 / 解析 / 长度 / 数据`（可选 `周期(ms)` 列）；DM1 / DM2 行琥珀色高亮并带 SPN 名与 FMI 文本；加载 DBC 后「解析」列追加信号值（如 `EngSpeed=605.50 rpm`）
- **表格显示设置**（CAN / J1939 视图工具条「显示设置」）：时间格式 绝对（连接后秒）/ 相对首帧（秒）/ 增量（与上一行差值 ms）；列显隐（含 `周期(ms)`，即同一「通道+帧ID」相邻帧间隔）；列宽与列显隐存 `localStorage`（`af-view`），过滤条件 / 分类显示存 `af-prefs`；**窗口尺寸**记在 `%LOCALAPPDATA%\ArcticFarmer\window.txt`，下次启动恢复
- **UDS 诊断视图**：`一键诊断`（扩展会话 → 读故障码 → 读 VIN → 回默认会话，带分步进度与结论）、`0x19 02` 读故障码 → DTC 表、`0x14` 清码、`0x10` 会话切换、`0x22` 读 DID、**常用服务下拉**（`10 01/02/03`、`11 01/02/03`、`19 02`、`14`、`27 01`、`3E 00`）、**原始报文输入**（hex，如 `22 F1 90`；≤7 字节单帧，>7 字节自动走 ISO-TP 多帧 FF→等 FC→CF）；负响应 NRC 翻中文
- **UDS 事务**：请求发出后等应答（默认 1 s 超时 → 报文表报超时；中途 `7F xx 78` 自动延长 5 s；都可改）；**P2 / P2* 时序告警**（默认 50 / 5000 ms，超阈只写告警行不终止等待）；**在线保活**（空闲时按周期自动发 `3E 00`）；同一时刻只允许一条在等
- **诊断功能视图**（六项基本功能，对应 `docs/TODO.md` §D）：① **读版本信息** —— 按 F187 备件号 / F188 软件号 / F189 软件版本 / F18A 供应商标识 / F18B 生产日期 / F190 VIN / F191 硬件版本 / F195 供应商软件版本 / F199 编程日期 依次 `0x22`，表格显示 值(hex) / 文本 / 状态（NRC / 超时），自动跳过不支持的项；② **读故障码** —— `19 02` 按钮 + 打开故障汇总，并显示 UDS / J1939 条数；③ **清故障码** —— UDS `10 03` 后 `14 FF FF FF`；**J1939 清码** 向目标 SA 发 PGN 59904 请求 DM11（65235，清当前）/ DM3（65228，清历史），等 59392 ACK/NACK（1.5 s 超时提示），`SA=FF` 为全局请求；④ **读数据流** —— J1939 实时信号表（转速 / 车速 / 水温 / 油压 / 油温 / 油耗 / 工时 / 电瓶电压）+ 打开 DID 轮询；⑤ **动作测试（0x2F）** —— DID + 控制参数（00 交还 / 01 恢复默认 / 02 冻结当前 / 03 短期调整需状态值）+ 控制状态字节，正响应 `6F` 解析；⑥ **特殊功能（0x31 例程）** —— 子功能 01 启动 / 02 停止 / 03 查结果 + RID + 例程数据，正响应 `71` 解析；页面底部「最近应答」显示最近一条 UDS 结果
- **ISO-TP 发送选项**：29 位寻址（`0x18DAxxF1` / `0x18DAF1xx`，扩展帧）、STmin 强制覆盖（留空跟随 ECU 流控帧）、帧尾填充 `0xCC` / `0x00`
- **数据流监控视图**：维护一个 DID 轮询表 —— 每条自定 DID / 周期（≥20 ms）；后台空闲时到期自动发 `0x22`，表格显示 `DID / 名称 / 周期 / 状态 / ON / 值(hex) / 文本 / 次数 / 变化`；值变化时行琥珀色高亮约 1.5 s；可逐条启停 / 删除 / 全部停止 / 清空；负响应或超时在「状态」列红字显示 NRC；常见 DID 自动带名称（F190 VIN、F187 备件号、F191 硬件版本…），未知不猜
- **故障汇总视图**：J1939 DM1（当前）/ DM2（历史）按 `SA + PGN + SPN + FMI + OC + CM` 去重累计 —— `SA / 来源 / SPN / 名称 / FMI / 故障模式 / OC / 次数 / 最近`；「清空汇总」只清本页列表，**清 ECU 里的故障码**去「诊断功能」视图（UDS `14` / J1939 请求 59904）
- **视图工具条**：**实时保存**（后台线程把之后产生的每一行追加写进 CSV，UTF-8 BOM + CRLF；写盘失败自动停并在报文表报错）/ **原始流**（录制串口/TCP 的原始 SLIP 字节流到 `.bin`，可给「文件回放」用；VCI 兼容卡无 SLIP 不录）/ 保存（把当前表格导出 CSV）/ 清空 / 暂停 / 分类显示 / 显示设置
- **发送数据视图**：CAN1 / CAN2、标准·扩展、帧 ID、数据；UDS `10 01` 与 J1939 请求预设；最近发送回填；**K 线发送（预留）**
- **定时发送（周期帧）**：发送视图里维护一个列表 —— 每条自定总线 / 帧 ID / 标准·扩展 / 数据 / 周期（≥20 ms）/ 次数（`-1` = 一直发）/ 失败策略（失败即停用 或 失败后继续重试）；逐条「停止 / 启动 / 删除」；每拍一次 poll 最多发一帧（掉拍不补发）；发送成功会在报文表出现 `Tx` 行（备注「定时」）
- **K 线（预留）**：硬件 V1.4 支持（U5 是 DNP，焊上 L9637D 即可用）。设备管理可设 K 线波特率（4800 / 9600 / 10400 / 38400 / 57600 / 115200，固件默认 9600）；发送数据里可按 hex 发 K 线帧（≤64 字节）；K 线帧在 CAN 视图里以「K线」类型显示；仪表底部有「K 线 ECU 数据」预留区（波特率 / 收到帧数 / 最近一帧）。KWP2000 / KWP1281 数据流（转速 / 水温等）解析待接入
- **设备管理视图**：串口枚举与波特率、TCP、文件回放、VCI 兼容卡；**已连接设备列表（多设备：多次连接叠加，可「设为活动 / 断开」，命令发给活动设备）**；CAN1/CAN2 波特率 9 档；J1939 地址声明；PING / 复位；**UDS 事务**（超时 / `0x78` 延长 / P2 / P2* / 在线保活）；**ISO-TP 发送选项**；**DBC 信号库加载 / 卸载**；ADC 显示
- **主题**：默认日间；`设置&帮助 → 切换 夜间 / 日间`，选择记在 `localStorage`（`af-theme`）
- **状态栏**：`显示错误信息` 复选（控制 CAN 视图是否显示错误行）+ **速率（帧/秒）** + 接收 / 发送 / 错误帧计数 + 连接状态

## 仪表数值来源（J1939，按 J1939-71 换算）

只解公开资料已核对的标准 PGN；无效值（`FF` / `FFFF` / `FFFFFFFF`）不显示，未知 PGN 不猜。

| PGN | 报文 | 量 | 字节（1 基） | 系数 / 偏移 |
|---|---|---|---|---|
| `0xF004` | EEC1 | 发动机转速 | 4–5，u16 LE | ×0.125 r/min |
| `0xFEEE` | ET1 | 冷却液温度 | 1，u8 | ×1 − 40 °C |
| `0xFEEE` | ET1 | 机油温度 | 3–4，u16 LE | ×0.03125 − 273 °C |
| `0xFEF1` | CCVS1 | 车速 | 2–3，u16 LE | ÷256 km/h |
| `0xFEF2` | LFE1 | 燃油消耗率 | 1–2，u16 LE | ×0.05 L/h |
| `0xFEEF` | EFL/P1 | 机油压力 | 4，u8 | ×4 kPa |
| `0xFEE5` | EH | 发动机小时 | 1–4，u32 LE | ×0.05 h |

电池电压取 ADC 的 `VBAT`（100k/10k 分压 ×11），不依赖总线。

## 后端命令（`invoke` 列表）

| 命令 | 参数 | 说明 |
|---|---|---|
| `list_ports` | — | 枚举本机串口 `Vec<String>` |
| `connect` | `kind` `target` `baud` | `kind` = `serial` / `tcp` / `file` / `vci`；**可多次连接叠加多台设备**，新连的设为活动设备 |
| `disconnect` | `devId`? | 缺省断当前活动设备；断开后活动设备落到剩下的最后一台 |
| `select_device` | `devId` | 切换活动设备（之后命令发它） |
| `poll` | — | 遍历所有设备读一批字节 → 事件折算成表格行（前端 20ms 一次） |
| `ping` | — | 心跳 |
| `set_can_bitrate` | `bus` `bps` | `bus` 0=CAN1 / 1=CAN2 |
| `set_kline_baud` | `bps` | K 线波特率白名单（4800/9600/10400/38400/57600/115200） |
| `send_kline` | `data` | K 线帧 hex（1–64 字节）；V1.4 U5 DNP，无物理波形 |
| `send_can` | `bus` `id` `ext` `data` | `data` 是十六进制串（可带空格） |
| `claim_address` | `sa` `name` | `name` 是 16 位十六进制**字符串**（u64 超过 JS 安全整数） |
| `uds_request` | `kind` `arg` | `kind`：`session_default` / `session_extended` / `session_programming` / `reset_hard` / `reset_keyoff` / `reset_soft` / `security_seed` / `read_dtc` / `clear_dtc` / `read_did`(`arg`=DID) / `read_vin` / `tester_present`；走 CAN1 `0x7E0` |
| `uds_raw` | `data` | 任意 UDS 报文 hex（≤7 字节单帧；>7 字节自动 ISO-TP 多帧，最大 4095 字节），与 `uds_request` 共用事务 |
| `read_versions` | — | 依次读 9 个标准版本 DID（结果在 `poll.versions`，进度 `poll.verScan`；可重复调用重扫） |
| `io_control` | `did` `option` `data` | 动作测试 `0x2F`：`option` 0 交还 / 1 恢复默认 / 2 冻结 / 3 短期调整（`data` 为目标值 hex，03 时必填） |
| `routine_control` | `sub` `rid` `data` | 特殊功能 `0x31`：`sub` 1 启动 / 2 停止 / 3 查结果；`data` 为例程输入 hex（可空） |
| `j1939_clear` | `sa` `historical` `ownSa`? | J1939 清码：向 SA 发 PGN 59904 请求 DM11（`historical=false`）/ DM3（`true`）；本机源地址缺省 249（0xF9）；`sa=255` 全局请求 |
| `checkup_start` | — | 一键诊断（4 步，结果在 `poll.check`） |
| `periodic_add` | `bus` `id` `ext` `data` `intervalMs` `count` `failContinue`? | 添加定时发送（`count` = -1 一直发；周期 ≥20 ms；`failContinue` 缺省 false = 失败即停用） |
| `periodic_toggle` | `id` `enabled` | 启/停某条 |
| `periodic_remove` / `periodic_clear` | `id` / — | 删除 / 清空 |
| `did_add` | `did` `intervalMs` | 添加 / 更新 DID 监控（周期 ≥20 ms；已存在则更新周期并重新启用） |
| `did_toggle` | `did` `enabled` | 启/停某条 DID 轮询 |
| `did_remove` / `did_clear` | `did` / — | 删除 / 清空 |
| `set_uds_timeout` | `timeoutMs` `pendingMs` | 等待超时（≥10 ms，默认 1000）/ `0x78` 延长（≥50 ms，默认 5000） |
| `set_uds_p2` | `p2Ms` `p2StarMs` | P2 / P2* 时序告警阈值（默认 50 / 5000 ms） |
| `set_keepalive` | `intervalMs` | UDS 保活周期（0 = 关；空闲时按周期发 `3E 00`） |
| `set_isotp_opts` | `extended` `stmin` `fill` | 29 位寻址 / STmin 覆盖（`null` = 跟随 FC）/ 填充字节（0x00 或 0xCC） |
| `faults_clear` | — | 清空 J1939 DM1/DM2 故障汇总 |
| `load_dbc` | `path` | 加载 DBC（返回摘要）；J1939 解析列追加信号值 |
| `unload_dbc` | — | 卸载 DBC |
| `record_start` | `path` | 开始实时保存 CSV（后台线程写盘，带 BOM，同名覆盖）；返回路径 |
| `record_stop` | — | 停止实时保存，返回已写入行数 |
| `raw_start` | `path` | 开始录制原始 SLIP 字节流（串口/TCP→`.bin`，回放本身不录；返回路径） |
| `raw_stop` | — | 停止原始流录制，返回字节数 |
| `reset` | — | 软件复位 |

`poll` 除 `rows` / 计数外还返回：`dash`（仪表快照）、`check`（一键诊断状态）、`dtc` / `dtcAt` / `dtcAvailability`、`udsBusy` / `udsSending` / `udsWaitMs` / `udsTimeoutMs` / `udsPendingMs`、`udsLast`（最近一条 UDS 应答摘要）、`udsP2Ms` / `udsP2StarMs`、`isotpExtended` / `isotpStmin` / `isotpFill`、`periodic`、`dids`、`versions` / `verScan`（版本信息扫描结果与进度）、`faults`（DM1/DM2 汇总）、`devs` / `activeDev`（多设备）、`keepaliveMs`、`dbcInfo`、`nowMs`（本次 poll 时刻）、`recording` / `recLines`（CSV 实时保存）、`rawRecording` / `rawBytes`（原始流录制）。

## 还没做

- K 线 ECU 数据流（KWP2000 / KWP1281）解析（硬件需先焊 U5）
- 串口/TCP 的自动重连
- DBC 的多路复用（`mN`/`M`）与值表（`VAL_`）解码（当前跳过）
- 更多 J1939 仪表量（燃油液位 / PTO 转速 / 档位等，待按标准核对后加）
