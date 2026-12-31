# Arctic603 配套 APP 架构设计

> 状态：**部分被取代**（2026-12-31）
> UI 技术栈已拍板为 **Kotlin + Jetpack Compose 用户端**，实际落地见 [`ANDROID_APP.md`](ANDROID_APP.md)
> （`android/`，用户端不显示报文）。本文档中关于 Flutter 的选型作废；
> §1 数据流与 §2 `vci-bridge` 的 API 设计仍然有效（PC 端 ArcticFarmer 已按其实现，
> 安卓诊断若上 Rust UniFFI 也复用同一个 `vci-bridge`）。
>
> 定稿日期：2026-12-29（原稿） / 2026-12-31（注记）
> 关联文档：`HOST_PROTOCOL.md`（通信协议）、`J1939_PROTOCOL.md`（协议本体）、`README.md`

---

## 0. 选型结论（已确认）

| 层 | 技术 | 理由 |
|---|---|---|
| 协议核心 | **Rust，复用 `vci-core`** | 57 个测试已覆盖，BLE/WiFi/桌面三端一份代码 |
| 胶水层 | **Rust，新 crate `vci-bridge`** | SLIP 字节流状态机 + 事件分发 + 命令/ACK 配对 |
| UI 壳 | **Flutter + flutter_rust_bridge** | 颜值上限最高，BLE 插件最成熟，一套代码出 Windows/Android |
| 连接层 | **Dart 侧 flutter_blue_plus**（Android）/ **文件回放**（桌面开发期） | Dart 只搬运字节，不碰协议 |

**明确不做**：C++ 方案（放弃 vci-core 复用，双语言双份协议栈漂移风险）、纯 Rust UI（btleplug Android 不稳）。

---

## 1. 总体数据流

```text
                        【数据面】
ESP32-C3 ──BLE GATT──► flutter_blue_plus ──bytes──► vci-bridge (Rust .so)
 (透传)                  (Dart, 只管连接)              │
                                                        ├─ SLIP 解码（字节流状态机）
                                                        ├─ link 帧 CRC 校验
                                                        ├─ msg_type 分发
                                                        ├─ J1939 PGN 解析 / TP 重组
                                                        ▼
                                              Event Stream ──► Flutter UI
                                                        ▲
                        【控制面】                    │
UI 动作 ──► Command Builder（Rust）──slip::encode──► Dart 写 BLE write 特征
                                                        │
                                          ACK 配对（Rust，cmd→result）
```

**三条铁律**（全部来自 `HOST_PROTOCOL.md` 的坑清单）：

1. **BLE 通知 ≠ 一帧**。Dart 收到多少字节就喂多少，帧边界只由 Rust 侧 SLIP 状态机决定。
2. **BUSY 重试、BAD_ARG 不重试**。ACK 结果码在 bridge 层分类，UI 拿到的已经是“可重试/程序 bug”的语义。
3. **J1939 地址声明走 `J1939_CLAIM_ADDRESS` 命令**，ID 由固件拼。UI 层永远不会手拼 29 位 ID。

---

## 2. 新 crate：`vci-bridge`

### 2.1 定位

```
vci-core   ←— 协议常量与帧编解码（不动，一行不改）
vci-bridge ←— 【新增】有状态会话层：喂字节 → 出事件；收命令 → 出字节
vci-fw     ←— 固件（不动）
vci-host   ←— CLI 工具（不动，但 bridge 做好后它可以直接复用）
app/       ←— 【新增】Flutter 工程（不是 cargo workspace 成员，独立目录）
```

workspace `members` 加 `vci-bridge`。Flutter 工程放 `app/`，通过 `flutter_rust_bridge` 引 `vci-bridge`（FRB 的构建脚本会自己编 `.so`/`.dll`）。

### 2.2 对外 API（初稿，编码时细化）

```rust
/// 会话：一个连接（BLE / 串口 / 回放文件）对应一个。
pub struct Session { /* slip::Decoder + 队列 + 统计 + TpReceiver */ }

impl Session {
    /// 数据面入口：Dart/回放 喂任意长度的字节块。
    /// 返回本次新产生的事件（0..n 条）。
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event>;

    /// 控制面：构造一条下行命令的**线上字节**（含 SLIP 编码）。
    /// UI 拿到后原样写给 BLE。BAD_ARG 在这一层就拦下（白名单校验）。
    pub fn build_command(&mut self, cmd: Command) -> Result<Vec<u8>, BridgeError>;
}

/// 上行事件（FRB 会把它翻译成 Dart 类）。
#[derive(Debug, Clone)]
pub enum Event {
    /// link 帧级：帧计数、丢帧估算
    Link(LinkStats),
    /// STATUS 心跳
    Status(link::Status),
    /// 原始 CAN 帧（未解析 J1939）
    CanFrame { bus: u8, frame: can::CanFrame },
    /// J1939 已解析（单帧或 TP 重组完成）
    J1939 { id: j1939::IdInfo, data: Vec<u8> },
    /// K 线
    Kline { flags: u8, bytes: Vec<u8> },
    /// ADC 快照（已换算毫伏）
    Adc([u16; adc::N_CHANNELS]),
    /// 命令回执（BUSY/BAD_ARG 已分类）
    Ack { cmd: u8, outcome: AckOutcome, detail: u16 },
    /// 链路异常（CRC 失败、失步恢复）
    DecodeErr(DecodeDiag),
}

/// ACK 的语义化结果 —— 把 §3.7 的表翻译成类型。
pub enum AckOutcome {
    Ok,
    Busy { retry_after_ms: u16 },   // UI 据此自动退避重发
    BadArg,                          // UI bug，弹错误不重试
    NotSupported,                    // 禁用入口 + 提示升级固件
    BusOff,                          // 提示检查接线
}

/// 下行命令的类型安全构造器。
pub enum Command {
    Ping,
    SetCan1Bitrate(Bps),            // Bps 是枚举：只有白名单 9 个值
    SetCan2Bitrate(Bps),
    ClaimAddress { sa: u8, name: u64 },  // sa > 253 在类型层就构造不出来
    SendCan { bus: Bus, frame: can::CanFrame },
    SendKline { bytes: Vec<u8> },       // >64 字节构造时拒绝
    Reset,
}
```

**设计要点**：

- `feed()` 是**同步纯函数式推进**——Rust 侧不建线程、不碰 IO。谁调用谁驱动（Dart 的 BLE 回调、桌面的文件读循环）。这样单测可以拿录制的字节流逐块回放，不需要 mock 任何东西。
- **错误在桥上分流**：白名单波特率、`sa>253`、K 线长度这些 `BAD_ARG` 条件，全部在 `build_command` 就用类型/校验拦住，**永远不让非法命令上线**。固件的 `BAD_ARG` 只剩“固件与 APP 版本不一致”一种可能，看到它 = 提示升级。
- `Event::Link` 携带 `seq` 差值统计，UI 的状态栏显示“丢帧率”。

### 2.3 测试策略

`vci-core` 的测试已覆盖帧编解码；bridge 层补三类：

| 类别 | 做法 |
|---|---|
| 字节流回放 | 构造 STATUS/CAN/ACK 序列 → `slip::encode` → 故意**按 7 字节一块乱切**喂 `feed`，验证事件序列与整块喂一致（防“通知≠一帧”假设复活） |
| ACK 配对 | BUSY → 验证返回 `Busy`；BAD_ARG → 验证不重试路径 |
| 非法命令 | `Bps::from_raw(33333)` 为 `None`；`sa=254` 构造被拒 |

---

## 3. Flutter 侧（`app/`）

### 3.1 工程结构

```
app/
  lib/
    bridge/          ← FRB 生成代码（不手改）
    connection/      ← 数据源抽象：BleSource / ReplaySource / (未来)WifiSource
    pages/
      dashboard/     ← 仪表盘：电压/总线活动/链路健康
      messages/      ← 报文流：虚拟滚动列表 + PGN 过滤
      dtcs/          ← 故障码：读码/清码
      settings/      ← 波特率/通道开关
    theme/           ← 深色 Material 3 主题
```

### 3.2 状态管理

用 **Riverpod**（Flutter 生态事实标准，编译期安全）：
- `sessionProvider`：持有 Rust `Session`（通过 FRB 句柄）
- `feedProvider`：BLE 收到字节 → `session.feed()` → 事件扇出
- 每页只订阅自己关心的事件类型（报文页不因 ADC 刷新而重建）

### 3.3 页面与功能对照（里程碑）

| 里程碑 | 内容 | 验证方式 |
|---|---|---|
| **M1 桌面壳** | Windows 桌面版 + `ReplaySource`（读 `capture.bin`） | 板子没焊好就能开发全部 UI |
| **M2 协议接通** | M1 + bridge 全事件类型显示 | STATUS `uptime` 在涨 |
| **M3 报文流** | 报文页：滚动/暂停/按 PGN+SA 过滤/导出 CSV | 回放真实数据（可拿 `vci-host` 录制） |
| **M4 J1939 展示** | PGN 名字表 + TP 长报文重组进度条 | `J1939_PROTOCOL.md` §8 的用例 |
| **M5 读码清码** | DM1 解析 + 请求/清码命令 + ACK 退避 | 真车（板到货后） |
| **M6 Android** | 加 BLE 源，打 APK | 真机连 ESP32 |

M1–M4 全部**不依赖硬件**，是板子生产/焊接期间的并行工作线。

### 3.4 PGN 名字表

`vci-bridge` 里加 `pgn_db.rs`：常用 PGN（61444 转速、65265 车速、65262 水温、DM1、地址声明等）的 `u32 -> &'static str` 查表。**不做全量 PGN 库**——厂商私有 PGN 硬编码进来只会变成维护负担（与 `j1939.rs` 的立场一致）。未知 PGN 显示十六进制。

---

## 4. 待你确认的 4 个决定

| # | 问题 | 我的建议 | 备选 |
|---|---|---|---|
| 1 | J1939 数据**值**的解码（转速换算成 rpm 等）放哪层？ | **M4 再说**：先显示原始字节 + PGN 名；数值换算表等真车数据确认缩放系数后加进 `pgn_db` | 一开始就做 |
| 2 | 桌面版要不要打进正式发布？ | **要**：Windows 版 = 现场调试利器 + 回放分析工具，几乎零成本 | 仅 Android |
| 3 | DTC（故障码）存历史吗？ | **M5 先内存态**（当次会话），SQLite 持久化放下一个版本 | 直接上 SQLite |
| 4 | Flutter 工程放 `F:\farmer\app\`（与 Rust workspace 同仓）还是独立仓库？ | **同仓**：协议改动一次提交同步两供建议 | 独立仓 |

---

## 5. 风险清单（提前摊开）

| 风险 | 影响 | 对策 |
|---|---|---|
| ESP32 固件还没写 | M6 之前无法真机联调 | M1–M5 全用回放数据；ESP32 侧透传固件很薄，等板到货后写 |
| BLE MTU 协商失败导致大帧截断 | J1939 长报文收不全 | `feed` 字节流设计天然免疫；UI 显示链路 MTU 提示 |
| FRB 版本升级破坏生成代码 | 构建失败 | 锁定 FRB 版本，生成代码提交进仓库（不每次重建） |
| u16 计数器回绕误报 | 丢帧率突然负数 | `Event::Link` 发增量，UI 只做加法 |
| 真车 CAN 流量 > UI 刷新率 | 掉帧/卡顿 | 报文页虚拟列表 + 节流（UI 30Hz 合并刷新，数据不丢只合并显示） |

---

## 6. 编码顺序（确认后执行）

1. `vci-bridge`：`Session::feed` + `Event` + 测试（纯 Rust，可独立验证）
2. `Command` 构造器 + `AckOutcome` 分类 + 测试
3. Flutter 工程 + FRB 接线 + ReplaySource
4. M1 桌面壳（连接页 + 报文页骨架）
5. M2–M4 按里程碑推进

每步完成我会做静态审查 + 测试用例，**编译由你执行**（遵守不跑 cargo build 的约定）。
