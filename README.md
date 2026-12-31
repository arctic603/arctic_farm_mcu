# Arctic603-S V1.4 — 非道路/商用车诊断 VCI（拖拉机三协议 · USB 隔离 · Type-C DFU 烧写）

> **V1.4 相对 V1.3 的改动（一句话版）**：**删掉 J1708 整条链路** —— 农机现场基本没有 J1708 设备，这条链路纯属占用板面与 BOM。U4 `SN65HVD1782` 不再贴装，U1 的 pin 22/23/24/29/30 改空脚，J1 的 pin 1 / pin 8 焊盘保留但不接网络；顺带修正 U9 的 BOM 料号为 `ESP32-C3-WROOM-02U-N4`（C2926676），并把丝印版本号改成 `Arctic603-S V1.4`。
> 投板包在 `hardware/_archive_20261229/_v14_out/`（Gerber + BOM + CPL + 下单引导）。
>
> **V1.4 一并包含的裁剪**：PC5 按键取消（板上无 SW1）、8 路总线电压分压取消（ADC 只剩 3 路）、U5（L9637D）DNP 不贴装。
>
> **固件侧同步**：J1708 在固件、协议核心、上位机桥接层三处一起删除（`vci_core::j1708` 模块、`link::msg::J1708_FRAME`、`link::cmd::SET_J1708_ENABLE` / `TX_J1708`、`link::Status.j1708_rx` 全部移除），`Status` 载荷从 27 字节缩短为 **23 字节**。详见 [`docs/HOST_PROTOCOL.md`](docs/HOST_PROTOCOL.md) §3.6。

---

# Arctic603 V1.3（历史版本）— 非道路/商用车诊断 VCI（拖拉机四协议 · USB 隔离 · Type-C DFU 烧写）

> **V1.3 相对 V1.2 的改动（一句话版）**：**打通 Type-C 口直接进 ROM DFU 烧程序** —— 补上 STM32F105 必需的 BOOT0 切换、NRST 复位电路与 PA9(USB_VBUS) 检测分压，同时把 F1 保险丝/C6 输入电容/C19 跨隔离电容改成实际可采购的合规器件。
> 详见 `docs/JLC_SMT_ORDER.md`；投板包在 `releases/v1.3/Arctic603_V1.3_jlcpcb_smt.zip`。
>
> **V1.3 验收状态**：DRC **0 违规 / 0 未连接 / 0 原理图一致性问题**，ERC **0 error**；BOM **50 行 / 80 个 SMT 器件全部已填嘉立创料号**，CPL 与 BOM 数量一致。

| V1.3 新增/变更 | 位号 | 作用 |
|---|---|---|
| BOOT0 下拉 10k + 2 焊盘跳线 | R38 / J7 | 短接 J7 拉高 BOOT0 → 进 ROM DFU |
| NRST 上拉 10k + 100nF + 复位按键 | R37 / C20 / SW2 | 稳定的复位与按键，改善车载 EMC |
| PA9 USB_VBUS 检测分压 10k/20k | R39 / R40 | AN2606 要求 F105 DFU 必须 PA9 为高 |
| 3 针调试焊盘（+3V3/NRST/BOOT0） | J6 | 配合 J5 供 ST-Link 复位下连接 |
| 保险丝改 1.5A/72V 1206 一次性 | F1 | 原 0805 1.5A 自恢复仅 6V，24V 系统会失效 |
| 输入电容改 2.2uF/100V 1210 | C6 | 1210 无 22uF/63V 现货；100V 耐压安全 |
| 跨隔离电容改 1nF/250V 0805 | C19 | 由 50V 升为 250V AEC-Q200 |

**烧写流程**：**先给 J1 的 16 脚上 12V**（⚠️ Type-C 只给 U10 隔离侧供电约 7mA，**不供电给板内**，MCU 没电进不了 DFU）→ Type-C 插电脑 → 按住 SW2 并短接 J7 → 释放 SW2 → 拔 J7 → PC 识别 `STM32 BOOTLOADER (0483:DF11)` → STM32CubeProgrammer / `dfu-util` 直接烧写。

---

# Arctic603 V1.2（历史版本）— 非道路/商用车诊断 VCI（拖拉机四协议 · USB 隔离版）

开源硬件 **下位机 VCI（Vehicle Communication Interface）**，面向 12V/24V 拖拉机、工程机械等非道路国四设备的电气诊断与教学。主控 STM32F105RCT6，支持 **J1939 / CANEX 双 CAN、BOSCH KW1281（K 线）**，板载 **WiFi 4 + BLE 5 无线**，USB 通道经 **ADuM4160 全速 USB 隔离器**与车辆地隔离。

> **V1.2 相对 V1.1 的改动（一句话版）**：**把 USB 通道重新做回隔离** —— 用 **U10 = ADuM4160BRWZ** 替换 V1.1 的「D+/D− 直连 MCU」，隔离栅落在 `x = 89.40 mm`，USB 连接器与笔记本侧全部浮在隔离域内，**带电车辆总线上可以热插拔 USB**。
> V1.1 之所以去隔离，是因为原方案用的 **ADuM1201 是单向数字隔离器、物理上传不了双向 USB**；V1.2 换成专为 USB 设计的 ADuM4160 后该问题消失。

---

## ✅ USB 隔离改版已执行（2026-12-24）

| 项 | V1.1（去隔离） | V1.2（本版） |
|---|---|---|
| USB 数据通路 | D+/D− 0.15mm F.Cu **直连** MCU PA12/PA11 | 经 **U10 ADuM4160BRWZ** 隔离传输 |
| 隔离器件 | 无 | **U10** ADuM4160BRWZ（16-Lead SOIC Wide，5 kV rms / UL1577） |
| 隔离栅 | 无 | `/GND_USB` 铺铜区，`x = 89.40 ~ 104.60`，F.Cu + B.Cu 双面 |
| 隔离侧地 | 与 `GND` 同网 | **`/GND_USB` 独立网络**，仅经 **C19 1n + R36 1M** 与 `GND` 桥接 |
| 隔离侧电源 | 无 | **VBUS1 取电**，内部 3.3V 稳压输出到 `VDD_ISO`（C16 100nF 旁路） |
| 带电插拔 USB | **禁止**（会打坏笔记本 USB 口） | **允许**（隔离栅承担共模） |
| 丝印警告 | `USB: PWR OFF FIRST` | **已删除**（不再需要） |

**改版后状态（V1.3，2026-12-25）**：**86 个位号、97 个网络、365 个焊盘、2643 条走线 + 313 个过孔**；**DRC 0 violation / 0 unconnected / 0 原理图一致性**，ERC **55 条全为 warning、0 error**。

> 本轮在 V1.2 基础上做了三件事：① 修掉 `+5V` 去耦电容孤岛（`unconnected` 1 → 0）；② 清掉全部 124 条悬空走线/过孔残桩（`track_dangling` / `via_dangling` 17 → 0），并同步修正 `U2`/`U3` 的原理图封装字段（`SO-8` → `SOIC-8`），使原理图一致性 28 → 0；③ **原理图 ERC 电气自检 116 → 54 条（全部 warning、0 error）**，同时修正 3 处误标在 ESP32 通信线上的 `no_connect`（`U1.16/PA2`、`U1.17/PA3`、`U1.35/PB14` 恢复有效连接）。

### ADuM4160 引脚接法（已逐脚对照 datasheet Rev.E 核实）

| Pin | 名称 | 功能 | 板内网络 | 接法是否合规 |
|---|---|---|---|---|
| 1 | `VBUS1` | 第 1 侧输入电源（总线 5V） | `/USB_VBUS` | ✅ 直接取 USB VBUS |
| 2 / 8 | `GND1` | 第 1 侧地 | `/GND_USB` | ✅ 两脚并接 |
| 3 | `VDD1` | 内部 3.3V 稳压**输出** | `/VDD_ISO` + C16 100nF | ✅ 仅挂旁路电容 |
| 4 | `PDEN` | 下拉使能 | `/VDD_ISO` | ✅ 标准操作接 VDD1 |
| 5 | `SPU` | 上游速度选择 | `/VDD_ISO` | ✅ 拉高 = 全速 12 Mbps |
| 6 | `UD−` | 上游 D−（对电缆/主机） | `/USB_DM_B` | ✅ |
| 7 | `UD+` | 上游 D+（对电缆/主机） | `/USB_DP_B` | ✅ |
| 9 / 15 | `GND2` | 第 2 侧地 | `GND` | ✅ 两脚并接 |
| 10 | `DD+` | 下游 D+（对 MCU） | `/USB_DP_M` → U1.45 (PA12) | ✅ |
| 11 | `DD−` | 下游 D−（对 MCU） | `/USB_DM_M` → U1.44 (PA11) | ✅ |
| 12 | `PIN` | 上拉使能 | `+3V3` | ✅ 上电即枚举 |
| 13 | `SPD` | 下游速度选择 | `+3V3` | ✅ 拉高 = 全速，与 SPU 一致 |
| 14 | `VDD2` | 第 2 侧电源 | `+3V3` | ✅ |
| 16 | `VBUS2` | 第 2 侧输入电源 | `+3V3` | ✅ 3.3V 供电配置 |

> **注意**：ADuM4160 只支持**低速 1.5 Mbps / 全速 12 Mbps**，**不支持高速 480 Mbps**。STM32F105 的 USB OTG FS 本身就是全速，正好匹配；代价是 USB 虚拟串口吞吐上限约 1 MB/s 量级（远够调试/烧录用）。

### 隔离域边界

- **隔离侧（浮空，对车辆地隔离）**：`J4`（Type-C 全部引脚 + 4 个金属壳焊盘）、`R31`、`R32`（5.1k CC 下拉）、`C16`、`C19`、`R36`
- **非隔离侧（车辆地）**：`U10` 的 9~16 脚、`C17`、`C18`、`U8`、`U1` 等全部板内电路
- **唯一的电气桥接**：`C19` 1n（Y 电容，抑制共模 EMI）与 `R36` 1M（泄放电阻，给隔离域一个直流参考，防静电累积）并联，位于 `(90.00, 43.40)`，F.Cu / B.Cu 各一枚
- **隔离栅位置**：`x = 89.40 mm`，正好从 U10 的左右两列焊盘之间（`x = 81.35` / `x = 90.65`）穿过，栅两侧无任何跨接线

### 代价与边界（务必知晓）

- **隔离只覆盖 USB 通道**。板子本体（CAN / K 线 / 电源）**仍然与车辆 24V 共地**，这是诊断仪的必要条件，不是缺陷。
- 隔离栅的共模耐压由 ADuM4160 承担（5 kV rms / 1 min，UL1577），**不要**在此之上再串接地线或把笔记本与车辆地短接，否则隔离形同虚设。
- 隔离侧由 USB VBUS 供电（全速工作电流典型 7~8 mA），**不从车辆电源取电**，符合 USB 总线供电规范。

---

## 主要特性

- **三协议（双 CAN + K 线）**
  - CAN1：J1939 / ISO 15765-4（250 kbps），OBD 16pin 6/14 脚
  - CAN2：CANEX 扩展 CAN，OBD 16pin 3/11 脚（波特率待样车报文确认）
  - K-line：L9637D，BOSCH KW1281（4800 / 9600 bps），OBD 16pin 7 脚（**V1.4 上 U5 是 DNP**，需手焊才可用）
- **无线（板载，无外露天线/排针）**
  - **WiFi 4**：ESP32-C3-WROOM-02U-N4（U9，4MB Flash，**U.FL 外接天线座**），STA/SoftAP 双模
  - **BLE 5**：同一颗 ESP32-C3 承担本地透传（GATT）
  - MCU ↔ ESP32：**USART2（PA2/PA3）+ PB14 ESP_READY 握手**
- **USB（V1.2 隔离）**：J4 HRO TYPE-C-31-M-12，USB CDC 虚拟串口，**PA11/PA12 → ADuM4160 → 隔离栅 → Type-C**，VBUS 仅作隔离侧供电与检测
- **3 路模拟量监视**：电池电压（PA0，100k/10k 分压，0~36.3V）+ 2 路表笔直通（PC0/PC1，0~3.3V），10Hz 健康检查/电平异常报警；不承担位级波形
- **状态指示**：电源 / CAN1 / CAN2 / 无线 4 路 LED（PB4~PB7，低电平点亮）
- **OBD-II 16pin 公头直插（SAE J1962，一体式）**：**板边直接焊 90° 弯插公头**，插车上 OBD 母座即用；拖拉机 9pin Deutsch 或鳄鱼夹通过转接线接入（见 BOM 映射）。公头外壳 37.6×17.8mm、16 针 4.0mm 间距 / 8.6mm 排距、**Ø2.0mm 通孔**（适配 1.5mm 宽扁针）
- **调试接口全部封闭在壳内**：SWD 由 **J5 pogo-pin 测试焊盘**（Ø1.0mm，SWCLK/SWDIO/GND）承担，合壳后不可触及

## 硬件规格

| 项 | 规格 |
|---|---|
| MCU | STM32F105RCT6（LQFP64，256KB Flash / 64KB RAM，双 bxCAN，USB OTG FS） |
| 电源输入 | 12V / 24V 通用：F1 自恢复保险丝 → SMBJ33A TVS → SS36 防反接 |
| 5V Buck | **TPS54360DDAR**（60V / 3.5A，600 kHz，SO-8-EP PowerPAD）配 B560C 续流、10µH/3A 电感、22µF/63V 输入电容、UVLO/RT/COMP 外围 |
| 3V3 LDO | AMS1117-3.3（5V→3.3V，给 MCU / 收发器 / ESP32） |
| 板卡尺寸 | **95.0 × 45.0 mm**（V1.4 长条一体式诊断棒），2 层板，1.6 mm 厚，圆角 R2，双面 GND 铺铜；无安装孔，配套 3D 打印外壳（REV2 冰脊 92.0×59.0×26.0mm，见 [ENCLOSURE.md](docs/ENCLOSURE.md)）或热缩管封装 |
| 网络数 | **97**（V1.1 为 94；V1.2 新增 `/GND_USB`、`/VDD_ISO`、`/USB_DP_B`、`/USB_DM_B`，并把 `/USB_DP`、`/USB_DM` 改名拆分为 `_M` / `_B` 两侧；清理阶段移除 DNP 件 `L1` 后减 1） |
| 隔离器件 | **U10 ADuM4160BRWZ**（SOIC-16W 7.5×10.3mm，1.27mm 间距，B.Cu 贴装） |
| 诊断口 | **OBD-II 16pin 90° 弯插公头**（自建符号/封装 `OBD_Male_RA_16P`，THT 4.0mm×8.6mm，2.0mm 钻孔 / 2.6mm 焊盘） |
| 其他接口 | J4 Type-C 16P（USB CDC，**经 ADuM4160 隔离**）、J5 SWD pogo 3 焊盘 |
| 已删除 | ~~J2 表笔排针~~、~~J3 SWD 排针~~、~~U6 JDY-31 蓝牙排针~~ |

### OBD-II 16pin 针脚定义

| Pin | Arctic603 网络 | 说明 | 对应 9pin Deutsch |
|---|---|---|---|
| 1 | — | **V1.4 起不接**（焊盘保留，无网络） | — |
| 2 | NC | J1850 PWM+ 预留 | — |
| 3 | CANEX_CANH | 扩展 CAN_H | H |
| 4 / 5 | GND | 车身地 / 信号地 | A |
| 6 / 14 | J1939_CANH / L | CAN1（J1939/ISO15765） | C / D |
| 7 | KLINE | ISO9141 / KW1281 K 线（U5 DNP） | — |
| 8 | — | **V1.4 起不接**（焊盘保留，无网络） | — |
| 9 / 10 / 15 | NC | 预留 / J1850− / L 线 | — |
| 11 | CANEX_CANL | 扩展 CAN_L | J |
| 12 / 13 | PROBE_CH1 / CH2 | 表笔测量通道（ADC 已采样） | — |
| 16 | VBAT_RAW | 常电 +12/24V | B |

### MCU 主要引脚分配

| 功能 | 引脚 | 备注 |
|---|---|---|
| CAN1 | PB8/PB9（重映射） | TJA1051T/3（U2），pin5 VIO=+3V3 |
| CAN2 / CANEX | PB12/PB13 | TJA1051T/3（U3），pin5 VIO=+3V3 |
| ~~J1708~~ | ~~USART3 PB10/PB11 + PC4 DE~~ | **V1.4 已删除**（U4 不贴装，这 3 个脚改空脚） |
| K-line | UART4 PC10/PC11 | L9637D（U5，**DNP 不贴装**） |
| 无线（WiFi+BLE） | USART2 PA2/PA3 + PB14 ESP_READY | ESP32-C3-WROOM-02U（U9） |
| ~~蓝牙~~ | ~~USART1 PA9/PA10~~ | V1.1 起空闲（JDY-31 已删） |
| USB | **PA11（DM_M）/ PA12（DP_M）** | **→ U10 ADuM4160 隔离侧 → J4** |
| USB VBUS 检测 | PA9 | 分压输入，DFU 需要 |
| SWD | PA13/PA14 | J5 pogo 焊盘 |
| ADC 监视 | PA0（电池）、PC0 / PC1（表笔） | **V1.4 只剩 3 路** |
| LED | PB4~PB7 | 4 路低电平点亮 LED（**V1.4 无按键**） |
| 表笔 | PC0 / PC1 | PROBE_CH1/CH2（原 J2 已删，改为 ADC 采样） |

> 完整 BOM（含嘉立创参考料号）、9pin 转接线、上料/焊接顺序见 [BOM.md](BOM.md)。

## 转接线整备包（HARNESS-1.0）

板子 J1 是 **16 针公头**，所以任何要插到板子上的线，末端都必须是 **16P 母座**。四根线：

| 线 | 作用 | 必要性 |
|---|---|---|
| **A** 台架取电线 | 鳄鱼夹 + 3A 慢熔保险丝 → 16P 母座，只接 **16 / 4 / 5** | **必备** |
| **B** 9 针 Deutsch | 9P 母头 → 16P 母座，拖拉机 J1939 主用 | **必备** |
| **C** 120Ω 终端棒 | 16P 母座 + 120Ω 跨 pin 6/14，台架单 ECU 时用 | 选备 |
| ~~**D** 6 针 Deutsch~~ | ~~老车 J1587/J1708~~ → **V1.4 取消**（板子已无 J1708 通路） | — |

**9P ↔ 16P 映射**（SAE J1939-13，字母跳过 I）：

| 9P | 功能 | 16P | 9P | 功能 | 16P |
|---|---|---|---|---|---|
| A | 电瓶地 | **4 + 5** | F | ~~J1708 +~~ | **不接**（V1.4） |
| B | 电瓶 + | **16** | G | ~~J1708 −~~ | **不接**（V1.4） |
| C | CAN_H | **6** | H | 第二路 CAN 高 | **3** |
| D | CAN_L | **14** | J | 第二路 CAN 低 | **11** |
| E | 屏蔽 | 单端接 | | | |

> ⚠️ **R1 / R2 上车前改 0Ω 或不贴。** 车总线已有 2×120Ω，板子再并一个变 40Ω 会丢帧；台架单 ECU 时用外部终端棒。
> ⚠️ **pin 4 和 pin 5 两个地都要接**，只接一个会抬高整板地电位，ADC 采样会飘。
> ⚠️ **J1 买 Type B（24V 版），不要买 Type A。** SAE J1962 的 Type A（12V）与 Type B（24V，蓝色标识）防呆键位不同，Type A 公头插不进 Type B 母座；Type B 公头两种都能插。转接线的 16P 母座也要选同一 Type。

完整接线图（可 A4 打印）：[`docs/harness/Arctic603_转接线整备图.html`](docs/harness/Arctic603_转接线整备图.html)　｜　文字版：[`docs/ADAPTER_HARNESS.md`](docs/ADAPTER_HARNESS.md)

## 外壳（3D 打印，参数化生成）

板子本身**没有安装孔**，靠外壳固定。REV2「冰脊」外形 **92.0 × 59.0 × 26.0 mm**，壁厚 2.5mm，四角 R6 圆角，左端开放让 J1 OBD 公头穿出，右端封闭开 Type-C 插口。

| 项 | 值 |
|---|---|
| 底座 STL | `hardware/enclosure/stl/Arctic603_Ridge_base.stl`（3426 面，水密） |
| 上盖 STL | `hardware/enclosure/stl/Arctic603_Ridge_lid.stl`（3172 面，水密，下腔掏空） |
| 按键帽 STL | `hardware/enclosure/stl/Arctic603_Ridge_button.stl`（TPU，Ø9 球冠） |
| 尺寸图 | `hardware/enclosure/stl/Arctic603_Ridge_drawing.svg` |
| 装配预览 | `hardware/enclosure/stl/assembly.jpg` |
| 净空校验 | `hardware/enclosure/stl/clearance_report.txt`（全部通过，最紧 0.50mm） |

**设计要点**：三级阶梯顶面（框架 z=21.5 → 面板 z=26.0）+ 26×21mm 铭牌凹槽；23×8mm 贯穿导光条槽替代 4 个圆孔；侧壁 12 条百叶散热；分型面 1.0×1.5mm 止口阴影槽；底部 1.5mm 倒角。对标 Rlink J2534 的厚实比例（参考设备实测宽约 5x cm、高约 2.6cm），但用几何层次而非金属铭牌做质感——因为金属壳会屏蔽 ESP32 天线。

**材料**：推荐 **PETG**（Tg 80℃）或 **ASA**（抗 UV 优）；**不要用 PLA**（Tg 55–60℃，夏季车内会软化）。金属壳不可用——会屏蔽 ESP32 的 2.4GHz 天线。

**重新生成**（只需 numpy，不需要 CAD 软件）：

```bash
cd hardware/enclosure
python gen_enclosure.py && python diag_views.py && python verify_clearance.py
```

完整设计说明、打印参数、装配步骤：[`docs/ENCLOSURE.md`](docs/ENCLOSURE.md)

## 3D 预览（双格式文件）

V1.0-Stick 的三张 3D 渲染图被打包成一个**同时是 MP4 和 ZIP** 的文件：

```
docs/media/Arctic603_3D_preview.mp4     4.5 MB
```

| 打开方式 | 结果 |
|---|---|
| 双击 / 用播放器打开 | 播放 9.6 秒 3D 预览轮播视频（1600×900 / 30fps / 288 帧，真实 MPEG-4 流） |
| 右键 → 解压 / `unzip` | 得到 3 张原始 PNG（`iso` / `top` / `bottom`，与 `docs/images/` 逐字节相同） |

**原理**：MP4 是 box 结构，播放器顺序读完 `ftyp → free → mdat` 就停止，根本不看待其后的字节；
ZIP 读取器从文件尾向前找 EOCD 签名（`PK\x05\x06`），因此把 ZIP 追加在 MP4 后面，两边都能正常解析。
同时把 ZIP 内部所有偏移量补上了 MP4 前缀长度，做成**标准 ZIP**——
这样 Windows 资源管理器（.NET `ZipArchive`）和 Python `zipfile`、Info-ZIP 都能解压，
而不是只有后者能容忍"开头有附加数据"。

重新生成（需要 `opencv-python` + `numpy`）：

```bash
python tools/scripts/make_polyglot_preview.py
```

## 协议支持速查

| 能收发 | 不能收发 |
|---|---|
| J1939 / ISO 15765-4 CAN（250k）、CANEX（波特率待定）、K 线 KW1281（4800/9600，U5 DNP）、USB CDC（12M）、WiFi 4、BLE 5 | J1708/J1587（V1.4 已移除）、J1850 PWM/VPW、LIN、CAN FD、USB 高速 480M |

> **注意**：硬件只提供物理层，**J1939 传输层、UDS、KWP2000 都在上位机实现**（`vci-bridge`）。
> 固件交付的是原始帧/字节，不是解码后的转速水温。
>
> 固件（`vci-core` / `vci-fw`）已入库，实现了：CAN 收发、K 线收发、3 路 ADC、
> J1939 标识符编解码 + 地址声明 + 传输层重组、以及全部上下行链路协议。
> 具体到哪一步见 [`docs/J1939_PROTOCOL.md`](docs/J1939_PROTOCOL.md) §8「本仓库实现状态」。
>
> 完整矩阵（含 ADC 分压比、OBD 16 针逐针状态、实车验证清单）：[`docs/PROTOCOLS.md`](docs/PROTOCOLS.md)

## 目录结构

```
.
├── README.md                  # 本文件（仓库总览）
├── BOM.md                     # 物料清单、引脚映射、采购/焊接说明
├── Cargo.toml                 # Rust workspace 根（五个 crate）
├── LICENSE                    # Apache-2.0
├── .gitignore
│
├── vci-core/                  # **协议核心**（no_std + 零依赖，PC 上跑测试）
│   └── src/
│       ├── slip.rs            #   SLIP 编解码（RFC 1055）
│       ├── link.rs            #   MCU↔上位机 帧格式 / CRC16 / 命令与应答
│       ├── can.rs             #   CAN 帧抽象与链路编解码
│       ├── j1939.rs           #   29 位 ID 编解码 + 传输层（TP）重组
│       ├── dm.rs              #   J1939 故障码 DM1/DM2 解析（SPN/FMI/OC/CM）
│       ├── isotp.rs           #   ISO 15765-2（ISO-TP）帧编解码与重组（UDS 用）
│       ├── kline.rs           #   KW1281 组帧
│       └── adc.rs             #   3 通道定义与电压换算
│
├── vci-fw/                    # **STM32F105RC 固件**（embassy）
│   ├── .cargo/config.toml     #   默认 target（只在 vci-fw 目录下生效）
│   └── src/
│       ├── main.rs            #   任务表与 spawn
│       ├── board.rs           #   时钟 / 引脚 / 中断绑定
│       ├── bus.rs             #   3 条总线采集 + 发送队列
│       ├── uplink.rs          #   上行组帧 + 下行命令派发
│       └── adc.rs             #   ADC 驱动
│
├── vci-host/                  # PC 解码工具（CLI）：dump 文件 / stdin → 可读表格 / CSV
│
├── vci-bridge/                # 上位机会话层：事件流 + 命令构造器（APP / 调试台共用）
│
├── arctic-farmer/             # ArcticFarmer —— 农机诊断 PC 端（Tauri 2 + 静态 Web 前端）
│
├── docs/                      # 文档
│   ├── J1939_PROTOCOL.md      # **J1939 协议实现手册**（标准原文逐条 + 代码映射 + 偏差清单）
│   ├── HOST_PROTOCOL.md       # **上位机通信协议**（SLIP/帧格式/全部消息/命令时序/常见坑）
│   ├── PROTOCOLS.md           # **协议支持矩阵**（能收什么/不能收什么/引脚映射/ADC 分压/实车验证清单）
│   ├── ENCLOSURE.md           # **外壳设计方案**（尺寸/净空/3D 打印材料选型/打印参数/装配）
│   ├── JLC_SMT_ORDER.md       # **嘉立创 SMT 下单说明**（文件清单/补料号清单/下单前检查）
│   ├── ADAPTER_HARNESS.md     # 转接线整备包（针脚映射/检查流程/排查表）
│   ├── V1.1_SELECTION.md      # V1.1 选型决策与改版规格
│   ├── V1.2_SELECTION.md      # V1.2 USB 隔离改版规格（ADuM4160 选型/隔离栅/桥接）
│   ├── drc_report.json        # 最新 KiCad DRC（--severity-all --schematic-parity）
│   ├── erc_report.json        # 最新 KiCad ERC
│   ├── preview/               # 正/反面 PDF、SVG 与 JPG 预览
│   ├── images/                # 3D 渲染图（原始 PNG）
│   ├── media/                 # **双格式文件**：Arctic603_3D_preview.mp4（能播 / 能解压）
│   └── harness/               # 转接线接线图（A4 可打印 HTML）
│
├── hardware/                  # 硬件工程
│   ├── pcb/                   # KiCad 10 工程（原理图 + PCB）
│   │   ├── Arctic603.kicad_pro
│   │   ├── Arctic603.kicad_sch
│   │   ├── Arctic603.kicad_pcb
│   │   └── fp-lib-table / sym-lib-table   # 使用 ${KIPRJMOD}/../lib 相对路径
│   ├── lib/                   # 自建 KiCad 库（Arctic603）
│   │   ├── Arctic603.kicad_sym
│   │   ├── Arctic603.pretty/
│   │   │   ├── OBD_Male_RA_16P.kicad_mod     # OBD-II 16P 90° 弯插公头（4.0mm/8.6mm）
│   │   │   ├── SWD_POGO_3.kicad_mod          # SWD pogo 测试焊盘
│   │   │   └── MountingHole_3.2mm.kicad_mod
│   │   └── 3d/OBD_Male_RA_16P.wrl            # 公头简化 3D 外壳（37.6×17.8mm）
│   └── enclosure/             # **参数化外壳生成器**（numpy 体素化，无 CAD 依赖）
│       ├── gen_enclosure.py   # REV2「冰脊」生成器（改尺寸只需改参数区）
│       ├── diag_views.py      # 三视图 + 装配图渲染
│       ├── verify_clearance.py# 净空校验（器件 vs 壳）
│       └── stl/               # Arctic603_Ridge_{base,lid,button}.stl、SVG 尺寸图、
│                              #   预览/三视图、clearance_report.txt
│
├── fab/                       # 生产输出（kicad-cli 直接导出，可用脚本复现）
│   ├── gerber/                # 11 层 Gerber + job 文件
│   ├── drill/                 # PTH / NPTH 钻孔 + 钻孔报告
│   ├── pos/                   # SMT 坐标
│   └── bom/                   # BOM CSV + 网表
│
├── releases/                  # **正式版归档**（一版一目录，含校验和）
│   ├── README.md              # 版本索引
│   └── v1.2/                  # 当前正式版
│       ├── RELEASE_NOTES.md   # 本版说明、交付物清单、已知问题
│       ├── SHA256SUMS.txt     # 全部交付物 SHA-256 校验和
│       ├── Arctic603_V1.2_fab.zip        # 制板包（Gerber + Drill + Pos + BOM + 预览）
│       ├── Arctic603_V1.2_jlcpcb_smt.zip # 嘉立创 SMT 上传包
│       └── jlc/               # 嘉立创 BOM / CPL（可单独上传）
│
└── tools/                     # 导出与打包脚本
    ├── export_v12.ps1         # 一键重导 DRC/ERC/Gerber/Drill/Pos/BOM/Netlist
    ├── export_all.ps1 / .sh   # 同上（含 PDF/SVG 预览导出）
    └── scripts/
        ├── jlc_bom_cpl.py     # 生成嘉立创 BOM + CPL（Y 轴翻转/位号展开/一致性校验）
        ├── package_release.py # 一键生成 releases/v1.2 全部交付物 + SHA256SUMS
        ├── make_polyglot_preview.py  # 生成 MP4+ZIP 双格式 3D 预览
        └── router.py          # 布线辅助
```

## 正式版归档

所有交付物按版本归档在 [`releases/`](releases/)，一版一目录，每个版本附 `SHA256SUMS.txt` 校验和。当前正式版：**V1.2** → [`releases/v1.2/`](releases/v1.2/)。

| 交付物 | 用途 |
|---|---|
| `releases/v1.2/Arctic603_V1.2_fab.zip` | 制板包：Gerber + Drill + Pos + BOM + 预览图 + DRC 报告 |
| `releases/v1.2/Arctic603_V1.2_jlcpcb_smt.zip` | 嘉立创 SMT 上传包（Gerber + Drill + BOM + CPL + 下单说明） |
| `releases/v1.2/jlc/Arctic603_BOM_V1.2.csv` | 嘉立创 BOM（74 贴装位，8 行已带料号） |
| `releases/v1.2/jlc/Arctic603_CPL_V1.2.csv` | 贴片坐标（Y 轴已翻转，单位 mm） |
| `releases/v1.2/source/Arctic603_V1.2_source.zip` | 源码归档（`git archive` 导出，与 tag `v1.2` 完全一致） |

一键重新生成全部交付物与校验和：

```bash
python tools/scripts/package_release.py
```

## 打开与制板

1. **KiCad 10.0+** 打开 `hardware/pcb/Arctic603.kicad_pro`（工程库表已使用相对路径 `${KIPRJMOD}/../lib`，克隆后可直接打开）。
2. 最新 DRC（`kicad-cli pcb drc --schematic-parity --refill-zones --all-track-errors`）：**0 violation / 0 unconnected pad / 0 原理图一致性**，见 `docs/drc_report.json`；ERC（`kicad-cli sch erc --severity-all`）：**54 条 warning / 0 error**，逐项性质见下表，均为绘制规范与库管理提示，无电气错误，见 `docs/erc_report.json`。

   | 类别 | 条数 | 性质与处置 |
   |---|---|---|
   | `endpoint_off_grid` | 42 | R10–R23 共 14 只 100k 电阻按 1mm 栅格放置，引脚与引线端点不在 1.27mm 栅格上。**引脚与导线端点坐标完全重合，电气连通无误**；整体平移到 1.27mm 栅格会让这 14 段引线变成 0.63mm 斜线，故保留原状 |
   | `isolated_pin_label` | 6 | `NC_J1850P` / `NC_J1850N` / `NC_9`（J1 的 J1850 引脚，命名即以 `NC_` 前缀声明不接）、`LIN_L`、`BT_RX` / `BT_TX`（预留蓝牙 UART，全网仅 `U1.42`/`U1.43` 一个引脚）。属**有意预留**，非漏接 |
   | `same_local_global_label` | 3 | 电源符号（`GND`/`+5V`/`+3V3`）与同名的本地网络标签混用，KiCad 提示表达方式不统一；两种写法在 KiCad 中合并到同一网络，**不影响连通** |
   | `lib_symbol_mismatch` | 2 | `J1`(`OBD_Male_RA_16P`)、`U5`(`L9637D`) 的内嵌符号与 `Arctic603` 库中版本存在差异；原理图实际使用内嵌符号，**不影响网表** |
   | `lib_symbol_issues` | 1 | `U10`(`V12_AD4160`) 为工程自定义符号，未收入 `Arctic603` 库文件；建议后续补录入库，避免“从库更新”时被覆盖 |
3. 布线：2 层，双面 GND 铺铜；工艺规则 `min_track_width 0.15`、`clearance 0.15`、`via 0.50/0.30`、`min_through_hole 0.20`、`copper_edge 0.30`（均符合嘉立创标准工艺）。
4. **插件器件**：J1 OBD 公头（16 脚 Ø2.0mm 孔）、Y1 8MHz HC-49S 手焊；**U7（TPS54360）底部 PowerPAD 散热焊盘建议交 SMT 或热风/加热台焊接**，焊盘含热过孔阵列。
5. **J1 公头采购/验证**：参考 ATTEND 226A-1202、TXGA FOBD26-M16BK2K-000、ANTENK 4mm 弯插公头等（4.0mm 间距、排距 8.6mm、外壳 37.6×17.8mm）。**若实物带定位柱，请按规格书补 2 个 NPTH 定位孔**（当前封装只有 16 个引脚焊盘）。
6. 电源适用范围：**12V 与 24V 系统通用**。24V 场景关键是 D1=SMBJ33A + C6 63V 耐压，切勿替换回 50V 电容或更高钳位 TVS。
7. **U9 需另配 U.FL 天线**（WROOM-02U 是 U.FL 外置天线版本，模块上无 PCB 天线）。推荐 2.4GHz 3dBi FPC 天线 + 1.13mm 同轴线，贴在外壳内壁最高处。
8. **U10 在 B 面**（底面贴装），回流焊时与其它 B 面器件一并过炉；SOIC-16W 间距 1.27mm，手焊建议拖焊 + 助焊剂。
9. **嘉立创 SMT 贴片**：`python tools/scripts/jlc_bom_cpl.py` 生成 `releases/v1.2/jlc/Arctic603_BOM_V1.2.csv` + `Arctic603_CPL_V1.2.csv`（74 个贴装位：Top 69 / Bottom 5，已排除插件件 J1/Y1、焊盘 J5、DNP 件 Y2）。**BOM 里只有 8 行带嘉立创料号，其余需在立创商城逐个补全**——空料号会导致匹配失败。完整下单步骤、补料号清单、手工焊件与下单前检查项见 [`docs/JLC_SMT_ORDER.md`](docs/JLC_SMT_ORDER.md)。

## 固件 / 上位机

### 已入库的五个 crate

| crate | 目标 | 内容 | 状态 |
|---|---|---|---|
| `vci-core` | `no_std`，零依赖 | 协议核心：SLIP、link 帧、CAN/J1939/ISO-TP/K 线、ADC 换算 | ✅ **单元测试全过**（`cargo coretest`），PC 上可直接跑 |
| `vci-fw` | `thumbv7m-none-eabi`（STM32F105RC） | embassy 固件：3 条总线收发 + 上行链路 + 命令派发 | ✅ 编译通过（`cargo fw`） |
| `vci-host` | `x86_64`（CLI） | 把固件的 SLIP 流解码成可读表格 / CSV | ✅ 可用（`cargo host`） |
| `vci-bridge` | `x86_64`（lib） | 上位机会话层：`Event` 事件流 + `Command` 构造器 + UDS 服务层 `uds`（含事务器 `Tester`）+ `signals`（J1939 数值换算） | ✅ 可用（APP / 调试台共用） |
| `arctic-farmer` | `x86_64`（Tauri 2） | **ArcticFarmer**：农机诊断 PC 端（串口/TCP/回放，仪表 + 报文表格 + UDS 一键诊断 + 发送） | 🚧 初版（`cargo run -p arctic-farmer`） |

**`vci-core` 零依赖是刻意的**：协议层必须能在 PC 上跑单元测试（才能覆盖 1785 字节长报文
这种在板子上很难构造的场景），也必须能塞进 64 KB RAM 的 F105。

### 固件的任务划分

```text
                  ┌─────────────┐
   CAN1  ◄─► ─────┤ can1_task   │
   CAN2  ◄─► ─────┤ can2_task   │────┐
   K 线  ◄─► ─────┤ kline_task  │    │  BusEvent
   ADC   ◄─ ─────┤ adc_task    │────┘
                  └─────────────┘         │
                                          ▼
                                   ┌─────────────┐
                                   │ uplink_task │──► SLIP ──► USART2 ──► ESP32
                                   └─────────────┘
                                          ▲
                  ┌─────────────┐         │  BusEvent::CmdAck
                  │  cmd_task   │─────────┘
                  └─────────────┘
                     ▲
        USART2 ◄─────┘  SLIP ◄── ESP32 ◄── 上位机
```

**为什么每个总线一个任务**：各总线的"帧边界"来源完全不同
（CAN 靠硬件邮箱、K 线靠帧头长度字段、ADC 靠定时）。
硬塞进一个 `select` 里，几套逻辑会互相干扰。

**为什么发送队列是三条而不是一条**：共享队列的话，CAN1 任务可能取到"发给 CAN2"的请求，
只能再放回去——放回去这一步既可能失败（队列又满了），也可能让两个任务互相踢皮球。

### 构建

```bash
cargo fw          # 编译固件（release + thumbv7m-none-eabi）
cargo flash       # 编译 + probe-rs 烧录（STM32F105RCT6）
cargo coretest    # 跑协议核心单元测试
cargo host -- -q dump.bin   # 跑上位机解码器
```

> ⚠️ **不要给 `vci-fw` 加 `bind_interrupts!` 里的 `TIM2`**。`time-driver-tim2` feature
> 会让 embassy-stm32 自己绑一个内部 handler，用户代码再绑一次会链接期报 duplicate symbol。
> 想换时间驱动去改 feature（`time-driver-tim3`），不是改 `board.rs`。

### 文档

| 文档 | 写给谁 |
|---|---|
| [`docs/J1939_PROTOCOL.md`](docs/J1939_PROTOCOL.md) | 要理解"车上在跑什么"的人 —— 29 位 ID、地址声明、传输协议、DTC、物理层，每条都标了标准章节 |
| [`docs/HOST_PROTOCOL.md`](docs/HOST_PROTOCOL.md) | 做 APP / PC 端的人 —— SLIP、帧格式、全部上下行消息、命令时序、常见坑 |
| [`docs/PROTOCOLS.md`](docs/PROTOCOLS.md) | 硬件能力矩阵 —— 引脚映射、OBD 16 针逐针状态、ADC 分压、实车验证清单 |

### 后续（ESP32 / 上位机）

- ESP32-C3：STA 连现场 WiFi → 配网页面/Flash 保存 SSID+密码+服务器 → MQTT/TLS（或 TCP）实时回传采集帧；同时提供 BLE GATT 透传替代原 JDY-31 SPP。
  **ESP32 侧建议只做透明转发**——`vci-core` 里的 SLIP + link 帧已经是完整的应用层协议，
  在 ESP32 上再翻一层 JSON 只会多一处需要同步的格式。
- **发射功率必须显式拉满**（否则现场演示信号不如预期）：
  - BLE：`esp_ble_tx_power_set(ESP_BLE_PWR_TYPE_DEFAULT, ESP_PWR_LVL_P9)` → +20 dBm
  - WiFi：`esp_wifi_set_max_tx_power(84)` → 20.5 dBm
- **SoftAP 演示兜底**：现场无路由器时，手机/笔记本直接连板子热点，不依赖现场网络。
- **USB CDC 吞吐预期**：ADuM4160 限全速 12 Mbps，实际 CDC 有效吞吐约 0.8~1.0 MB/s，仅用于调试日志与 DFU/烧录，**不要**指望它传实时总线数据（实时数据走 WiFi/BLE）。**⚠️ 固件目前尚未实现 USB CDC**（`vci-fw` 里没有 USB 设备栈，PA11/PA12 只给 ROM DFU 用）；要做 Type-C 直连调试，需在固件里补 USB CDC 任务。
- 待确认：CANEX 协议帧格式 / 波特率（需要实车或平台抓取样例）。

## 已知事项 / TODO

**✅ 本轮已解决（2026-12-24）**

- [x] **+5V 去耦电容孤岛（`unconnected_items` 1 → 0）**：`C9`（100µF）、`C10`（100nF）、`C13`（10µF）的 +5V 焊盘原被 F.Cu 上的 `+3V3` 横墙（`y = 38.5`）与 B.Cu 上的 `/USB_DP_M`、`/USB_DM_M` 两条平行斜线封死，只用一段 0.15mm 阶梯线连成孤岛。已通过微移 `C9`（78.03→79.50）、`C10`（83.55→84.50）、`C13`（86.05→87.00）并重新布线解决，`+5V` 现有 10 个焊盘全部连通（`C13.1, U4.8, U2.3, L2.2, C7.1, R24.1, U8.3, U3.3, C10.1, C9.1`）。
- [x] **124 条悬空走线/过孔残桩（`track_dangling` / `via_dangling` 17 → 0）**：全部为布线工具留下的"半截线"——一端连着焊盘、另一端悬空，或整条悬浮铜。逐链追溯后按规则删除（链上无焊盘 → 全删；链上单焊盘且该焊盘另有连接 → 全删；链上多焊盘 → 只删悬空端到第一个焊盘之间），删除过程每轮复核 `unconnected` 始终为 0，确认未切断任何有效网络。
- [x] **`U2` / `U3` 原理图封装字段不一致（parity 28 → 0）**：原理图侧写 `Package_SO:SO-8_3.9x4.9mm_P1.27mm`，PCB 侧实际用 `Package_SO:SOIC-8_3.9x4.9mm_P1.27mm`（`U4` 已是 `SOIC-8`）。已把 `U2`/`U3` 的原理图字段改为 `SOIC-8`，与 PCB 对齐。
- [x] **`L1`（共模电感，DNP 死件）已从 PCB 与原理图同步移除**，位号 79 → 78、网络 98 → 97。

**其余遗留（V1.1 起既有，非本次引入，不阻断投板）**

- [x] ~~U1.7 NRST 无复位电路~~ → **V1.3 已补**：R37 10k 上拉 + C20 100nF + SW2 复位按键
- [x] ~~U1.60 BOOT0 直连 GND，无法进 DFU~~ → **V1.3 已补**：R38 10k 下拉 + J7 两焊盘跳线（短接拉高进 ROM DFU）
- [ ] Y2（32.768kHz）两脚全悬空：PC14/PC15 未引出，RTC 不可用 → 建议 **DNP 不贴**
- [ ] U5（L9637D）pin2 `LO` / pin8 `LI` 悬空：需对照 datasheet 确认是否为保留脚
- [ ] `/BT_RX`、`/BT_TX` 各仅 1 个焊盘（U1.42/U1.43）：原 JDY-31 的 USART1，可作 UART 调试口预留
- [ ] USB 无 ESD 保护器件（J4 的 D+/D− 直入 ADuM4160），农机现场插拔建议加 `USBLC6-2SC6` 一类 TVS（V1.3）
- [ ] CANEX 协议解析（待样报文）
- [ ] 上位机 PC 端 **ArcticFarmer**（`arctic-farmer/`，Tauri 2 + 静态 Web 前端，初版已入库）—— 发送侧多帧 / 保存文件 / 更多视图待补；APP 端按 [`docs/HOST_PROTOCOL.md`](docs/HOST_PROTOCOL.md) 实现即可
- [ ] J1939 地址声明的**冲突仲裁**（收 60928 比 NAME）—— 目前只发不仲裁
- [ ] J1939 传输层**发送侧握手**（收 RTS 后回 CTS/EOMACK）—— 目前只能主动发单帧
- [ ] 24V 整车抛负载实测验证

**固件侧读标准发现的 5 处偏差（2026-12-28，已全部修复并配回归测试）**

对着 `SAE_J1939_中文版` 原文逐条核对 `vci-core` 时发现的，都属于"看起来像、实际不对"，
**不改的话功能测不出来**（总线上根本没有 `0x1C` 这个控制字节，代码会一直走"忽略"分支）：

| # | 位置 | 原来 | 标准 | 后果 |
|---|---|---|---|---|
| 1 | `TP_CM_CTS` | `0x1C` | `0x11` | 收不到 CTS，长报文请求永远失败 |
| 2 | `TP_CM_END_ACK` | `0x1B` | `0x13` | 识别不到连接正常结束 |
| 3 | `TP_CM_ABORT` | `0x19` | `0xFF` | 收到 Abort 不中止会话 |
| 4 | TP.DT 序号回绕 | `0x7F` | `1..=255` | 889 字节以上报文被误判跳号 |
| 5 | `J1939_CLAIM_ADDRESS` 注释 | PGN 65227 | PGN **60928** | 65227 是 DM2，照注释实现会发错 PGN |

细节见 [`docs/J1939_PROTOCOL.md`](docs/J1939_PROTOCOL.md) §8.2。

> 另外顺带修掉一个**不是标准问题、但同样"静默出错"**的实现 bug：
> `send_can` 原来用 `cf.id as u16` 喂给 `Frame::new_standard`，
> 超范围的高位会被类型转换丢掉（`0x1_0000` → `0`）然后通过校验，
> 结果发上总线的 ID 跟上位机以为的完全不同。
> 现在改成先判范围再转换，并且补上了远程帧（RTR）的支持——
> 原来 RTR 标志被忽略，会发出一帧**带数据的普通帧**，对端看到的完全不是请求。

**历史**

- V1.0 已由 TPS54302（28V 上限）升级为 TPS54360（60V），并修复了早期原理图自动连线造成的 KLINE/VBAT_PROT、LED 指示等短接问题。
- **V1.0-Stick 布局改版**——原 80×88mm 方形板改为 105×45mm 一体式长条板：J1 换成真实 4.0mm/8.6mm 弯插公头、移除安装孔、双层重布。
- **V1.1 去排针改版**——删 J2/J3/U6，板载 ESP32-C3-WROOM-02U（WiFi+BLE），USB 换 Type-C，新增 ADuM1201 + ME6211 + CC 下拉；修复 U1.12 VSSA 悬空。
- **V1.1 去隔离改版**——因 ADuM1201 是单向隔离器传不了双向 USB，删 U10/U11/C16，USB D+/D− 改 F.Cu 桥接直连。
- **V1.2 USB 隔离改版**——换用 ADuM4160BRWZ 重做隔离；R31/R32 改接 `/GND_USB`；J4 A8/B8 改 no_connect；新增 `/GND_USB` 隔离铺铜（x = 89.40 起）；新增 C16 / C17 / C18 / C19 / R36；丝印删除 `USB: PWR OFF FIRST`；位号 73 → 79，网络 94 → 98。
- **V1.2 清理与 DRC 归零（2026-12-24）**——修复 `+5V` 去耦电容孤岛（微移 C9/C10/C13 并重布线）；删除 124 条悬空走线/过孔残桩（走线 2198 → 2077、过孔 305 → 303）；`U2`/`U3` 原理图封装字段 `SO-8` → `SOIC-8`；移除 DNP 件 `L1`（位号 79 → 78、网络 98 → 97）。DRC **12 warning + 28 parity + 1 unconnected → 0 / 0 / 0**。
- **V1.2 原理图 ERC 自检（2026-12-24）**——删除 33 组“网络标签 + 2.54mm 孤立引线”（原理图右侧的网络名罗列，未连接任何引脚）；删除 13 个错位 `no_connect`（漂浮在空白处，距最近引脚 20~41mm）；**删除 3 个误标在 ESP32 通信线上的 `no_connect`**，使 `U1.16/PA2`、`U1.17/PA3`、`U1.35/PB14` 恢复有效连接；16 个按 1mm 栅格放置的器件（`C14`–`C19`、`R31`–`R36`、`U9`、`U10`、`J4`、`J5`）平移至 1.27mm 栅格。ERC **116 → 54 条，0 error**；PCB 网表与 DRC 未受影响（netlist 126800 字节前后一致，DRC 仍 0/0/0）。
- **V1.2 文档与外壳（2026-12-24）**——新增 [`docs/PROTOCOLS.md`](docs/PROTOCOLS.md)（协议支持矩阵，引脚/网络映射全部从 KiCad XML 网表逐条核对）与 [`docs/ENCLOSURE.md`](docs/ENCLOSURE.md)（外壳设计方案）；新增 `hardware/enclosure/` 参数化外壳生成器（numpy 体素化 + 贪心网格化，无 CAD 依赖），输出水密 STL（底座 460 面 / 上盖 1996 面，`non-manifold 0`）+ SVG 尺寸图 + 6 张诊断视图 + 装配图；净空校验 18 项全通过（最紧 Y1 晶振 0.55mm、U10 0.50mm）；**修正 `BOM.md` 中 U9 尺寸错误**（`18×25.5mm` → **`18.0×14.3×3.2mm`**，25.5 是 ESP32-WROOM-32 的尺寸，与 WROOM-02U 无关）。

## License

[Apache License 2.0](LICENSE)