# Arctic603 V1.0 — 非道路/商用车诊断 VCI（拖拉机四协议）

开源硬件 **下位机 VCI（Vehicle Communication Interface）**，面向 12V/24V 拖拉机、工程机械等非道路国四设备的电气诊断与教学。主控 STM32F105RCT6，支持 **J1939 / CANEX 双 CAN、J1708/J1587、BOSCH KW1281（K 线）**，板载 **WiFi 远程数据回传 + 蓝牙 SPP**，可直接获取/记录总线数据与诊断引脚电压。

![Arctic603 V1.0 一体式诊断棒 3D 渲染](docs/images/Arctic603_V1.0_Stick_3D_top.png)

| 等轴测 | 背面 |
|---|---|
| ![iso](docs/images/Arctic603_V1.0_Stick_3D_iso.png) | ![bottom](docs/images/Arctic603_V1.0_Stick_3D_bottom.png) |

> **V1.0-Stick 一体式诊断棒**：105×45mm 长条 2 层板，左端直接焊 SAE J1962 90° 弯插 16pin **公头**（4.0mm 间距 / 8.6mm 排距，外壳 37.6×17.8mm，外伸 16mm），像 RLink 32S34 一样整板即插即用。3D 图中 OBD 公头用简化黑色外壳块示意（`lib/3d/OBD_Male_RA_16P.wrl`）；JDY-31、ESP32-C3 开发板为插装模块，未带 3D 模型，显示为空位/焊盘。

---

## 主要特性

- **四协议（双 CAN + RS-485 + K 线）**
  - CAN1：J1939 / ISO 15765-4（250 kbps），OBD 16pin 6/14 脚
  - CAN2：CANEX 扩展 CAN，OBD 16pin 3/11 脚（波特率待样车报文确认）
  - J1708 / J1587：SN65HVD1782，9600 bps，OBD 16pin 1/8 脚
  - K-line：L9637D，BOSCH KW1281（4800 / 9600 bps），OBD 16pin 7 脚
- **连接方式**
  - **WiFi 远程回传**：ESP32-C3 SuperMini（U9，2×8 排母）自动连接现场 WiFi，将采集数据实时转发到远端（MQTT/TLS 或 TCP，协议见固件规划）
  - **蓝牙本地**：JDY-31 SPP 透传模块（U6 排座），UART1 460.8 kbps，现场手机/笔记本直连
  - USB Micro-B（USB CDC 备用）、SWD 调试口（J3）、3pin 表笔座（J2）
- **8 路诊断引脚电压监视**：CAN1/CAN2 差分线、J1708±、K 线共 7 路 + 电池电压 1 路，经 100k/33k 与 100k/10k 分压进 MCU ADC（10Hz 健康检查/电平异常报警；不承担位级波形，波形请用表笔座 + 示波器）
- **状态指示**：电源 / CAN1 / CAN2 / 蓝牙 4 路 LED，1 个故障注入/教学按键
- **OBD-II 16pin 公头直插（SAE J1962，一体式）**：**板边直接焊 90° 弯插公头**，插车上 OBD 母座即用；拖拉机 9pin Deutsch 或鳄鱼夹通过转接线接入（见 BOM 映射）。公头外壳 37.6×17.8mm、16 针 4.0mm 间距 / 8.6mm 排距、**Ø2.0mm 通孔**（适配 1.5mm 宽扁针）

## 硬件规格

| 项 | 规格 |
|---|---|
| MCU | STM32F105RCT6（LQFP64，256KB Flash / 64KB RAM，双 bxCAN） |
| 电源输入 | 12V / 24V 通用：F1 自恢复保险丝 → SMBJ33A TVS → SS36 防反接 |
| 5V Buck | **TPS54360DDAR**（60V / 3.5A，600 kHz，SO-8-EP PowerPAD）配 B560C 续流、10µH/3A 电感、22µF/63V 输入电容、UVLO/RT/COMP 外围 |
| 3V3 LDO | AMS1117-3.3 |
| 板卡尺寸 | **105 × 45 mm**（长条一体式诊断棒，总长约 121mm 含公头外伸 16mm），2 层板，双面 GND 铺铜；无安装孔（外壳/热缩管封装） |
| 诊断口 | **OBD-II 16pin 90° 弯插公头**（自建符号/封装 `OBD_Male_RA_16P`，THT 4.0mm×8.6mm，2.0mm 钻孔 / 2.6mm 焊盘） |
| 其他接口 | J2 3pin 表笔座、J3 4pin SWD、J4 USB Micro-B、U6 6pin 蓝牙排座、U9 2×8 WiFi 排座 |

### OBD-II 16pin 针脚定义

| Pin | Arctic603 网络 | 说明 | 对应 9pin Deutsch |
|---|---|---|---|
| 1 | J1708_P | J1708+ / J1587 | F |
| 2 | NC | J1850 PWM+ 预留 | — |
| 3 | CANEX_CANH | 扩展 CAN_H | H |
| 4 / 5 | GND | 车身地 / 信号地 | A |
| 6 / 14 | J1939_CANH / L | CAN1（J1939/ISO15765） | C / D |
| 7 | KLINE | ISO9141 / KW1281 K 线 | — |
| 8 | J1708_N | J1708− | G |
| 9 / 10 / 15 | NC | 预留 / J1850− / L 线 | — |
| 11 | CANEX_CANL | 扩展 CAN_L | J |
| 12 / 13 | PROBE_CH1 / CH2 | 表笔测量通道 | — |
| 16 | VBAT_RAW | 常电 +12/24V | B |

### MCU 主要引脚分配

| 功能 | 引脚 | 备注 |
|---|---|---|
| CAN1 | PB8/PB9（重映射） | TJA1051T/3（U2） |
| CAN2 / CANEX | PB12/PB13 | TJA1051T/3（U3） |
| J1708 | USART3 PB10/PB11 + PC4 DE | SN65HVD1782（U4） |
| K-line | UART4 PC10/PC11 | L9637D（U5） |
| 蓝牙 | USART1 PA9/PA10 | JDY-31（U6） |
| WiFi | USART2 PA2/PA3 + PB14 ESP_READY | ESP32-C3 SuperMini（U9） |
| USB | PA11/PA12 | J4 |
| SWD | PA13/PA14 | J3 |
| ADC 监视 | PA0、PA4~PA7、PB0/PB1、PC2 | 电池 + 7 路总线引脚 |
| LED / 按键 | PB4~PB7、PC3 / PC5 | 4 路低电平点亮 LED + SW1 |
| 表笔 | PC0 / PC1 | J2 |

> 完整 BOM（含嘉立创参考料号）、9pin 转接线、上料/焊接顺序见 [BOM.md](BOM.md)。

## 转接线整备包（HARNESS-1.0）

板子 J1 是 **16 针公头**，所以任何要插到板子上的线，末端都必须是 **16P 母座**。四根线：

| 线 | 作用 | 必要性 |
|---|---|---|
| **A** 台架取电线 | 鳄鱼夹 + 3A 慢熔保险丝 → 16P 母座，只接 **16 / 4 / 5** | **必备** |
| **B** 9 针 Deutsch | 9P 母头 → 16P 母座，拖拉机 J1939 主用 | **必备** |
| **C** 120Ω 终端棒 | 16P 母座 + 120Ω 跨 pin 6/14，台架单 ECU 时用 | 选备 |
| **D** 6 针 Deutsch | 老车 J1587/J1708（**不带电**，需配 A 供电） | 选备 |

**9P ↔ 16P 映射**（SAE J1939-13，字母跳过 I）：

| 9P | 功能 | 16P | 9P | 功能 | 16P |
|---|---|---|---|---|---|
| A | 电瓶地 | **4 + 5** | F | J1708 + | **1** |
| B | 电瓶 + | **16** | G | J1708 − | **8** |
| C | CAN_H | **6** | H | 第二路 CAN 高 | **3** |
| D | CAN_L | **14** | J | 第二路 CAN 低 | **11** |
| E | 屏蔽 | 单端接 | | | |

> ⚠️ **R1 / R2 上车前改 0Ω 或不贴。** 车总线已有 2×120Ω，板子再并一个变 40Ω 会丢帧；台架单 ECU 时用外部终端棒。
> ⚠️ **pin 4 和 pin 5 两个地都要接**，只接一个会抬高整板地电位，ADC 采样会飘。
> ⚠️ **J1 买 Type B（24V 版），不要买 Type A。** SAE J1962 的 Type A（12V）与 Type B（24V，蓝色标识）防呆键位不同，Type A 公头插不进 Type B 母座；Type B 公头两种都能插。转接线的 16P 母座也要选同一 Type。

完整接线图（可 A4 打印）：[`docs/harness/Arctic603_转接线整备图.html`](docs/harness/Arctic603_转接线整备图.html)　｜　文字版：[`docs/ADAPTER_HARNESS.md`](docs/ADAPTER_HARNESS.md)

## 目录结构

```
.
├── BOM.md                     # 物料清单、引脚映射、采购/焊接说明
├── LICENSE                    # Apache-2.0
├── docs/
│   ├── ADAPTER_HARNESS.md     # 转接线整备包（文字版，含针脚映射/检查流程/排查表）
│   ├── drc_report.json        # 最新 KiCad DRC（--severity-all）
│   ├── harness/               # 转接线接线图（A4 可打印 HTML）
│   └── images/                # V1.0 3D 渲染图
├── lib/                       # 自建 KiCad 库（Arctic603）
│   ├── Arctic603.kicad_sym
│   ├── Arctic603.pretty/
│   │   ├── OBD_Male_RA_16P.kicad_mod     # OBD-II 16P 90° 弯插公头（4.0mm/8.6mm）
│   │   ├── ESP32-C3_SuperMini_Socket.kicad_mod
│   │   └── MountingHole_3.2mm.kicad_mod
│   └── 3d/OBD_Male_RA_16P.wrl            # 公头简化 3D 外壳（37.6×17.8mm）
└── pcb/                       # KiCad 10 工程
    ├── Arctic603.kicad_pro
    ├── Arctic603.kicad_sch
    ├── Arctic603.kicad_pcb
    ├── fp-lib-table / sym-lib-table   # 使用 ${KIPRJMOD}/../lib 相对路径
```

## 打开与制板

1. **KiCad 10.0+** 打开 `pcb/Arctic603.kicad_pro`（工程库表已使用相对路径，克隆后可直接打开）。
2. 最新 DRC（`kicad-cli pcb drc --severity-all`）：**0 errors / 0 unconnected**；仅剩 1 条 `lib_footprint_mismatch`（U9 自定义封装库校验提示，几何与板上完全一致，不影响制板），见 `docs/drc_report.json`。
3. 布线（V1.0-Stick）：866 条走线 + 146 过孔（2 层，双面 GND 铺铜 0.2mm 间隙/0.2mm 最小线宽、全连接；ESP32 天线区 76–88 / 11.7–24.3mm 双层禁铜；U1 的 5 个 GND 引脚在自动布线前已预置扇出过孔）。
4. **插件器件**：J1 OBD 公头（16 脚 Ø2.0mm 孔）、U6 6pin 排母、U9 2×8 排母、J2、J3 手焊；**U7（TPS54360）底部 PowerPAD 散热焊盘建议交 SMT 或热风/加热台焊接**，焊盘含热过孔阵列。
5. **J1 公头采购/验证**：参考 ATTEND 226A-1202、TXGA FOBD26-M16BK2K-000、ANTENK 4mm 弯插公头等（4.0mm 间距、排距 8.6mm、外壳 37.6×17.8mm）。**若实物带定位柱，请按规格书补 2 个 NPTH 定位孔**（当前封装只有 16 个引脚焊盘）。
6. 电源适用范围：**12V 与 24V 系统通用**。24V 场景关键是 D1=SMBJ33A + C6 63V 耐压，切勿替换回 50V 电容或更高钳位 TVS。

## 固件 / 上位机规划

- 固件（Rust，`embassy-stm32`）：`vci-core`（协议无 `std`）、`vci-fw`（STM32F105RC）、`vci-host`（egui 上位机）——**尚未提交到本仓库**。
- ESP32-C3：STA 连家里 WiFi → 配网页面/Flash 保存 SSID+密码+服务器 → MQTT/TLS（或 TCP）实时回传采集帧；兼容现场蓝牙 JDY-31 SPP。
- 待确认：CANEX 协议帧格式 / 波特率（需要实车或平台抓取样例）。

## 已知事项 / TODO

- [ ] U1.12 `GNDA` 与 `NRST` 目前为单节点网络（V0 调试可飞线/后续版本补 0Ω 接地与 10k+100nF 复位电路）
- [ ] CANEX 协议解析（待样报文）
- [ ] STM32 Rust 固件与上位机
- [ ] 24V 整车抛负载实测验证
- 历史：V1.0 已由 TPS54302（28V 上限）升级为 TPS54360（60V），并修复了早期原理图自动连线造成的 KLINE/VBAT_PROT、LED 指示等短接问题。
- 历史：**V1.0-Stick 布局改版**——原 80×88mm 方形板（J1 为 2.54mm 排针母座 + 4×M3 孔，见 git 历史）改为 105×45mm 一体式长条板：J1 换成真实 4.0mm/8.6mm 弯插公头（含简化 3D 外壳）、移除安装孔、去耦/晶振/指示灯/收发器/分压阵列全部重新布局、双层重布 866 线 146 孔、DRC 0 错误 0 未连接。原理图网络与 V1.0 一致（仅 J1 符号/封装更名 `OBD_Male_RA_16P`）。

## License

[Apache License 2.0](LICENSE)
