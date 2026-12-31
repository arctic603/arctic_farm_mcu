# 安卓 APP —— ArcticFarmer 用户端（Kotlin + Jetpack Compose）

> 位置：`android/`（独立 Gradle 工程，不属于 Cargo workspace）
> 定位：**给机手/车主用的用户端** —— 只看仪表和"人话"故障；
> **不显示** CAN / J1939 原始报文，也不显示 SPN/FMI 故障码编号（维修工要看这些用 PC 端 ArcticFarmer）。
> 创建：2026-12-31

---

## 1. 第一版做了什么

| 页签 | 内容 |
|---|---|
| **仪表** | **农机 HUD 风格（参考 FS25 座舱仪表）**：顶栏状态 + 电瓶电压；DM1 四灯（发动机故障 / 停机警告 / 一般警告 / 保护指示）；一个圆角面板里：**36 格分段弧形转速表**（Canvas 自绘，0–6000 r/min，亮蓝点亮，外圈细环跟进）+ 中心大车速 `KM/H` + 细分隔线 + 工时（沙漏）；右侧 **水温（蓝）/ 油压（橙）两根竖柱**（水温 >105 °C 黄、>110 °C 红；油压 <100 kPa 红）；底部两条**横向进度线**：油耗（0–30 L/h）、油温（40–140 °C）。电瓶电压来自 V1.4 ADC VBAT 毫伏 ÷1000 |
| **故障** | 当前故障（DM1）：中文部件名 + 故障现象 + 出现次数；全部正常显示绿色「未发现当前故障」；还没收到 DM1 显示「等待车辆故障信息」；历史故障（DM2）单独一段 |
| **连接** | 三步操作提示、设备地址输入（默认 `192.168.4.1:9000`）、连接/断开、演示模式开关、从 `.bin` 录像回放（开发调试） |

- **数据源**：WiFi TCP 直连 ESP32 透传（与 PC 端 `connect(kind="tcp")` 同一个口、同一套 SLIP + link 协议）；断线每 2 s 自动重连；3.5 s 收不到 `STATUS` 判掉线、连上 4 s 没 `STATUS` 判无响应。
- **演示模式**：不接硬件，本地构造 J1939 帧喂**同一个协议栈**（含 2 条 DTC 的 DM1 走 TP BAM 多帧），演示 / 验收界面用。
- **没做**：原始报文表格、DBC、UDS 主动诊断、清码、发帧、K 线、多设备 —— 用户端不需要，留给 PC 端。

## 2. 协议实现（Kotlin 子集，1:1 对齐 Rust）

| Kotlin（`app/src/main/java/com/arctic/farmer/protocol/`） | Rust 对应（`vci-core` / `vci-bridge`） | 说明 |
|---|---|---|
| `Slip.kt` | `vci-core/src/slip.rs` | SLIP 编解码；坏转义保留、溢出丢帧到下一个 END |
| `Link.kt` | `vci-core/src/link.rs` | link 帧、CRC-16/CCITT-FALSE、STATUS（23 字节）、ACK |
| `CanFrame.kt` | `vci-core/src/can.rs` | CAN 帧 payload 编解码 |
| `J1939.kt` | `vci-core/src/j1939.rs` | 29 位 ID 解析、PGN、TP（BAM/RTS）接收重组 |
| `Dm.kt` | `vci-core/src/dm.rs` | DM1/DM2 灯 + DTC、SPN 中文名、FMI 中文描述 |
| `Signals.kt` | `vci-bridge/src/signals.rs` | 转速 / 水温 / 油温 / 车速 / 油耗 / 油压 / 小时换算 |
| `Session.kt` | `vci-bridge/src/session.rs` 子集 | 字节流 → link → CAN_FRAME → J1939（无 ISO-TP / UDS / 自动流控） |

- **37 个 JVM 单测**（`app/src/test/java/com/arctic/farmer/protocol/`）用的是 Rust 测试的同一批字节向量：
  CRC `0x29B1`、STATUS 23 字节布局字节序、EEC1 = 605.5 r/min、ET1 40 / 39.5 °C、CCVS1 18.203125 km/h、
  DM1 单帧 / TP 两包两 DTC、任意 7 字节切片喂 SLIP、PING 命令的线上字节。
  改协议时**先改 Rust 的测试与实现，再把同一组向量抄到 Kotlin 测试**。

## 3. 架构决策：链路/传输层要不要用 Rust（UniFFI）共享？

**结论：用户端这一版不引 Rust FFI（保持纯 Kotlin，零 NDK）；但「发命令 / 诊断事务层」不再往 Kotlin 里长 ——
等 Android 需要 UDS 主动诊断时，用 UniFFI 把 `vci-bridge` 编成 `.so` 给 Kotlin 用，与 PC 端同一份 Rust。**

理由：

1. **用户端只需要"听"**：STATUS + DM1/DM2 + 6 个 J1939 信号 + VBAT，发送侧只有一条 `PING`。协议面固定且很小（协议包 7 个文件、约 700 行，37 测），重复实现的风险可控。
2. **诊断是另一端的复杂度**：UDS 会话/安全访问、ISO-TP 多帧（含 29 位寻址）、STmin/P2 时序、DTC/DID 解析都在 `vci-bridge`（77 测），PC 端已在用。Android 要这些能力时，正确做法是复用 `vci-bridge` 而不是在 Kotlin 里再写一遍。
3. **成本**：UniFFI 需要 Rust 交叉编译（`aarch64-linux-android` 等 target + `cargo-ndk` + `uniffi-bindgen` + Gradle 任务），引入 NDK / ABI / 打包复杂度；在只读用户端阶段不划算。

什么时候切 Rust（触发条件，**2026-12-31 已触发**）：Android 要发诊断命令（`0x19` 读码、`0x14` 清码、`0x10/0x22/0x27` 会话与 DID、`0x2F` 动作测试、`0x31` 例程）→
新建 `vci-uniffi` crate（cdylib）导出 `Session::feed → Vec<Event>` / `build_command`；Kotlin 只保留字节搬运与 UI，**删除或冻结 Kotlin 的对应协议代码**。
规划与拆分见 `docs/TODO.md` 的 **D 节**（诊断页签：读版本信息 / 读故障码 / 清故障码 / 读数据流 / 动作测试 / 特殊功能）。

防漂移约束（现在就要遵守）：

- Kotlin 协议包只允许保持「读」子集；**任何新 PGN 换算 / 新解析先加在 Rust（`vci-core`/`vci-bridge`）并补 Rust 测试**，再同步 Kotlin 并用同一组向量做 JUnit 对拍。
- 改动 `slip` / `link` / `STATUS` / `DM` 字节布局时，两边的测试必须同时更新（Rust 的 `status_layout_is_stable`、`dm.rs` 测试、`signals.rs` 测试就是向量源）。

## 4. 连接方式与固件前提

- **现在**：WiFi TCP（ESP32 透传）。前提是 `docs/TODO.md` **B3（ESP32-C3 固件）**，目前还没做 → 板子到货前先「演示模式 / 回放」。
- **BLE**：ESP32-C3 有 BLE 5，但 GATT 服务/特征 UUID、MTU、配对方式尚未定义（B3 一起定）。定了之后 APP 加一个 BLE 数据源：notify 收到的字节喂同一个 `Session`，下行写特征即可 —— **协议层一行不改**。第一版不做。
- 手机连板子热点：手动在系统 WLAN 里连（APP 不自动切网，避免 Android 的 WIFI 权限与定位权限）。

## 5. 构建（Windows）

环境（本机）：**JDK 23**（`C:\Program Files\Java\jdk-23`，高版本优先）+ Android SDK
（`C:\Users\yixuan.sun\AppData\Local\Android\Sdk`，已有 platform `android-36.1` 与 build-tools）。
Gradle wrapper 8.14.2 / AGP 8.11.1 / Kotlin 2.2.0 / Compose BOM 2025.06.01（首次构建联网下载依赖）。

```powershell
cd F:\farmer\android
$env:JAVA_HOME = 'C:\Program Files\Java\jdk-23'
$env:ANDROID_HOME = 'C:\Users\yixuan.sun\AppData\Local\Android\Sdk'
.\gradlew.bat testDebugUnitTest     # 37 个协议单测
.\gradlew.bat assembleDebug         # 产物：app\build\outputs\apk\debug\app-debug.apk
```

- `compileSdk = 36` 若本机 SDK 缺 `platforms;android-36`，Gradle 会自动下载，或先 `sdkmanager "platforms;android-36"`。
- 用 Android Studio 打开 `android/` 目录即可自动生成 `local.properties`（不入库）。
- 安装：`adb install -r app\build\outputs\apk\debug\app-debug.apk`，或把 APK 拷到手机点安装。

## 6. 已知限制 / 未做

- 没有 BLE（等 B3 的 GATT 契约）。
- 没有 UDS / 清码 / 发送帧 / 多设备（用户端不做；将来走 Rust UniFFI）。
- 只有 debug 构建能装；发布版需自建 keystore 签名。
- 图标为矢量自适应图标（无多分辨率 PNG）。
- 演示数据固定（正常范围波形 + 2 条示例故障）；回放文件目前只支持 SLIP 原始字节流（PC 端「原始流」录制的 `.bin`）。
