# Arctic603 V1.2 — 发布说明

- **发布日期**：2026-12-24
- **Git tag**：`v1.2`
- **板卡**：105.1 × 45.1 mm，2 层，双面 GND 铺铜
- **主控**：STM32F105RC（LQFP-64）+ ESP32-C3-WROOM-02U（WiFi 4 + BLE 5）
- **制板**：嘉立创，1.6mm FR-4，有铅/无铅均可

## 本版要点

1. **USB 隔离改版**：USB 换 ADuM4160BRWZ 全速隔离器（12Mbps），
   新增 `/GND_USB` 隔离铺铜（x = 89.40 起），R31/R32 改接 `/GND_USB`，
   J4 A8/B8 改 no_connect，新增 C16/C17/C18/C19/R36。
2. **DRC 归零**：`12 warning + 28 parity + 1 unconnected` → **0 / 0 / 0**。
   修复 `+5V` 去耦电容孤岛（微移 C9/C10/C13 并重布线）、
   删除 124 条悬空走线/过孔残桩、`U2`/`U3` 封装字段对齐、移除 DNP 死件 `L1`。
3. **ERC 归零到 54 warning / 0 error**：删除 33 组孤立引线标签、13 个错位 no_connect，
   恢复 `U1.16/PA2`、`U1.17/PA3`、`U1.35/PB14` 三条有效连接，
   16 个器件平移至 1.27mm 栅格。
4. **新增文档**：`docs/PROTOCOLS.md`（协议支持矩阵）、`docs/ENCLOSURE.md`（外壳设计）、
   `docs/JLC_SMT_ORDER.md`（嘉立创 SMT 下单）。
5. **新增 3D 打印外壳**：`hardware/enclosure/`，参数化生成，STL 水密（底座 460 面 / 上盖 1996 面）。
6. **新增嘉立创 SMT 包**：74 个贴装位（Top 69 / Bottom 5）。

## 交付物

| 文件 | 说明 |
|---|---|
| `Arctic603_V1.2_fab.zip` | Gerber（11 层）+ 钻孔（PTH/NPTH）+ Pos + BOM + 预览图 + DRC/ERC 报告 |
| `Arctic603_V1.2_jlcpcb_smt.zip` | 嘉立创上传包（Gerber + 钻孔 + BOM + CPL + 下单说明） |
| `jlc/Arctic603_BOM_V1.2.csv` | 嘉立创 BOM |
| `jlc/Arctic603_CPL_V1.2.csv` | 贴片坐标 |
| `source/Arctic603_V1.2_source.zip` | 源码归档（与 tag `v1.2` 一致） |

校验：见同目录 `SHA256SUMS.txt`。

## 投板前必查

- [ ] **BOM 补料号**：`jlc/Arctic603_BOM_V1.2.csv` 里只有 8 行带嘉立创料号，
      其余需在立创商城逐个补全，空料号会导致匹配失败。清单见 `docs/JLC_SMT_ORDER.md`。
- [ ] **J1 公头定位柱**：若实物带定位柱，需按规格书补 2 个 NPTH 定位孔
      （当前封装只有 16 个引脚焊盘）。
- [ ] **U7 PowerPAD**：底部散热焊盘建议交 SMT 或热风/加热台焊接。
- [ ] **Y2（32.768kHz）**：两脚悬空，RTC 不可用 → **DNP 不贴**。
- [ ] **U9 天线**：WROOM-02U 是 U.FL 外置天线版本，需另配 2.4GHz 天线 + 同轴线。
- [ ] **24V 场景**：D1=SMBJ33A + C6 63V 耐压，勿替换回 50V 电容或更高钳位 TVS。

## 已知问题（不阻断投板）

| 编号 | 问题 | 影响 | 建议 |
|---|---|---|---|
| 1 | `U1.7` NRST 无复位电路（仅内部弱上拉） | 24V 农机 EMC 环境下可能受扰 | V1.3 补 10k + 100nF，并把 NRST 引到 J5 |
| 2 | `U5`（L9637D）pin2 `LO` / pin8 `LI` 悬空 | K 线发送可能异常 | 对照 datasheet 确认是否保留脚 |
| 3 | USB 无 ESD 保护器件 | 现场插拔有风险 | V1.3 加 `USBLC6-2SC6` 一类 TVS |
| 4 | `U1.60` BOOT0 直连 GND | 无法进 DFU bootloader | 烧录走 J5 SWD，可接受 |
| 5 | `PROBE_CH1/CH2` 直通 ADC 无保护 | 表笔误碰 24V 会打穿 MCU | 仅限 0~3.3V 测量 |
| 6 | CANEX 波特率未定 | 需实车或平台抓样例 | 待确认 |

## 固件状态

本版本**只包含硬件**。固件（Rust + `embassy-stm32`：`vci-core` / `vci-fw` / `vci-host`）
尚未提交本仓库，因此 J1939 传输层、UDS、KWP2000、J1587 解析均需自行实现。

## 协议支持

能收发：J1939 / ISO 15765-4 CAN（250k）、CANEX（波特率待定）、J1708/J1587（9600）、
K 线 KW1281（4800/9600）、USB CDC（12M）、WiFi 4、BLE 5。

不能收发：J1850 PWM/VPW、LIN、CAN FD、USB 高速 480M。

详见 `docs/PROTOCOLS.md`。