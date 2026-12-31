# Arctic603 — STM32 MCU 固件工程交接文档

> 生成日期：2026-12-30。本文档**自包含**，接手者无需读取前序会话上下文即可继续开发。
> 适用仓库：`F:\farmer`（GitHub: `github.com/arctic603/arctic_farm_mcu`，分支 `main`，当前 HEAD `7e5c5fd`）。
> 硬件版本：**Arctic603 V1.4** 为唯一有效版本；早期 `Arctic603_slim.kicad_pcb` / `V1.0` / `V1.2` / `V1.3` 文档仅供历史参考，不可用于当前对板。

---

## 0. 用户强制红线（最高优先级，务必先读）

| # | 规则 | 说明 |
|---|---|---|
| 1 | **严禁在本机运行 `cargo build` / `cargo check` / `cargo test` / `cargo flash` 等任何 cargo 编译命令** | 用户反馈「每次一编译就死机」。改完 Rust 代码后由**用户自行编译**；助手只做静态审查、语法解析与逻辑核对。可用 `rustfmt --check` 做纯语法解析（不调用 cargo） |
| 2 | **严禁出现同类产品对比类字样及任何同类厂商品牌名** | 代码、注释、commit message、UI 文案、文档一律用「外部诊断设备 / 外部设备 / 设备」替代 |
| 3 | **源码编码与换行** | 工程源码统一 UTF-8；`vci-fw` 现有 `.rs` 文件实测为 **UTF-8 无 BOM + 纯 LF**，改文件时保持原样，禁止 `errors="replace"` 读写存量源码，禁止静默产生 `U+FFFD` 或混用 CRLF/LF |
| 4 | **不要动已提交的生产硬件文件** | PCB/原理图/Gerber/BOM/CPL 已于 `7e5c5fd` 推送并完成嘉立创下单，非用户明确要求不得修改 |
| 5 | 提交信息格式 | `<type>(<scope>): <desc>`，默认中文回复，代码注释用中文 |

---

## 1. 工程定位与分工

工作区根 `F:\farmer\Cargo.toml` 定义了 4 个 crate（注意仓库根同时存放 KiCad 工程，不要移动 `Cargo.toml`）：

| crate | 职责 |
|---|---|
| `vci-core` | 与平台无关的协议核心（`no_std`、零依赖）：SLIP 链路、上行帧、CAN/J1939/K 线解析、ADC 分压换算（**J1708 模块已于 2026-12-30 整个删除**） |
| **`vci-fw`** | **本交接文档主角**：跑在 STM32F105RCT6 上的 Embassy 固件 |
| `vci-host` | PC 侧工具，把 `vci-fw` 的 SLIP 流解码成可读表格 / CSV |
| `vci-bridge` | 上位机会话层：事件流 + 命令构造器（未跟踪的新目录） |

角色分工：ESP32-C3（U9）**不是主 MCU**，只是无线从机；STM32 负责所有总线采集、协议解析与 SLIP 打包，通过 USART2（921600）发给 ESP32 转 WiFi/BLE。改协议不需要重烧无线固件。

### 1.1 `vci-fw` 文件清单

```
vci-fw/
├── Cargo.toml            # 依赖与 feature（含大量踩坑说明注释，改动前先读）
├── build.rs              # 把 memory.x 加入链接器搜索路径
├── memory.x              # STM32F105RCT6 Flash/RAM 布局
├── .cargo/config.toml    # 仅 [build] target = "thumbv7m-none-eabi"
└── src/
    ├── main.rs           # #[embassy_executor::main] 入口、开机跑马灯、7 个任务 spawn、housekeeping_task
    ├── board.rs          # 时钟、SwjCfg、bind_interrupts!、外设句柄 Board、3 路 ADC 引脚切模拟
    ├── adc.rs            # ADC1 直接寄存器驱动（embassy 在 F1 上不绑 ADC 中断）
    ├── bus.rs            # can1_task / can2_task / kline_task / adc_task
    └── uplink.rs         # uplink_task / cmd_task（SLIP 打包与命令解析）
```

### 1.2 依赖版本与关键 feature 约束（见 `vci-fw/Cargo.toml` 注释）

- `embassy-stm32 = "0.6"`：`default-features = false`，features = `rt`, `stm32f105rc`, `time`, `time-driver-tim2`, `unstable-pac`。
  - **绝不能开 `executor-thread` / `low-power`**：F1 是 `rtc_v1`，上游 embassy-stm32 0.6 在 `low-power` 下引用不存在的 `crate::rtc`，编译必失败。
  - **`unstable-pac` 必须开**：`src/adc.rs` 直接 `use embassy_stm32::pac`，不开则 E0603 私有模块。
  - **`time-driver-tim2` 由 feature 内部绑定 TIM2 中断**：`board.rs` 的 `bind_interrupts!` 里**禁止再加 TIM2**，否则链接期 duplicate symbol。
- `embassy-executor = "0.10"`：features = `platform-cortex-m`, `executor-thread`（两者必须同时开）。
- `embassy-time = "0.5"`（`tick-hz-1_000_000`）、`embassy-sync = "0.8"`、`embassy-futures = "0.1"`、`embedded-io-async = "0.7"`、`embedded-can = "0.4"`、`cortex-m = "0.7"`（`critical-section-single-core`）、`cortex-m-rt = "0.7"`、`panic-halt = "1"`。
- `stm32-metapac = 21.0.0`（`Cargo.lock`）。
- 工作区 `[profile.release]`：`opt-level = "s"`, `lto = true`, `codegen-units = 1`, `debug = true`（profile 只能写在根 `Cargo.toml`，成员 crate 里写会被静默忽略）。

### 1.3 Embassy 0.10 关键 API 坑（已验证，勿改回去）

- `#[embassy_executor::main]` 在 cortex-m 上不传参数；老写法 `(executor = ..., entry = ...)` 会失败。
- 每个 `spawner.spawn(task(...).unwrap())` **必须先 `.unwrap()` 拿到 `SpawnToken`再 spawn**（`spawn` 返回 `()`；直接丢弃 `SpawnToken` 会在 Drop 里 panic）。
- `embassy_stm32::usart::Config` 是 `#[non_exhaustive]`，只能用 `Config::default()` 再逐字段赋值，不能用结构体字面量或 `..Default::default()`（E0639）。
- `static mut` 缓冲区取引用用 `&mut *core::ptr::addr_of_mut!(X)`，避免 rustc ≥1.82 的 `static_mut_refs` 警告。
- F105 的 CAN1 向量名是 `CAN1_TX` / `CAN1_RX0`（不是 F103 的 `USB_HP_CAN1_TX` 等）；USB OTG FS 有独立 `OTG_FS` 向量，不冲突。
- CAN1 重映射：`CAN1_REMAP = 2` 对应 PB8/PB9（**不是**老资料里的 01）；CAN2 的 remap 位在 `AFIO_MAPR` bit22（不在 MAPR2），PB12/PB13 是默认值无需重映射。`set_as_af!` 内部调 `afio_remap()` 使用 `SwjCfg::NO_OP`（保持原值），不会冲掉 `board::init()` 设置的 SWJ 配置。

---

## 2. V1.4 硬件事实（以原理图 `Arctic603.kicad_sch` 导出的网表为准）

### 2.1 主控与时钟

- **U1 = STM32F105RCT6**（LQFP-64，Cortex-M3，256 KB Flash，USB OTG FS）。
- **Y1 = 8 MHz** 无源晶振 → HSE × PLL9 = **72 MHz**；APB1 = 36 MHz，APB2 = 72 MHz。
- `board.rs` 有编译期断言 `assert!(HSE_HZ * PLL_MUL == SYSCLK_HZ)`，改晶振/倍频忘同步会编译期报错。
- 8 MHz 晶振满足 ST AN2606 对 F105 USB DFU 的要求（8 / 14.7456 / 25 MHz）。

### 2.2 固件相关引脚 ↔ V1.4 网表核对（**关键**）

| 功能 | MCU 引脚 | V1.4 网表实际连接 | 固件 `board.rs` 现状 | 一致性 |
|---|---|---|---|---|
| CAN1 (J1939) | PB8 / PB9 | `/J1939_RX` / `/J1939_TX` → U2 TJA1051T/3 → J1.6/14 | `Can::new(p.CAN1, p.PB8, p.PB9, Irqs)`，250k | ✅ |
| CAN2 (CANEX) | PB12 / PB13 | `/CANEX_RX` / `/CANEX_TX` → U3 TJA1051T/3 → J1.3/11 | `Can::new(p.CAN2, p.PB12, p.PB13, Irqs)`，250k | ✅ |
| ESP32 UART | PA2 / PA3 | `/ESP_RX` / `/ESP_TX` → U9.11 RXD / U9.12 TXD | `BufferedUart(USART2, PA3, PA2)`，921600 | ✅ |
| ESP_READY | PB14 | `/ESP_READY` → U9.10 (GPIO10) | `Input::new(p.PB14, Pull::Down)` | ✅ |
| LED_PWR | PB4 | `/LED_PWR` → R3 → LED1（低电平点亮） | `Output::new(p.PB4, Level::High)` | ✅ 但需 `SwjCfg::SwdOnly` |
| LED_CAN1 | PB5 | `/LED_CAN1` → R4 → LED2（低电平点亮） | 同 | ✅ |
| LED_CAN2 | PB6 | `/LED_CAN2` → R8 → LED3（低电平点亮） | 同 | ✅ |
| LED_BT | PB7 | `/LED_BT` → R9 → LED4（低电平点亮，实为无线状态） | 同 | ✅ |
| USB D− / D+ | PA11 / PA12 | `/USB_DM_M` / `/USB_DP_M` → U10 ADuM4160 → J4 Type-C | 固件未使用（USB DFU 由 ROM bootloader 处理） | ✅ |
| VBUS 检测 | PA9 | `/USB_VBUS_SENSE`（R39 10k + R40 20k 分压 `/USB_VBUS`） | 固件未使用；AN2606 要求 DFU 前检测 VBUS 高 | ✅ |
| SWDIO / SWCLK | PA13 / PA14 | J5.2 / J5.1 | 由 `SwjCfg::SwdOnly` 保留 | ✅ |
| BOOT0 | pin60 | `/BOOT0`：J7.1、J6.3、R38 10k 下拉 | 固件未使用 | ✅ |
| NRST | pin7 | `/NRST`：R37 10k 上拉、C20 100nF、SW2、J6.2 | 固件未使用 | ✅ |
| ADC_VBAT | PA0 (IN0) | `/ADC_VBAT`：R6 100k + R7 10k（满量程 36.3 V） | `set_analog(p.PA0)` | ✅ |
| PROBE_CH1 | PC0 (IN10) | `/PROBE_CH1`：J1.12 **直通 0~3.3V，无保护** | `set_analog(p.PC0)` | ✅ |
| PROBE_CH2 | PC1 (IN11) | `/PROBE_CH2`：J1.13 **直通 0~3.3V，无保护** | `set_analog(p.PC1)` | ✅ |
| K 线 TX/RX | PC10 / PC11 | `/KLINE_TX` / `/KLINE_RX` → U5 L9637D；J1.7 `/KLINE` | `BufferedUart(UART4, PC11, PC10)`，9600 | ⚠️ U5 是 **DNP**（停售不贴），当前无物理收发器 |
| J1708 | PB10 / PB11 / PC4 | **V1.4 已取消 U4 SN65HVD1782**；J1.1/8 标 NC；PB10/PB11/PC4 全为 `unconnected` | ~~`BufferedUart(USART3, PB11, PB10)` + `j1708_de = PC4`~~ → **已彻底删除**：不初始化 USART3、不占 PC4；`vci-core` 的 `j1708` 模块与 `link` 里的两个命令号也一并删除，见 §3.3 | ✅ 2026-12-30 硬件+固件+协议三处全删 |
| 按键 | PC5 | V1.4 `unconnected`（板上无 SW1 按键） | ~~`key = Input::new(p.PC5, Pull::Up)`~~ → **已删除**，`STATS.paused` 与 `STATUS` 的 `PAUSED` 位随之恒为 0 | ✅ 2026-12-30 裁剪完成 |
| ADC 其余 7 路 | PA4/PA5/PA6/PA7/PB0/PB1/PC2 | V1.4 全部 `unconnected`（无 100k+33k / 100k+10k 分压电阻） | `CHANNELS` 10 路 → **3 路**（PA0 电池 + PC0/PC1 表笔），`set_analog` 只切这 3 个脚 | ✅ 2026-12-30 裁剪完成 |

> **用户已明确（2026-12-30）**：J1708 是主动确认移除的功能，**不要再加回来**（板子上 U4 不贴装、引脚悬空，加了也没有物理通路）。PC5 按键与 7 路总线电压分压同属 V1.4 相对旧版硬件的裁剪项。因此接手者应**按 V1.4 裁剪固件**，而不是改板恢复。**此项已于 2026-12-30 完成**：先裁固件（§3.2），随后把 J1708 在协议层与上位机侧也一并删干净（§3.5）。embassy 编译不会报「引脚没接线」，只会静默上报无效值，所以以后再加功能仍要逐脚核网表。

### 2.3 板级调试/烧录接口（板坐标 mm，X 向右、Y 向下）

| 接口 | 位置 | 引脚定义 |
|---|---|---|
| **J5（SWD pogo）** | (65, 13.8) | 3 个 1.4×1.4 mm SMD 焊盘，间距 2.6 mm：1=`SWCLK`、2=`SWDIO`、3=`GND` |
| **J6（DBG pogo）** | (65, 10.6) | 同规格 3 焊盘：1=`+3V3`、2=`NRST`、3=`BOOT0`（J7 在 B.Cu，J6.3 可在顶层替代） |
| **J7（BOOT0_SEL）** | (52, 8.5) | 短接 1-2 = BOOT0 接 +3V3；`R38` 10k 下拉保证默认 BOOT0=0 |
| **SW2（复位键）** | (54.5, 38.25) | 按下把 `/NRST` 拉低 |
| **J4（Type-C 母座）** | (91.75, 34.0)，rot +90° | 插口朝 +X 板外，16 信号脚朝板内；经 U10 ADuM4160 接 STM32 USB |

### 2.4 供电与烧录前提（已实测核对）

- **电源树**：OBD pin16 `/VBAT_RAW` → F1 1.5A/72V → D1 SMBJ33A → D2 SS36 → `/VBAT_PROT` → U7 TPS54360 → L2 → +5V → U8 AMS1117-3.3 → +3V3；UVLO ≈ 8.25 V，工作输入 ≈ 8.2~36 V。
- **Type-C 不给整板供电**：`/USB_VBUS` 仅接 J4 的 A4/A9/B4/B9、R39.2、U10.1；U10 的 VDD1（pin3）在总线供电模式下输出 3.3 V（C16 滤波、PDEN/SPU 接 `/VDD_ISO` 选择全速 12 Mbps）。**烧录/调试必须同时给 OBD 主电（12/24V）或台架主电源**。
- **STM32 烧录两条路**：
  1. **SWD（推荐首次）**：J5 焊盘接 ST-Link/probe-rs（SWCLK/SWDIO/GND），`cargo flash`；不受 BOOT0/BOOT1/USB 限制，空片一烧一个准。
  2. **USB DFU**：供主电 + Type-C，短接 J7 拉高 BOOT0 → 按 SW2 复位 → 枚举 `STM32 DFU` → STM32CubeProgrammer(USB) 烧 `target\thumbv7m-none-eabi\release\vci-fw`（ELF 无后缀）。**注意 AN2606 要求 BOOT0=1 且 BOOT1(PB2, U1.28)=0，板上 PB2 悬空无下拉**；若未枚举出 DFU，用镊子把 U1.28 碰 GND 保持低再按复位。
- **ESP32 烧录**：不能用 J4 Type-C（J4 连的是 STM32；U9 的 USB IO18/19 悬空，板上无 USB-TTL 芯片）。用 3.3V USB-TTL 接 U9.11 RXD / U9.12 TXD / GND（这两根线与 STM32 PA2/PA3 直连，**烧 ESP 时按住 SW2 让 STM32 保持复位避免串口争抢**）；手动拉低 U9.8 IO9 后重上电或拉低 EN 再松开进下载模式，用 `esptool` 烧录。后续可飞线把 STM32 空闲脚接到 ESP EN/IO9 实现自动下载 + IAP 桥接。

---

## 3. 已完成的工作（截至 2026-12-30）

### 3.1 本会话对固件做的两处修改（**未编译验证，等用户自行编译**）

修改前原文件备份在 `C:\Users\yixuan.sun\WorkBuddy\2026-12-24-15-08-07\_fw_backup_before_marquee\`（`main.rs`、`board.rs`）。用户本地尚有其他未提交改动，**接手者不要整文件覆盖，应基于当前工作区文件继续**。

1. **`board.rs` 第 179 行**：在 `board::init()` 中新增
   ```rust
   config.swj = embassy_stm32::gpio::SwjCfg::SwdOnly;
   ```
   **根因**：PB4 = `LED_PWR`，而 STM32F1 复位后 PB4 默认为 JTAG 的 NJTRST；embassy 默认 `swj = SwdAndJtag`，导致电源灯无法点亮。设为 `SwdOnly` 关 JTAG、释放 PA15/PB3/PB4，保留 SWD（PA13/PA14 供 probe-rs/ST-Link）。CAN 重映射写 `AFIO_MAPR` 用 `SWJ_CFG::NO_OP (0x07)`，不会覆盖此设置。
2. **`main.rs`**：新增 `leds_mask()` 与 `startup_marquee()`，并在 `main()` 的 `board::take(p)` 之后、CAN 滤波器/`enable()`/任务 spawn 之前调用：
   ```rust
   startup_marquee(&mut b.led_pwr, &mut b.led_can1, &mut b.led_can2, &mut b.led_bt).await;
   ```
   - 灯序 `PWR(PB4) → CAN1(PB5) → CAN2(PB6) → BT(PB7)`，低电平点亮，mask bit0~3 对应这 4 颗。
   - 总时长约 **2.76 s**：单向流水 3 圈 × 4 步 × 100 ms（1.2 s）+ 往返追光 `PINGPONG=[2,1,0,1,2,3]` 2 趟 × 6 步 × 80 ms（0.96 s）+ 四灯齐闪 3 次 ×（亮 100 ms + 灭 100 ms）（0.6 s）。
   - 跑完四灯全灭返回，`housekeeping_task` 接管正常灯效（PWR 常亮、CAN1/2 有帧亮 80 ms、BT 在 ESP_READY 时 1 Hz 心跳）。~~PC5 按下暂停上行~~ —— 该功能已随 V1.4 按键取消而删除，见 §3.2。
   - 放在最前面是为了「一上电就跑灯」，即使 CAN 总线未接导致后续初始化等待也不影响。

**静态体检结果**：`rustfmt --check` 解析 `board.rs` 和 `main.rs` 均 0 语法错误（exit=1 是 rustfmt 报告格式差异，`stderr_errors=0`）；编码保持 UTF-8 无 BOM + 纯 LF（`board.rs`: 327 LF / 14066 B；`main.rs`: 328 LF / 12388 B）；无 `U+FFFD`。**按用户红线未执行任何 cargo 命令。**

### 3.2 第一轮：按 V1.4 裁剪固件（2026-12-30，**未编译验证**）

对应 §4 原 P0。这一轮只裁了固件任务层，**J1708 在协议层的残留是第二轮（§3.3）才删的**，读表时注意区分。改动如下（**均未跑 cargo**，按红线只做静态核对）：

| 文件 | 改动 |
|---|---|
| `vci-core/src/adc.rs` | `CHANNEL_COUNT` 10 → **3**；`CHANNELS` 只留 `ADC_VBAT`(PA0/IN0, 110:10)、`PROBE_CH1`(PC0/IN10, 1:1)、`PROBE_CH2`(PC1/IN11, 1:1)；模块头与分压表同步；删掉 `can_high_at_3v3` 测试、重写 `channel_table_matches_hardware`、`probe_is_direct` 改成遍历后两路 |
| `vci-fw/src/board.rs` | 删 `J1708_BAUD`、`USART3_TX/RX` 缓冲区、`Board.j1708`、`Board.j1708_de`、`Board.key`；`bind_interrupts!` 去掉 `USART3`；`take()` 不再初始化 USART3/PC4/PC5，`set_analog` 只切 PA0/PC0/PC1；模块头改为 V1.4 变更说明 |
| `vci-fw/src/bus.rs` | 删 `j1708_task`、`J1708_TX`、`J1708_BUF`、`J1708_ENABLED`、`send_uart`、`emit_j1708`、`DE_TURN_US`、`J1708_IDLE_MS`、`BusEvent::J1708`、`Stats.j1708_rx`、`Stats.paused`、`Stats::is_paused()`；`snapshot()` 里 `j1708_rx` 恒填 0、`flags` 恒填 0（~~协议布局不动~~ **这条已被 §3.3 推翻**，`Status` 已改为 23 字节） |
| `vci-fw/src/main.rs` | 删 `b.j1708.split()` 与 `j1708_task` spawn；`housekeeping_task` 去掉 `key` 参数与按键逻辑；模块头改成 V1.4 拓扑与任务表 |
| `vci-fw/src/uplink.rs` | 删 `J1708_ENABLED`/`J1708_TX` 导入、`SET_J1708_ENABLE` 分支、`TX_J1708` 投递分支、`BusEvent::J1708` 编码分支、`PAYLOAD_MAX >= 2 + j1708::MAX_LEN` 断言；~~**新增** `TX_J1708 => reply(NOT_SUPPORTED)`~~（**这条已被 §3.3 推翻**：命令号本身已删，改由发送段未知命令兜底） |
| `vci-fw/Cargo.toml`、根 `Cargo.toml`、`memory.x` | 版本描述 V1.3 → V1.4；`memory.x` 的 RAM 预算注释去掉 USART3 那 128 B |

设计取舍（**以下为最终状态，已合并 §3.3 的第二轮结论**）：

1. **J1708 全链路删除，不是「保留协议层」**。第一版方案曾想「只裁固件、协议层留着让上位机编译得过」，用户明确要求「J1708 协议相关的都删了吧」，最终 `vci_core::j1708` 模块整个文件删除、`link::msg::J1708_FRAME` / `link::cmd::SET_J1708_ENABLE` / `link::cmd::TX_J1708` 命令号删除、`link::Status.j1708_rx` 字段删除。**已删除的命令号不再分配**，不要复用给别的总线。
2. **删命令号必须给老上位机留后路**。`TX_J1708(0x12)` 删掉后，老版 APP 若还按旧号发，会永远等不到 ACK 而挂起。因此 `uplink.rs` 增加了**发送段未知命令兜底**：`0x11..0x20` 范围内任何未识别命令一律回 `ack::NOT_SUPPORTED (0x03)`，让老上位机当场知道这条路没了。配置段（`0x01..0x10`）协议本来就没定义应答，静默忽略。
3. **`Stats::bump` 不再保留 `2 => {}` 空分支**。J1708 编号已彻底作废，`2` 现在落入 `_ => kline_rx` 的兜底（K 线任务传 3）。留着空分支反而会让人误以为 2 还有含义。
4. **`vci-bridge` / `vci-host` 同步跟着删**，不是「一行未改」。`Event::J1708`、`Command::SendJ1708`、`BridgeError::J1708TooLong`、`describe_j1708()`、`Totals.j1708` 全部删除；`Event::Adc([u16; CHANNEL_COUNT])` 与 `describe_adc()` 仍按 `CHANNEL_COUNT` 走，通道数 10→3 自动跟随。

**静态体检**：`rustfmt --edition 2021 --check` 解析 `adc.rs` / `board.rs` / `bus.rs` / `main.rs` / `uplink.rs` 全部 **0 语法错误**（exit=1 只表示与 rustfmt 默认风格有差异，存量代码本来就不完全 rustfmt-clean）；五个 `.rs` 均为 UTF-8 无 BOM + 纯 LF、无 `U+FFFD`。**未执行任何 cargo 命令。**

### 3.3 第二轮：J1708 全链路删除（2026-12-30，**未编译验证**）

用户原话：「**J1708 协议相关的都删了吧，这个我已经从硬件板子上移除了，优先确保 UDS CAN/J1939 能正常使用**」。这一轮把 J1708 从「固件任务层裁剪」升级为「硬件/固件/协议/上位机四处全删」，同时**保证 CAN 通路一行不动**。

#### 3.3.1 改动清单

| 位置 | 改动 |
|---|---|
| `vci-core/src/j1708.rs` | **整个文件删除**（含 `Assembler`、`MAX_LEN = 21`、全部单元测试） |
| `vci-core/src/lib.rs` | 删 `pub mod j1708;`；模块头改 V1.4；数据流图删 J1708 行；`BOARD_NAME` → `"Arctic603-V1.4"`；`Status` 描述改「23 字节」 |
| `vci-core/src/link.rs` | `msg` 删 `J1708_FRAME(0x02)`；`cmd` 删 `SET_J1708_ENABLE(0x05)`、`TX_J1708(0x12)`；`Status` 删 `j1708_rx`，`LEN` 27→**23**，`encode`/`decode` 偏移重排；`status_flags` 删 `KEY_PRESSED(0x01)`/`PAUSED(0x02)`，只留 `CAN1_BUS_OFF(0x04)`/`CAN2_BUS_OFF(0x08)`（**位号不重排**）；测试同步 + **新增 `status_layout_is_stable` 逐字节锁死布局** |
| `vci-core/src/kline.rs` | 删掉指向 `crate::j1708::Assembler` 的失效 intra-doc 链接 |
| `vci-core/src/adc.rs`、`Cargo.toml` | 模块头与 `description` 去掉 J1708 字样 |
| `vci-fw/src/uplink.rs` | 删 `SET_J1708_ENABLE` / `TX_J1708` 两个分支；**新增发送段未知命令兜底**（`0x11..0x20` → `NOT_SUPPORTED`），见 §3.2 取舍 2 |
| `vci-fw/src/bus.rs` | `Stats` 文档改「只剩 CAN1/CAN2/K 线三个计数，与 23 字节 `Status` 一一对应」；`bump()` 删 `2 => {}` 空分支；`snapshot()` 删 `j1708_rx: 0`，`flags` 注释改「V1.4 没有按键，恒为 0，只有 bus-off 会置位」 |
| `vci-bridge/src/{command,event,session,lib}.rs` | 删 `J1708_MAX`、`Command::SendJ1708`、`BridgeError::J1708TooLong`、`Event::J1708`、`session.rs` 的 `J1708_FRAME` 分支 |
| `vci-host/src/main.rs` | 删 `describe_j1708()`、`Totals.j1708`、`J1708_FRAME` 分支、STATUS 输出里的 `j1708={}` |
| 文档 | `docs/PROTOCOLS.md` 整篇重写为 V1.4；`HOST_PROTOCOL.md`（含 §3.6 破坏性变更警告与按 `payload_len` 判版本）、`J1939_PROTOCOL.md`、`APP_ARCHITECTURE.md`、`README.md`、`BOM.md`、`ADAPTER_HARNESS.md`、`docs/harness/Arctic603_转接线整备图.html`、`docs/V1.1_SELECTION.md` 全部按 V1.4 改完 |

#### 3.3.2 `link::Status` 新布局（23 字节，破坏性变更）

```
偏移  长度  字段
0     4     uptime_s
4     4     can1_rx
8     4     can2_rx
12    4     kline_rx      ← 原 j1708_rx 位置，现归 K 线
16    1     flags
17    2     slip_errors
19    2     tx_drop
21    2     保留（恒 0）
```

上位机迁移：**按 `payload_len` 判版本**——`23` = V1.4，`27` = 旧布局。若拿 27 字节的解析器读 V1.4 的帧，`flags` 会读到 `kline_rx` 的高字节，全部错位。`vci-bridge` / `vci-host` 都用同一个 `link::Status::decode`，天然同步。

#### 3.3.3 UDS / J1939 通路保护（本轮的核心约束）

固件对 UDS 与 J1939 **只做裸 CAN 帧转发**，ISO-TP 多帧重组与 J1939 TP 重组都在上位机（`vci-bridge`）做。删 J1708 时**逐处避开**了以下代码，一行未改：

- `vci-core/src/can.rs`：`CanFrame::encode/decode`、ID 范围校验、RTR 处理
- `vci-core/src/j1939.rs`：`build_ext_id`、`PGN_ADDRESS_CLAIMED`、地址声明
- `vci-fw/src/bus.rs`：`can1_task` / `can2_task` 的 `select3` 三路复用、`emit_can` 批量读 FIFO、`send_can`、`CAN_BITRATES` 白名单、`modify_config().set_bitrate`
- `vci-fw/src/main.rs`：CAN1/CAN2 滤波器与 `enable()`
- `vci-fw/src/uplink.rs`：`TX_CAN_FRAME` 与 `J1939_CLAIM_ADDRESS` 分支

**UDS 怎么走**：物理寻址发 `0x7DF`、功能寻址发 `0x7E0`，走 CAN1（J1939 口），应答从 `0x7E8` 起回。上位机发 `TX_CAN_FRAME`，固件原样投递、不解析。两点注意：

- **波特率要跟上位机对齐**。CAN1 默认 250k，若 ECU 是 500k，先发 `SET_CAN1_BITRATE(500000)` 再发请求。白名单见 `bus.rs` 的 `CAN_BITRATES`（9 档）。
- **滤波器是全收**。`main.rs` 里 CAN1/CAN2 都用 `Mask32::accept_all()`，`0x7DF/0x7E0/0x7E8` 都能进 FIFO，不需要额外配滤波器。

#### 3.3.4 残留的 J1708 字样（有意保留）

全仓 `*.rs` 里还剩 7 处，全部是「已删除」的**历史说明注释**，不是可用代码：`uplink.rs`×3、`main.rs`×1、`bus.rs`×1、`board.rs`×2。`vci-fw/memory.x` 第 51 行「(V1.4 删掉 J1708 事件后每帧更小)」同属说明性注释。**不要把它们当成还没删干净而再去改代码。**

**静态体检（2026-12-30 实测）**：`rustfmt --edition 2021 --check` 逐个解析 **16 个改动文件**，`error` 行数**全部为 0**：`vci-core/{lib,link,kline,adc,can,j1939}.rs`、`vci-fw/{uplink,bus,board,main,adc}.rs`、`vci-bridge/{lib,command,event,session}.rs`、`vci-host/main.rs`（exit=1 只表示与默认风格有差异，存量代码本来就不完全 rustfmt-clean）。改动文件均 UTF-8 无 BOM + 纯 LF、无 `U+FFFD`。**未执行任何 cargo 命令。**

### 3.4 仓库状态（`git status` 中的未提交改动）

以下为工作区已有的未提交修改，接手者需先 `git diff` 审阅，**不要假设它们已入库或已编译通过**：

```
 M Cargo.toml
 M README.md
 M BOM.md
 M vci-core/src/adc.rs
 M vci-core/src/j1939.rs
 M vci-core/src/kline.rs
 M vci-core/src/lib.rs
 M vci-core/src/link.rs
 M vci-core/Cargo.toml
 M vci-fw/Cargo.toml
 M vci-fw/src/adc.rs
 M vci-fw/src/board.rs
 M vci-fw/src/bus.rs
 M vci-fw/src/main.rs
 M vci-fw/src/uplink.rs
 M vci-host/src/main.rs
 D vci-core/src/j1708.rs          ← 整文件删除
 M vci-bridge/src/command.rs
 M vci-bridge/src/event.rs
 M vci-bridge/src/session.rs
 M vci-bridge/src/lib.rs
?? docs/APP_ARCHITECTURE.md
?? docs/HOST_PROTOCOL.md
?? docs/J1939_PROTOCOL.md
?? docs/PROTOCOLS.md
?? docs/ADAPTER_HARNESS.md
?? docs/V1.1_SELECTION.md
?? docs/harness/
?? vci-bridge/
```

（上表按语义归类，实际以 `git status` 输出为准。`docs/` 下几个文件可能是未跟踪状态，具体看仓库。）

历史提交 `026df32 wip(fw): V1.2 → V1.3 固件改造（进行中，尚未通过编译）` 明确标注**固件尚未通过编译**。本会话未做任何编译验证。

### 3.5 工作区命令与工具环境（本机实测）

- `python` 命令指向 WindowsApps 空壳（退出码 1、无输出）；需使用 `F:\Kicad\bin\python.exe` 执行 `.py` 脚本文件，PowerShell 会吞 `python -c` 内的双引号，脚本一律落盘再跑。
- Git 不在系统 PATH，本机路径：`C:\Users\yixuan.sun\.workbuddy\binaries\PortableGit\versions\1.3.0\cmd\git.exe`。
- GitHub SSH 推送需带 `-o StrictHostKeyChecking=accept-new`（通过 `GIT_SSH_COMMAND` 设置）。

---

## 4. 待办清单与风险（按优先级）

| 优先级 | 事项 | 详情 |
|---|---|---|
| ~~**P0**~~ | ~~**按 V1.4 裁剪固件 + 删净 J1708 + 编译验证**~~ ✅ **代码已完成，待用户编译** | 见 §3.2 与 §3.3。代码侧已按 V1.4 裁剪（3 路 ADC / 删按键），J1708 已在硬件/固件/协议/上位机四处删净，`Status` 改为 23 字节。**剩下的是用户自行执行 `cargo fw` 验证编译**。若报未使用导入之类的 warning，按报错行删掉即可，不影响功能 |
| **P1** | **UDS / J1939 实机验证（最高优先级功能项）** | 编译通过后**先验这两条**：① UDS —— 上位机发 `TX_CAN_FRAME` 到 `0x7DF`（物理）/ `0x7E0`（功能），看 CAN1 上是否出现请求帧、ECU 是否从 `0x7E8` 回应；② J1939 —— 发 `J1939_CLAIM_ADDRESS` 做地址声明，抓包确认 250k 下能收到 ECU 报文。两条都走 `can1_task` 的裸帧转发，代码本轮未改，若不通先查终端电阻与波特率（V1.4 已删 120Ω 终端电阻，见提交 `96aeb40`） |
| **P1** | **跑马灯实机验证** | 要求：上电约 2.76 s 内 4 灯按序流水+往返+齐闪，之后 PWR 常亮、其他灯恢复业务灯效。若 PWR 不亮，先查 `config.swj` 是否生效 |
| **P1** | **PA9 VBUS 检测未用** | 当前固件未读 `/USB_VBUS_SENSE`；若后续要做「插 USB 才开 USB CDC」或供电状态上报，PA9 分压比 10k/(10k+20k)=1/3，5V→3.33V |
| **P1** | **老上位机兼容确认** | `Status` 27→23 字节是破坏性变更。若现场还有旧版 APP，它会按 27 字节解析导致 `flags` 读到 `kline_rx` 高字节。需确认现场 APP 已更新，或在 APP 里按 `payload_len` 判版本（`23`=V1.4、`27`=旧） |
| **P1** | **固件补 USB CDC（Type-C 直连）** | 硬件通路已通：Type-C → U10 ADuM4160 → PA11/PA12。但 `vci-fw` **没有 USB 设备栈**，PA11/PA12 只给 ROM DFU 用。所以 PC 现在只能走 ESP32 的 TCP 或 USB-TTL 飞线接 USART2。要补：开 `embassy-stm32` 的 `usb` feature + `embassy-usb` / `embassy-usb-serial`（CDC ACM），加一个 USB 任务收发同一套 SLIP 字节流。**注意 USART2（921600）是 STM32↔ESP32 内部口，不是 PC 口** |
| **P2** | **ESP32 自动烧录/IAP** | 当前 U9 的 EN 与 IO9 不受 STM32 控制；若要做 Type-C 一键升级 ESP，需飞线或改板 |
| **P2** | **硬件安全提示** | `PROBE_CH1/CH2`(PC0/PC1) 直通 ADC 无任何限流/钳位，误碰 12/24V 会打穿 MCU；R1/R2=120Ω 默认贴装上车前需确认是否移除（当前 V1.4 已删 120Ω 终端电阻，见提交 `96aeb40`） |

---

## 5. 接手操作建议

1. **先审 diff**：在 `F:\farmer` 下用 PortableGit `git diff` 查看上述全部未提交改动（约 20 个文件 + 1 个删除文件），确认与用户意图一致。重点看 `vci-core/src/link.rs` 的 `Status` 布局与 `vci-fw/src/uplink.rs` 的未知命令兜底。
2. **不要自己跑 cargo**：改完代码后告知用户执行 `cargo fw`（仓库根，编译 release ELF）或 `cargo flash`（probe-rs 经 SWD 烧录）。
   - `cargo fw` = `build --release -p vci-fw --target thumbv7m-none-eabi`
   - `cargo flash` = `run --release -p vci-fw --target thumbv7m-none-eabi`，runner = `probe-rs run --chip STM32F105RCT6`
   - `cargo coretest` = `test -p vci-core`（宿主机跑，同样由用户执行）
3. **静态检查替代方案**：`rustfmt --edition 2021 --check <file.rs>`（纯语法解析，不调用 cargo，不会触发死机）。
4. **遇到编译错误**：优先查 `vci-fw/Cargo.toml` 与 `board.rs`/`main.rs` 顶部的大段注释，里面已记录 embassy 0.6/0.10 在 F1 上的绝大多数坑与修复依据。
5. **不需要再回查本会话历史**：本文件涵盖了 MCU 固件侧的全部已确认事实；硬件/下单侧的事实见 `F:\farmer\hardware\pcb\_下单唯一清单.md` 与 `F:\farmer\hardware\pcb\投板_V1.4\README_投板说明.txt`。
