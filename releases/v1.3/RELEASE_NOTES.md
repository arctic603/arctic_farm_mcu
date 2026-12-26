# Arctic603 V1.3 — 发布说明

- **发布日期**：2026-12-25
- **Git tag**：`v1.3`
- **板卡**：105.1 × 45.1 mm，2 层，双面 GND 铺铜
- **主控**：STM32F105RC（LQFP-64）+ ESP32-C3-WROOM-02U（WiFi 4 + BLE 5）
- **制板**：嘉立创，1.6mm FR-4，建议有铅喷锡

## 本版要点

V1.3 只解决一件事：**让板子能脱离 ST-Link 自己烧程序**。V1.2 的 Type-C 只能供电，
BOOT0 硬接 GND、NRST 无复位电路，ROM DFU 进不去。

1. **BOOT0 可切换**：`U1.60` 从硬接 GND 改为 10k 下拉 `R38` + 2 焊盘跳线 `J7`（B 面）
   + `J6.3` 调试焊盘。短接 J7（或拉低 J6.3）即进 ROM DFU。
2. **NRST 复位电路**：`U1.7` 新增 10k 上拉 `R37` + 100nF 滤波 `C20` + 复位按键 `SW2`（F 面）
   + `J6.2` 调试焊盘。24V 农机 EMC 环境下不再只靠内部弱上拉。
3. **PA9 USB_VBUS 检测**：`R39` 10k + `R40` 20k 分压接 `U1.42`（PA9）。
   AN2606 要求 F105 的 DFU 必须检测到 VBUS 高电平，否则不枚举。
4. **J6 三针调试口**：+3V3 / NRST / BOOT0，与 J5（SWD pogo）配合，ST-Link 可"复位下连接"。
5. **F1 保险丝改型**：0805 自恢复（耐压仅 6V）→ **1.5A / 72V 1206 一次性**（C2924986）。
   24V 系统下原型号会失效。
6. **C6 改型**：22µF/63V → **2.2µF/100V** 1210 X7R（C338133）。原规格无 1210 现货，
   且 63V 在 24V 抛负载下余量偏紧。
7. **C19 改型**：跨隔离栅 Y 电容 50V → **1nF / 250V AEC-Q200**（C726579）。
8. **BOM 料号全面复核**：修正 6 处料号错配（详见下），50 行全部填嘉立创编号。

## 料号修正（重要）

| 位号 | 器件 | 错误料号（V1.2） | 正确料号（V1.3） | 错配原因 |
|---|---|---|---|---|
| U10 | ADuM4160BRWZ | C7519 | **C579406** | C7519 是 USBLC6-2SC6 ESD 管 |
| U2, U3 | TJA1051T/3 | C5329491 | **C38695** | C5329491 是 TE 53423-1 端子 |
| U4 | SN65HVD1782 | C25273 | **C183092** | C25273 是厚声 4.99R 电阻 |
| U5 | E-L9637D013TR | C109528 | **C153038** | C109528 是 SRD 100nF 插件电容（停产）；C52219 又缺货 |
| SW1 | 1TS002C-2400-4300-CT | C221928 | **C319341** | 原 C&K 件 ¥10，换 HYP 国产 ¥0.22 |
| SW2 | HX-B3U-1000P-1.6N | C231330 | **C49234121** | 原 OMRON 件 ¥10.81，换寒夏国产 ¥0.47 |

> 错配集中在 IC 类，阻容/电感/开关类料号经逐项核验均正确。

## 质量状态

| 检查 | 结果 |
|---|---|
| DRC | **0 violation / 0 unconnected / 0 footprint error** |
| ERC | **55 warning / 0 error**（42 endpoint_off_grid + 5 isolated_pin_label + 3 same_local_global_label + 3 lib_symbol_issues + 2 lib_symbol_mismatch） |
| 原理图一致性 | 0 问题 |
| BOM ↔ CPL 器件数 | 80 = 80 ✅ |
| 嘉立创料号 | 50/50 行全部已填 ✅ |

## 交付物

| 文件 | 说明 |
|---|---|
| `Arctic603_V1.3_fab.zip` | 制板包：Gerber（11 层）+ 钻孔 + Pos + BOM + 预览图 + DRC/ERC 报告 |
| `Arctic603_V1.3_gerber_only.zip` | 精简包：仅 Gerber + 钻孔（只打 PCB 时上传这个） |
| `Arctic603_V1.3_jlcpcb_smt.zip` | 嘉立创 SMT 上传包（Gerber + 钻孔 + BOM + CPL + 下单说明） |
| `jlc/Arctic603_BOM_V1.3.csv` | 嘉立创 BOM（50 行，全部含料号） |
| `jlc/Arctic603_CPL_V1.3.csv` | 贴片坐标（80 个：Top 71 / Bottom 9） |
| `source/Arctic603_V1.3_source.zip` | 源码归档（与 tag `v1.3` 一致） |

校验：见同目录 `SHA256SUMS.txt`。

## 投板前必查

- [ ] **J1 必须买 Type B（24V 版）**：SAE J1962 Type A 是 12V 车，Type B 是 24V 车，
      防呆键位不同，Type A 公头插不进 Type B 母座。
- [ ] **U10 = ADuM4160BRWZ**（不是 BRIZ，封装尺寸不同焊盘不匹配）
- [ ] **F1 = 1.5A/72V 1206 一次性保险丝**（C2924986），不要用 6V 自恢复
- [ ] **C6 = 2.2µF/100V 1210**（C338133）
- [ ] **C19 = 1nF/250V**（C726579，跨隔离栅）
- [ ] **R1/R2 = 120Ω 上车前改 0Ω 或不贴**（车总线已有 2×120Ω）
- [ ] 所有 1% 电阻（R24/R25/R26/R27/R28）确认精度
- [ ] **U7 PowerPAD**：底部散热焊盘建议交 SMT 或热风/加热台焊接
- [ ] **Y2（32.768kHz）DNP 不贴**：两脚悬空，RTC 不可用
- [ ] **U9 天线**：WROOM-02U 是 U.FL 外置天线版本，需另配 2.4GHz 天线 + 同轴线

## 已知问题（不阻断投板）

| 编号 | 问题 | 影响 | 建议 |
|---|---|---|---|
| 1 | **Type-C 不能单独给板子供电** | `/USB_VBUS` 只给 U10 隔离侧（约 7mA），+5V/+3V3 全来自 OBD 12V | 烧写时必须同时给 OBD 16 脚上 12V |
| 2 | **LIN 的 L 线未实现** | J1.15 悬空，U5.2(LO)/U5.8(LI) 未接 | 当前只支持 K 线，LIN 需改版 |
| 3 | `U5`（E-L9637D013TR）pin2 `LO` / pin8 `LI` 悬空 | 单线 K 线不用这两个脚，属正常用法 | 无需处理 |
| 4 | USB 无 ESD 保护器件 | 现场插拔有风险 | REV2 加 USBLC6-2SC6 一类 TVS |
| 5 | `PROBE_CH1/CH2` 直通 ADC 无保护 | 表笔误碰 24V 会打穿 MCU | 仅限 0~3.3V 测量 |
| 6 | CANEX 波特率未定 | 需实车或平台抓样例 | 待确认 |
| 7 | ESP32 `GPIO2` 悬空 | 乐鑫建议上拉 10k，但文档明确 GPIO2 不控制启动模式 | 不处理；REV2 可补 |
| 8 | `USB_VBUS` 缺 100nF 本地去耦 | 7mA 平稳负载，实际影响很小 | 不处理；REV2 可补（U10.1 ↔ R31.2，间距 1.85mm） |

## 固件状态

本版本**只包含硬件**。`vci-core` / `vci-fw` / `vci-host`（Rust + embassy-stm32）
已随本次提交入库。

### 上游阻塞与规避

`embassy-stm32 0.6.0` 对 STM32F1（`rtc_v1`）开启 `low-power` 时引用了被 gate 掉的
`crate::rtc` 模块（`src/lib.rs:135` 把 `pub mod rtc` 限制在 `not(rtc_v1)`，
而 `src/time_driver/mod.rs:32`、`src/time_driver/gp16.rs:20` 只 gate 在
`low-power` 上）。而 `embassy-stm32` 的 `_executor` feature 强制依赖 `low-power`
（`_executor = ["dep:embassy-executor", "low-power"]`），
所以 **F1 系列无法使用 embassy-stm32 自带的 executor**。

规避方案（已落地）：embassy-stm32 **不启用** `executor-thread`，
执行器平台改由 `embassy-executor` 提供，同时打开
`platform-cortex-m` + `executor-thread` 两个 feature。

### 本轮已改（尚未编译验证）

| 文件 | 改动 |
|---|---|
| `vci-fw/Cargo.toml` | 去掉 embassy-stm32 的 `executor-thread`；embassy-executor 加 `platform-cortex-m` + `executor-thread`；删掉被 workspace 忽略的 `[profile.*]` |
| `Cargo.toml`（根） | 新增 `[profile.release]`（`opt-level="s"` + LTO + `codegen-units=1` + `debug=true`）与 `[profile.dev]`（`opt-level=1`）；首行 `V1.2` → `V1.3` |
| `vci-fw/src/board.rs` | `USB_HP_CAN1_TX`/`USB_LP_CAN1_RX0` → **`CAN1_TX`/`CAN1_RX0`**（F105 上无前者）；补 10 路 ADC 引脚的 `Flex::set_as_analog()`；**`UsartConfig` 三处字面量改逐字段赋值**（见下） |
| `vci-fw/src/adc.rs` | `Adc1::new` 收 `Peri<'static, ADC1>`（原来错写成 `pac::ADC1`） |
| `vci-fw/src/bus.rs` | `j1708_task`/`kline_task` 的 `rx` 补 `mut`；CAN 波特率加**标准值白名单**（`set_bitrate` 内部是 `calc_can_timings().unwrap()`，非标准值会 panic） |
| `vci-fw/src/main.rs` | `#[embassy_executor::main]` 去掉过时的 `executor =`/`entry =` 参数 |
| `vci-fw/src/uplink.rs` | 删掉未使用的 `Sender` import |
| `vci-fw/memory.x` | 删掉 `_heap_len` / `_stack_size`（cortex-m-rt 0.7.7 已不使用这两个符号） |
| `.cargo/config.toml`（根，新增） | target/runner/rustflags/alias 归位；`vci-fw/.cargo/config.toml` 只留 `[build] target` |
| `vci-core/src/lib.rs` | `BOARD_NAME` → `Arctic603-V1.3`；修正"写进 STATUS 帧"的错误描述 |

### 本轮静态核对新发现的问题

**① `usart::Config` 是 `#[non_exhaustive]`（`src/usart/mod.rs:196`）**

`#[non_exhaustive]` 的 struct 在**外部 crate** 里不能用任何结构体字面量构造，
包括 `Config { baudrate: x, ..Default::default() }` 这种 functional-update 写法
（E0639: cannot create non-exhaustive struct using struct expression）。

→ 三处（USART2 / USART3 / UART4）全部改成：

```rust
let mut cfg = UsartConfig::default();
cfg.baudrate = ESP_BAUD;
cfg.eager_reads = Some(1);
```

> 注：`embassy_stm32::Config`（`src/lib.rs:272`）和 `rcc::Config`（`src/rcc/f013.rs:88`）
> 同样是 `#[non_exhaustive]`，但我们在 `init()` 里用的是 `Config::default()` + 逐字段赋值，
> 本来就没踩这个坑。`Hse` / `Pll` 不是 `#[non_exhaustive]`，字面量构造合法。

**② `bind_interrupts!` 一个向量挂多个 handler —— 合法，已核实**

宏定义（`src/lib.rs:220-223`）是 `$irq:ident => $( $handler:ty ),*;`，
逗号分隔多个 handler，展开成同一个 `unsafe extern "C" fn $irq()` 里依次调
`Handler::on_interrupt()`。

TIM2 在 `metadata_0119.rs` 里 `UP` / `CC` / `TRG` / `COM` / `BRK` 五个 signal
**全部映射到同一个 interrupt `TIM2`（number 28）**，所以：

```rust
TIM2 => UpdateInterruptHandler<TIM2>, CaptureCompareInterruptHandler<TIM2>;
```

两个 handler 都实现 `Handler<typelevel::TIM2>`，能挂在同一个向量上。
`CaptureCompareInterruptHandler<T: GeneralInstance1Channel>` 的约束也满足：
`TIM2` 的 block 是 `TIM_GP16`，走 `impl_general_1ch!` → `impl_general_2ch!` →
`GeneralInstance4Channel`，继承链上包含 `GeneralInstance1Channel`。

**③ `time-driver-tim2` feature 存在**

`Cargo.toml:3148` `time-driver-tim2 = ["_time-driver"]`，走 `gp16.rs`。
`gp16.rs:8` 无条件 `use critical_section::CriticalSection`，
而 `critical-section = "1.1"` 在 embassy-stm32 里是**非可选**依赖（第 3193 行），
所以非 `low-power` 下也能编过。

⚠️ **本机不执行编译**（用户明确要求），以上改动只做了逐条 API 静态核对。
首次编译可能需要微调的位置见提交说明。

固件引脚定义已与 V1.3 PCB 逐脚核对一致（PB4~PB7 灯、PC4 J1708_DE、PC5 按键、
PB14 ESP_READY、PB8/PB9 CAN1、PB12/PB13 CAN2、PA2/PA3 USART2、
PB10/PB11 USART3、PC10/PC11 UART4；ADC 十路 PA0/PA4~PA7/PB0/PB1/PC0~PC2）。

## 协议支持

能收发：J1939 / ISO 15765-4 CAN（250k）、CANEX（波特率待定）、J1708/J1587（9600）、
K 线 KW1281（4800/9600）、USB CDC（12M）、WiFi 4、BLE 5。

不能收发：J1850 PWM/VPW、LIN、CAN FD、USB 高速 480M。

详见 `docs/PROTOCOLS.md`。