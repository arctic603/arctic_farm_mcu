# ESP32-C3（U9）烧录与 PC 连接路径

> 来源：2026-12-31 与硬件侧确认的接线表与步骤。
> 板坐标原点左上，X 右 / Y 下，单位 mm。

---

## 一、USB-TTL 接线（飞线）

| USB-TTL 模块 | 焊到板子这里 | 坐标 | 备注 |
|---|---|---|---|
| GND | J5.3（1.4×1.4 mm 大焊盘） | (67.6, 13.8) | 最好焊，必须共地 |
| TXD | U9.11 / `ESP_RX` | (83.2, 21.25) | 下排半孔，1.5 mm 间距 |
| RXD | U9.12 / `ESP_TX` | (84.7, 21.25) | 紧挨 RX 右边 |
| GND（镊子短接用） | R34.2 / `ESP_IO9` | (75.588, 6.0) | 0805 大焊盘，拉低 = 进下载模式 |
| 可选：EN 复位 | R33.2 / `ESP_EN` | (71.412, 6.0) | 0805 大焊盘，拉低再松开 = 复位 |

### 三条铁律

1. **TTL 必须选 3.3V 电平**（淘宝搜「CH340C 3.3V USB-TTL 模块」约 ¥8，带 3.3V/5V 跳线的拨到 3.3V）。
   千万别把 5V TX 接到 `ESP_RX`，会烧模组。
2. **TTL 的 3.3V 输出不要接板子！** ESP32 由板子自己的 +3V3 供电，必须从 OBD 插 12/24V 主电才能上电
   （Type-C 不给系统供电）。TTL 只接 GND / TX / RX。
3. **烧 ESP 时按住板上的 SW2 复位键**，让 STM32 保持复位：`/ESP_RX` `/ESP_TX` 同时连着
   STM32 的 PA2/PA3，不按住两个芯片会抢串口。

---

## 二、烧录步骤

```text
1. 装 esptool：py -3 -m pip install esptool

2. 进下载模式（乐鑫 datasheet v1.7 Table 4-3：Joint Download Boot = GPIO9=0）：
   - 板子先通 OBD 主电；
   - 用镊子把 R34.2（或 U9.8）对 GND 短接保持低电平，
     然后短按一下 SW2 松开、或直接断一下主电再上电；
   - 松开 IO9，ESP32 就停在 UART 下载模式。

3. 测通：
   esptool.py --port COMx --before no_reset --after no_reset flash_id
   能读出 flash ID（非 0）就说明接线、电平、下载模式全对。

4. 正式烧录（ESP32-C3 起始地址是 0x0，不是老 ESP32 的 0x1000）：
   esptool.py --port COMx --baud 460800 --before no_reset --after no_reset \
       write_flash -z 0x0 firmware.bin

5. 烧完断主电再上电，ESP32 恢复正常 SPI 启动（R34 已把 GPIO9 上拉）。
```

`--before no_reset` 是因为 GPIO8 被拉低，让 esptool 自动复位时序更稳，手动进模式最可靠。

### 一个易错点（纠正）

- **R35 把 GPIO8 下拉**，作用是**关掉 UART0 的 ROM 启动日志打印**，**不是**下载模式开关。
- 真正决定进不进下载的是 **GPIO9（R34 那一脚）**。别去拉 IO8，拉了没用。

---

## 三、和软件侧的口径对齐（重要）

**USART2（PA2/PA3，921600）是 STM32 ↔ ESP32 的内部串口，不是 PC 口。**

PC 连板子的正确路径是 **Type-C → U10 ADuM4160 → STM32 USB（PA11/PA12）**，应枚举成一个
USB 虚拟串口（CDC/VCP）——但 `vci-fw` 目前**没有实现 USB CDC**（PA11/PA12 只给 ROM DFU 用）。

所以现在 PC 侧能走的路只有三条：

| 路径 | 状态 | 需要什么 |
|---|---|---|
| Type-C → U10 → PA11/PA12（USB CDC） | ❌ 固件未实现 | `vci-fw` 补 USB 设备栈（embassy-usb + CDC ACM） |
| TCP（ESP32 WiFi 透传） | ⏳ 等 ESP32 固件 | 先按本文档烧 ESP32 |
| USB-TTL 飞线 → USART2（921600） | ✅ 现在可用 | 按第一节接线 |
| 文件回放 | ✅ | 抓好的 `.bin` |

**所以「PC 串口连接」这个功能的定位是：通用 COM 口（921600 8N1），
既能接飞线的 USART2（抓包 / 注入），也能接以后的 USB CDC 虚拟串口。**

`ESP32_PASSTHROUGH (0x20)` 命令的前提是 ESP32 已烧好 WiFi/TCP 固件且 STM32 固件已支持转发；
首次烧 ESP 必须走上面的 UART 飞线（板上 STM32 没接 ESP 的 EN/IO9 控制线，做不到一键远程进下载模式）。

### 一句话顺序

板子到手 → 焊 63 颗（含 U9、U10）→ ST-Link 烧 STM32 跑马灯固件 → USB-TTL 飞线烧 ESP32 的
WiFi/TCP 固件 → TCP 链路才通。

软件侧的 P0 串口和 ESP32 固件可以并行做，互不阻塞。
