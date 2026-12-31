# ZCANPRO 拆解：哪些该抄、哪些别学

对象：`F:\ZCANPRO`（ZLG 的 CAN/CANFD 上位机 **V2.4.1**，2026-10 构建）。
看的是**安装目录本身**（无需反编译主程序）：配置 JSON、脚本 api stub、协议脚本、
语言翻译表、视图插件 DLL、j1939.dbc、快速使用指南 PDF。

安装规模：**199 MB / 3747 个文件**（Qt5 + 内嵌 Python 3.8 + Lua 5.4 + 老 OpenSSL 1.1）。

---

## 1. 它由什么组成（都能从目录里读到）

| 部分 | 文件 | 说明 |
|---|---|---|
| 主程序 | `ZCANPRO.exe`（7 MB）+ `zlgcan.dll` + `kerneldlls\` | 设备驱动层（我们接的是老 VCI 接口驱动库 `ControlCAN.dll`，不引用其 `zlgcan.dll`） |
| 视图插件 | `child_view\*.dll`：`child_view_can`、`j1939_parse_view`、`dbc_analysis_view`、`canopen_parse_view`、`devicenet_parse_view`、`text_parse_view` | 每种解析器是一个独立 DLL 视图 |
| 对话框插件 | `pop_view\lin_view1.dll`、`auto_test_executor1.dll` | LIN 视图、自动化测试执行器 |
| **报文视图配置** | `config\can_view.json` | 列显隐、时间类型、过滤条件、行数上限…全部可持久化 |
| **UDS 服务树** | `config\uds_default.json` | SID → 子功能 → 中文描述，界面按它生成 |
| **OBD 库** | `config\obd_default.json`（158 KB） | 分类 + 每服务 PID 的「中文/英文/模式」对照 |
| **J1939 数据库** | `j1939.dbc`（1.8 MB / 23397 行） | 全量 J1939 报文/信号 + `VAL_TABLE_ FMI 0..31` 名称 |
| 脚本宿主 | `scripts\zcanpro.pyi`、`demo.py`、`python38\`、`lua54.dll` | Python API：`get_buses/receive/transmit/uds_init/uds_request/dev_auto_send_*/write_log` |
| 协议脚本 | `ProtocolScripts\*.proS` | 位级描述语言（CANopen/DeviceNet/J1939），协议本身可配置 |
| E2E | `e2e\CRC8.py`、`demo\e2e_demo.py` | `E2E_Calculate(canID,dataID,counter,rawData)` 约定 |
| 小工具 | `filter.exe`、`CheckCodeTool.exe`、`CharHexTool.exe`、`ZBaudcalTool.exe`、`DeviceUpgradeTool.exe` | 滤波/CRC/进制/波特率计算/固件升级 |
| 其它 | `AutoTest\`、`firmware\`、`net_devices\`、`gps_trajectory\`、`Licenses\` | 自动化测试、固件包、网络设备、GPS 轨迹、加密许可 |

语言包 `language\en_US*.qm` 抽出来的英文文案还暴露了一批界面文案（发送失败模式、
DBC 按信号改值、UDS 刷写执行器、总线负载/速率等）。

---

## 2. 精华（值得吸收）

### 2.1 报文视图「显示设置」是数据驱动的

`can_view.json` 里每个字段就是一项设置：列显隐（`*_visible`）、`data_format`、`time_type`、
`frames_limit`、`filter_id1/2` + 位运算（`filter_id_as/link/op1_value/op2_value`）、
`show_error`、`show_id_all_info`、`sort_view`、`period_visible`……

对应到我们：

- **时间格式 4 种**：系统时间 / 设备时间戳(µs) / **相对视图首帧** / **相对上一帧（增量）**；
- **周期列**：每条报文显示周期（判定总线是否掉帧最直观）；
- **分类显示**：ZCANPRO 是"按帧 ID 归组/排序"，我们现在只是换底色（差距）；
- **列显隐 + 列宽 + 行数上限**：全部能记住。

### 2.2 发送：不只是「发一帧」

- **列表发送**：多条帧组成列表，配「列表发送次数」整体重发；
- **定时发送**：每条帧独立周期，勾选启用，**勾选框逐条启停**；
- **DBC 发送**：选一条报文 → 改信号值 → 自动回填 8 字节；
- **发送失败策略**：`Stop / Continue / Resend`（发送失败时停、跳过、还是重发到成功）；
- **并行 / 顺序发送模式**，每帧可加自定义延迟；
- **发送次数 `-1` 无限**、可选单次/正常/自发自收；
- 导入列表（文件）、发送计数统计。

### 2.3 UDS 配置项非常完整（`zcanpro.pyi` 的 `udsCfg`）

| 字段 | 含义 | 我们现状 |
|---|---|---|
| `response_timeout_ms` | 应答超时（默认 3000） | 固定 1000，**建议可配** |
| `enhanced_timeout_ms` | 收到 `0x78` 后的延长（默认 5000） | 固定 5000 ✓ |
| `fc_timeout_ms` | 发首帧后等流控超时 | — |
| `trans_stmin_valid` / `trans_stmin` | 强制覆盖多帧发送间隔 | — |
| `fill_byte` / `fill_mode` | 不足 8 字节怎么填 | 固定 `0xCC` 填充 |
| `trans_ver` | ISO-TP 2004 / 2016 版式 | 只做了 2004 常规 |
| `frame_type` | 标准帧 / 扩展帧寻址 | 固定 11 位标准 |

服务树 `uds_default.json` 把 **每个 SID 的子功能（含中文描述）全部列出**：
`0x10`(01/02/03/04)、`0x11`(硬/点火/软复位/快速断电)、`0x19`(01..18 全部子功能)、
`0x27`(seed/key 1..6)、`0x28`、`0x2C`、`0x31`(启动/停止/请求结果)、`0x34`、`0x85` 等。
**安全访问 `0x27` 支持挂自定义算法（Python 脚本 / DLL）**——`Security algorithm library`。
还带 `0x34/0x36/0x37` 刷写执行器与「导出加密刷写包」。

### 2.4 扩展性与数据分离

- UDS 服务表、OBD PID 表、J1939 信号全在**数据文件**里而不是硬编码；
- 协议脚本 `.proS` 用位段描述（bit 偏移/长度/取值范围）定义消息结构；
- 脚本 API 把总线枚举、收发、UDS 事务、定时发送都暴露给 Python，用户可写自动化；
- E2E/CRC 是标准接口（函数名 + 数据约定），方便第三方实现。

### 2.5 工程/统计类

- **速率（帧/秒）**、**总线利用率 Bus Ratio**、错误计数（TEC/REC）、"帧计数一次"；
- **实时保存**（持续写文件，开始/停止按钮）与「保存当前视图」分离；
- 快速指南里的「波特率计算器」（采样点 75%~85%、TSEG2 ≥ SJW，自适应波特率工具 ZBaudcalTool）。

---

## 3. 糟粕（别学）

| 问题 | 证据 | 我们的态度 |
|---|---|---|
| **体量巨大** | 199 MB / 3747 文件；Qt5 + Python38 + Lua + OpenSSL1.1 + 多套 DLL | 不内嵌 Python/Lua；Tauri + 标准库 + 少量 crate |
| **脚本宿主依赖外部环境** | en_US.qm 里报错："Please make sure that Python3.8.x(32 bit) has been installed and add its installation path…"（主程序 64 位要 32 位 Python） | 不学；要脚本就用 Rust 内嵌轻量引擎或不用 |
| **功能过载** | CANopen、DeviceNet、LIN、AutoTest、ECU 刷写、ZLG 云（cans.zlgcloud.com）、固件升级、加密许可、GPS 轨迹… | 我们是农机诊断：J1939 + UDS + K 线三条线优先，其余留接口不做 |
| **界面陈旧、占位多** | Qt5 老式标题栏/灰菜单、很多 disabled 占位；一堆独立 exe 小工具（filter/CRC/转换） | 已经做了现代化 MDI；小工具做进主界面（如辅助计算） |
| **配置字典式 JSON 过长** | 158 KB OBD、9 KB UDS JSON 里中英混排 | 学"数据与代码分离"，但表要**小而准**（只收常用，留扩展口） |
| **专有/加密格式** | `.proS` 协议脚本、加密导出刷写包、私有 DLL | 不依赖；导出走 CSV / 公开 DBC |
| **字段 `-1` 等隐含约定** | 发送次数 `-1` = 无限；`fill_mode=2` 标注"不建议" | 学功能但不学隐晦参数，用明确文案（已写「次数 -1 = 一直发」） |

---

## 4. ArcticFarmer 现状对照

| 能力 | ZCANPRO | ArcticFarmer（本轮前） | 本轮处理 |
|---|---|---|---|
| 设备管理 / 多数据源 | 设备类型 + 索引 / 网络设备 | 串口 / TCP / 回放 / **VCI 兼容卡** | — |
| 报文表格 + 过滤 + 分类 | ✅（列显隐/时间 4 种/周期列） | 表格 + 行内过滤 + 分类换底色 | ✅ **第五轮：显示设置**（时间 绝对/相对首帧/增量 + 列显隐 + 周期列，localStorage 持久化） |
| 发送单帧 | ✅ 多种发送模式 | ✅ CAN / K 线 | — |
| **定时发送 / 发送列表** | ✅ 逐条周期、次数、失败策略 | ❌ 只有单发 | ✅ **本轮：定时发送列表**（逐条启停/删除/次数） |
| **UDS 原始请求** | ✅ 服务树构造 | 只有固定按钮 | ✅ **本轮：原始 hex 请求** |
| 速率 / 利用率 | ✅ 速率 + 总线负载 | ❌ | ✅ **本轮：帧/秒**（利用率后补） |
| UDS 事务 | 超时/0x78/FC/STmin/填充可配 | 超时 1s、0x78 5s 硬编码 | ✅ **第三轮：超时 / 0x78 延长可配**（FC/STmin 跟随 ECU，填充仍固定 0xCC） |
| ISO-TP 多帧发送 | ✅ | ❌ 只发单帧 | ✅ **第二轮：FF → 等 FC → CF**（BS / STmin 按 FC 执行） |
| DID 表 / 数据流轮询 | ✅ | 单条 DID 手输 | ✅ **第三轮：数据流监控表**（周期轮询 + 变化高亮 + NRC 显示） |
| 实时保存文件 | ✅ | ❌（按钮占位） | ✅ **第四轮：实时保存 CSV**（流式追加，写盘失败自动停；原始 SLIP 字节流录制未做） |
| J1939 信号库 | j1939.dbc 全量 | 手选 7 个 PGN + 8 个量 | 后补：可选加载 DBC（P2） |
| 曲线 / 仪表 | 曲线分析 | 仪表（HUD 卡片） | 曲线后补（P2） |

## 5. 下一轮改进建议（按优先级）

1. ~~**UDS 发送侧多帧**（`FF`→等 `FC`→`CF`，STmin 可配）~~ ✅ **已完成（第二轮）**：
   `vci_core::isotp::Sender` + `uds::Tester::{on_flow_control, poll_tx}`，
   `Event::IsoTpFlow` 上报 ECU 流控帧；`uds_raw` / `SecurityKey` 等 >7 字节请求自动走多帧；
   剩余：`trans_stmin` 强制覆盖、填充字节可配；
2. ~~**UDS 超时可配 + 常用子功能下拉**~~ ✅ **超时可配已完成（第三轮）**：
   `Tester::{timeout_ms, pending_extend_ms, set_*}` + 设备管理「UDS 事务」；
   剩余：常用子功能下拉（`SID → 子功能` 小表提示）；
3. ~~**DID 监控表**：多个 DID 周期读 → 值 + 变化高亮~~ ✅ **已完成（第三轮）**：
   新增「数据流」视图 + `did_add/toggle/remove/clear` 命令，`poll` 返回 `dids` / `nowMs`；
4. ~~**实时保存**：后台流式写文件（CSV + 原始字节两条），按钮真生效~~ ✅ **CSV 已完成（第四轮）**：
   `record_start` / `record_stop` + `poll` 内逐行追加写；剩余：原始 SLIP 字节流录制（供「文件回放」用）；
5. ~~**CAN 视图显示设置**：时间格式（相对/增量）+ 周期列 + 列显隐（`can_view.json` 思路，前景色我们已有）~~ ✅ **已完成（第五轮）**：
   视图工具条「显示设置」：时间 绝对/相对首帧/增量（ms）、列显隐（含周期列）、`af-view` 持久化；
6. **发送列表多帧 + 发送次数/失败策略**（在已有周期列表上扩展）；
7. **可选加载 DBC**：给 J1939 视图补信号级解析（不内嵌，用户自选文件）。

不做：内嵌脚本宿主、云、固件升级、刷写执行器、CANopen/DeviceNet/LIN 视图、加密导出包。

## 6. 收尾轮（2026-12-31 晚）：对照表剩余项全部落地

- **A1.1 原始 SLIP 字节流录制**：`raw_start` / `raw_stop` + CAN 视图「原始流」按钮（串口/TCP；回放闭环）
- **A1.2 周期失败策略 + UDS 保活**：`periodic_add.failContinue`；`set_keepalive` 自动发 `3E 00`
- **A1.3 常用服务下拉**：UDS 视图工具条「常用服务」（10/11/19/14/27/3E）
- **A1.4 ISO-TP 填充/STmin**：`Tester::set_fill / set_stmin_override`，设备管理「ISO-TP 发送选项」
- **A1.5 29 位 ISO-TP**：`0x18DAxxF1` / `0x18DAF1xx`（扩展帧，自动 FC 交换末两字节）
- **A1.6 过滤持久化 + 窗口尺寸记忆**：`af-prefs`（localStorage）+ `LOCALAPPDATA/ArcticFarmer/window.txt`
- **A1.7 列宽拖拽 + 右键菜单**：表头右缘拖宽（`af-view.widths`）；右键 复制/只看 ID/只看通道/清过滤
- **A1.8 抓包线程**：`Recorder` 后台线程 + mpsc 写 CSV
- **A1.9 故障汇总视图**：DM1/DM2 按 SA+SPN+FMI 去重累计（次数/首次/最近）
- **A1.10 / A2.3 DBC**：轻量 `dbc.rs`（BO_/SG_、Intel/Motorola、有符号/系数/偏移/单位）+ 设备管理加载/卸载；J1939 解析列追加信号值
- **A2.1 P2/P2* 时序告警**：`TimingWarn` + `poll_timing`（只告警不终止）
- **A2.2 多设备**：`Inner.devs: Vec<Device>`（每台独立 Session/链路统计），设备管理「已连接设备」列表
- **A2.4 vci-host**：J1939 DM1/DM2 + 仪表数值 + UDS 正/负响应摘要（CSV 加 note 列）
- **A2.5 打包**：`bundle.active = true`、`targets = ["nsis"]`；见 `docs/PACKAGING.md`