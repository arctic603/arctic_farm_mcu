# 两个模拟平台工程对比评审

> 评审对象：`E:\workSpace\svn\HD_Diag\ZF\trunk\NewEcuSimulator` 与 `E:\workSpace\svn\HD_Diag\ZF\trunk\新模拟平台`
> 目的：为 Arctic 农机诊断工程（`F:\farmer`）的持续演进提供参考——取精华、去糟粕。
> 日期：2026-12-31

---

## 0. 一句话定位

| 工程 | 是什么 | 技术栈 | 规模 |
|---|---|---|---|
| **新模拟平台** | **MonitorECU 2.8.8** —— 规则驱动的 ECU 应答模拟器（TXT/INI/TOOL 描述「请求 → 应答」） | C++17 + Qt5 Widgets + CMake/ctest | `src` 47 文件 / **8,769 行**；`tests` 15 文件 / **3,573 行**；15 个测试目标 / **3,000+ 项断言** |
| **NewEcuSimulator** | **AFCarSim** —— 执行真实 Android SO 的 ECU 模拟器 + 诊断仪屏幕镜像（Diagnosis） | Qt5 前端 + 内嵌 Python 3.15 后端 + Unicorn | `app` 19 文件 / **2,482 行**；`AFCarSim` 300 文件；`cardb` **104 个 SO**；发布包 28.8 MB |

两者是**互补**关系，不是新旧替代：

- 新模拟平台里的 `MonitorECU.exe` 版本号 **2.8.8**，与 NewEcuSimulator 根目录那份 `MonitorECU.exe`（同样是 2.8.8）**是同一个程序**——NewEcuSimulator 把它当「离线协议回放引擎」复用（`AFCarSim/app/replay.py` 第一行：`Protocol regression adapter to the native MonitorECU engine`）。
- 所以：**新模拟平台 = 规则引擎（C++）**；**NewEcuSimulator = 执行型模拟器（Unicorn）+ 诊断仪屏幕自动化**。

---

## 1. 对比矩阵

| 维度 | 新模拟平台 | NewEcuSimulator |
|---|---|---|
| 模拟方式 | 规则文件（请求→应答），状态机驱动 | Unicorn 模拟 ARM CPU 跑真实 `.so` |
| 协议覆盖 | CAN / CAN FD / J1708-J1587 / K 线 / J1850 / **DoIP** | 同左（经 MonitorECU 引擎）+ 屏幕级交互 |
| 分层 | `simcore`（纯逻辑）→ `diagkit` → `studio_ui` → exe | Qt 外壳 → JSON 行 IPC → Python 后端 → ctypes → `PassThru464.dll` |
| 测试 | **15 个 ctest 目标、3,000+ 断言、mock DLL 故障注入、多设备 mock** | `verify.py` / `audit.py` / `bench_test.py` / `flow_test.py` 等，偏脚本化 |
| 多设备 | `DriverMode::PerDeviceProcess`（每设备独立进程） | 双设备台架（模拟端 `…10008` / 诊断端 `…1000X`） |
| 配置 | `QSettings` | `AFCarSim.ini` + `studio.ini` |
| 文档 | `validation/Studio_x.y.z/验证结果.md`（每版一份） | `使用说明.md` / `验证报告.md` / `构建自检.txt` |
| 可维护性 | 高（分层、测试全） | 中（Python 可读，但 Qt+Python 跨进程调试难） |

---

## 2. 新模拟平台：优势 / 不足 / 可复用价值

### 优势

1. **分层干净，依赖单向**
   ```
   simcore   (static lib)  ← 纯协议/状态机，不依赖 Qt Widgets
   diagkit   (static lib)  ← 设备管理（ADB / WiFi / 截屏 / 翻译 / 数据记录）
   studio_ui (static lib)  ← 界面
   MonitorECU (exe)        ← 只做 main + 装配
   ```
   每个测试目标单独成 exe（`ECUCheck`、`ECUCheck --test`、`TimingTest`、`J1708Test`…），`ctest` 注册。**纯逻辑库能被单测直接 link**，这是能写出 3,000+ 断言的前提。

2. **Mock 驱动带故障注入**（`tests/mock.cpp`）
   ```cpp
   enum class Fault { None, Timeout, Fatal, ReplyTimeout, Persistent, Full, NoClear, ClearOffline };
   ```
   可以精确模拟：写超时、驱动返回 0x11 缓冲区满、`CLEAR_TX_BUFFER` 不支持、设备中途断开……**异常路径是主动测的，不是等现场报障**。
   这一点比我们现在的 `vci-core` 测试（只覆盖正常路径）强一个数量级。

3. **协议状态机完整**（`engine.h` 的 `Session`）
   - 每条规则有 `Kind { Normal, Next, Once, Start, Stop, Copy }`，带 `Block` / `NEXT` 游标
   - ISO-TP 应答按 **(通道, 请求 ID)** 隔离游标（`QHash<Bytes, FileTransfer>`），多 ECU 插帧不会串
   - `j1587::Progress` 单独跟踪 J1708 长报文会话
   - `AutoResponder` 无规则匹配时也能按通道配置自动应答（Fixed / Increment / Random）

4. **时序模型**（`timing.h` 的 `ChannelTiming`）
   - `P3Limits { minimum, maximum }` 上下限 + `P2` 响应延迟
   - **单调时钟（qint64 微秒）**，不受系统时间跳变影响
   - `nextCheckMs()` 算出「最早可能超时」的时刻——UI 用定时器精确提醒，不用轮询
   - `TimingOverride` 允许用户覆盖文件里的时序，取消后恢复原值

5. **多设备：每设备一个驱动进程**（`passthru.h` 的 `DriverMode { Local, PerDeviceProcess }`）
   - 原因写在 `验证结果.md` 2.7.2 里：J2534 驱动在**同进程**加载同一 DLL 时仍共用驱动状态，第二台会返回 `ERR_DEVICE_IN_USE (0x0E)`
   - 解决：多 VCI 时按 SN 启动独立驱动进程，进程间只传「通道参数 + 帧」
   - **这是硬经验，不是设计偏好**——我们未来做 J2534 兼容层一定会撞到

6. **抓包独立线程**（`capture.h` 的 `CaptureJob : QThread`）
   - 写盘在 reader 线程，UI 慢或过滤不影响录制
   - `CapturePort` 描述多协议端口（CAN / CAN FD / J1708 / K 线 / J1850 / DoIP）
   - `CaptureBatch` 统计 `total / rejected / skipped`

7. **过滤器语义明确**（`traffic.h` 的 `CommandFilter`）
   - 注释写着：`Only the view uses these patterns. Match bytes, never display strings or timestamps.`
   - **匹配字节，不匹配显示文本**——这个坑我们以后做 UI 过滤时也要避开

8. **验证文化**
   ```
   validation/Studio_2.7.2/{before, last, staged}/验证结果.md
   ```
   - 每版一份「实测 / 未实测」分开写的表格，带证据文件（日志、截图、CSV）
   - 实测项写明「日期 + 平台 + 驱动版本 + 设备 SN」
   - 失败也如实记录（例：2.7.7 实机广播失败，连续写超时 105 次后缓冲区满）

### 不足

1. **上帝类**：`window.cpp` 38.8 KB、`window.h` 6.6 KB 有 **150+ 个成员**，`MultiVci *multi` / `Session` / `Bench` / 各种 timer 全塞在一个 `Window` 里。
2. **`friend class` 给测试**：`friend class MultiVciTest; friend class LiveTest; …` 一口气 8 个——测试直接摸私有成员，耦合到实现细节，重构成本高。
3. **仓库膨胀**：`validation/` 下 **20+ 个版本**的 `before/last/staged` 全量备份 + `build/` 目录入库（`.dir` / `.obj`）。这些应该交给版本控制（git tag / CI artifact），不该在源码树里。
4. **编码混用**：源码大量 GBK 中文注释，编译加 `/utf-8`（MSVC），读文件时 PowerShell 按 GBK 解码才不乱——同一仓库里编码不统一。
5. **配置放 `QSettings`**：换机 / 换用户就丢，不好随工程走。

### 可复用价值（对我们）

| 东西 | 怎么用 |
|---|---|
| `tests/mock.cpp` 的故障注入模型 | 直接照抄 `Fault` 枚举，给 `vci-bridge` 写异常路径测试 |
| `engine.h` 的 `Session` 状态机 | ISO-TP 设计参考（按通道+ID 隔离游标、超时清理） |
| `timing.h` 的 `ChannelTiming` | 时序校验（P2/P3）设计参考 |
| `DriverMode::PerDeviceProcess` | J2534 多设备的硬约束，提前知道 |
| `CaptureJob` 线程模型 | 抓包线程设计 |
| `CommandFilter` 的语义 | 过滤只匹配字节 |
| `验证结果.md` 的格式 | 我们写 `docs/` 验证记录可以照这个结构 |

---

## 3. NewEcuSimulator：优势 / 不足 / 可复用价值

### 优势

1. **能跑真实 ECU 程序**（`runtime.py` / `guest.py`）
   - 用 Unicorn 模拟 ARMv7/ARM64/x86，把 Android 诊断程序的 `.so` 当 guest 执行
   - **不需要手写规则文件**——这是和规则引擎最本质的差别
   - `guest.py` 注释：`Only bridge declared framework imports. Never load a guest as a host DLL.`（安全边界清楚）

2. **屏幕级自动化验证**（`verify.py`）
   - `Offline traversal. Each click is resolved on the current ARM-created screen.`
   - 每次点击都要在当前 ARM 创建的屏幕上解析出目标——不是靠固定坐标，是「看屏幕」
   - 这对「诊断仪软件回归」很有价值

3. **复用 MonitorECU 做协议回归**（`replay.py`）
   - 不重复造轮子：SO 执行层的总线调用直接转给原生引擎

4. **设备侧能力**（`Diagnosis`）
   - ADB + scrcpy 读 Android 设备屏幕、远程控制
   - `cardb` 收集了 38 个版本目录 / 104 个 SO

### 不足

1. **包体大**：28.8 MB 发布包，内嵌 CPython 3.15 + Unicorn + lxml + pyelftools。分发和升级都重。
2. **跨语言调试难**：Qt 外壳 ↔ JSON 行 IPC ↔ Python 后端 ↔ ctypes DLL，四层，出问题要跨四个进程边界看。
3. **编码混乱**：`app/*.py` 大量 GBK 中文串，PowerShell 默认解码会乱；`link.py` 读出来是 `缂哄皯 DLL/PassThru464.dll` 这种。
4. **依赖从设备复制的 `.so`**：版权与合规风险，只能内部研究用，不能随产品分发。
5. **测试偏脚本**：`bench_test.py` / `flow_test.py` 是脚本跑，不是 ctest 目标；没有统一的断言计数。
6. **`link.py` 把安全策略硬编码在传输层**：`ReadOnlyBlocked` 是「CAN 只读」策略，却长在 `Link.check_request` 里——策略与传输耦合。

### 可复用价值（对我们）

| 东西 | 怎么用 |
|---|---|
| `session.py` 的 `_can_flow` / `_send_flow` | **ISO-TP 流控参考实现**（识别 `0x30`、按 BS/STmin 生成 FC、显式 CTS 模板优先） |
| `link.py` 的 J2534 调用方式 | 15 个函数的 ctypes 用法、错误码（9=超时、16=空、17=满） |
| `verify.py` 的「看屏幕」思路 | 以后做 APP 自动化回归可以参考 |
| 双设备台架（10008 / 1000X） | 拿它当我们的对端做端到端回归 |

---

## 4. 需要规避的问题（共性 + 个别）

| # | 问题 | 出处 | 我们的做法 |
|---|---|---|---|
| 1 | **上帝类**（`Window` 150+ 成员） | 新模拟平台 | `arctic-farmer` 后端拆成 `main.rs`（命令 + 事件折算）/ `transport.rs`，前端按视图分 `web/`；保持每文件 < 700 行 |
| 2 | **测试用 `friend` 摸私有成员** | 新模拟平台 | 测试只测公开 API；需要内部状态就加 `#[cfg(test)]` 的访问器 |
| 3 | **`validation/` 全量备份 + `build/` 入库** | 新模拟平台 | 验证记录进 `docs/`，备份交给 git tag |
| 4 | **GBK/UTF-8 混用** | 两个都有 | 我们全仓 UTF-8 无 BOM + LF（已有检查脚本） |
| 5 | **内嵌 Python/Unicorn 的包体** | NewEcuSimulator | 我们用 Rust 单二进制 |
| 6 | **从设备复制的第三方 `.so`** | NewEcuSimulator | 不碰，合规红线 |
| 7 | **安全策略写进传输层** | NewEcuSimulator `link.py` | 策略放 `vci-bridge` 会话层，传输层只搬字节 |
| 8 | **`QSettings` 存配置** | 新模拟平台 | 配置随工程文件走（`.ini` / `.toml`），不依赖注册表 |

---

## 5. 对 Arctic 的改进建议（按优先级）

### P0 —— 本周（直接影响 UDS 能不能用）

1. **`vci-bridge` 补 ISO-TP** ✅ **已完成（2026-12-31）**
   - 新增 `vci-core/src/isotp.rs`：SF/FF/CF/FC 编解码 + `Reassembler` 重组器 + 14 个单测
   - `vci-bridge`：`Session` 接入（CAN1 + 11 位标准帧 + `0x7E0..0x7EF`/`0x7DF`），新事件 `Event::IsoTp` / `Event::IsoTpProgress`
   - 收到首帧自动回 FC（CTS, BS=0, STmin=0），`Session::take_auto_tx()` 取走；`arctic-farmer` 在 feed 后自动发出
   - **未做**：29 位 ISO-TP、发送侧多帧（FF/CF）、N_Cr 超时清理

2. **给 `vci-bridge` 加 mock Transport + 故障注入测试** ✅ **已完成（2026-12-31）**
   - `vci-bridge/src/session.rs` 新增 6 个异常路径测试：半帧、截断帧、STATUS 载荷不足、CAN 载荷越界、SLIP 溢出（含恢复）、坏帧后恢复
   - `arctic-farmer/src/transport.rs` 新增 3 个单测：文件读到 EOF、回放拒绝写、replay 标志
   - **未做**：`Transport` trait 化（目前是 enum，mock 用内存 `File` 变体代替）；「设备断开」由 `poll` 里读错误置 `None` 覆盖，没单独测

### P1 —— 2~4 周

3. **时序校验**（P2 / P3）
   - 参考 `timing.h` 的 `ChannelTiming`：单调时钟、上下限、`nextCheckMs` 提前预警
   - 放进 `vci-bridge` 的 `Event` 流（`Event::TimingWarning`）

4. **`arctic-farmer` 加抓包线程 + 过滤器** —— 过滤器 ✅ **已完成（2026-12-31）**，抓包线程未做
   - 过滤：`Filter { keyword, hide_heartbeat, dir }`，日志按 `LogKind` 分类（Rx/Tx/Info/Heartbeat/Ack/Err）；显示上限 500 行
   - 抓包：`CaptureJob` 的思路——独立线程写盘，不阻塞 UI（**待做**）

5. **多设备支持**
   - `Transport` 支持多实例（每设备一个）
   - 提前记住 `DriverMode::PerDeviceProcess` 这条硬经验：J2534 同进程只能开一台

6. **`arctic-farmer` 补串口** ✅ **已完成（2026-12-31）**
   - `Transport::Serial`（`serialport` 4.x，921600 8N1，读超时 5 ms）
   - UI：串口下拉 + 刷新按钮；`list_ports()` 枚举 COM 口
   - 用途：USB-TTL 飞线接 USART2（抓包/注入），或以后的 USB CDC 虚拟串口

### P2 —— 以后

7. **J2534 兼容层**（`PassThru*.dll`，15 个函数）
   - 参考 `link.py` 的调用约定与错误码
   - 固件只需补 SN（`PassThruOpen` / `PassThruGetDevice`）

8. **拿 AFCarSim / MonitorECU 做台架对端**
   - 双设备台架（模拟端 `…10008` / 诊断端 `…1000X`）是现成的回归环境
   - 但只做「对端」，不复制它的代码与数据

9. **DoIP / CAN FD**
   - 新模拟平台已支持；农机场景暂时用不上，留作扩展点

---

## 6. 一句话结论

**新模拟平台是「工程纪律」的范本**（分层、测试、故障注入、验证记录），值得照抄；
**NewEcuSimulator 是「执行能力」的范本**（Unicorn 跑真实 SO、屏幕级自动化），值得借鉴思路；
两者共有的**上帝类、编码混用、备份入库、第三方 SO 合规**四类问题，要明确避开。

我们当前最缺的不是功能，是 **ISO-TP（P0）** 和 **异常路径测试（P0）**——这两件事做完，`vci-bridge` 才配叫「会话层」。
