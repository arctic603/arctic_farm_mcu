//! # vci-core
//!
//! Arctic603 V1.3 采集板的**协议核心**，与硬件平台无关，`no_std`，零外部依赖。
//!
//! 这一层只做两件事：
//!
//! 1. **总线侧**：把 CAN / J1708 / K 线的原始字节还原成有意义的帧
//!    （[`can`]、[`j1939`]、[`j1708`]、[`kline`]）。
//! 2. **链路侧**：把帧打包成 MCU → ESP32 → 上位机的字节流
//!    （[`slip`] 成帧 + [`link`] 应用帧 + CRC）。
//!
//! 之所以单独拆一个 crate：协议逻辑必须在 PC 上能跑单元测试。
//! 嵌入式固件里改一行解析代码就去板子上验一次，代价太高。
//!
//! ## 数据流
//!
//! ```text
//! CAN1/CAN2 ─► can::CanFrame ─┐
//! J1708      ─► j1708 帧      ├─► link::build ─► slip::encode ─► USART2 ─► ESP32
//! K 线       ─► kline 帧      │                                        │
//! ADC        ─► adc 快照      ┘                                   (WiFi / BLE)
//!                                                                     ▼
//!                                                            vci-host 解码
//! ```
//!
//! ## 与板子的对应关系
//!
//! 所有引脚、分压比、波特率都取自 `docs/PROTOCOLS.md` 与 `README.md`，
//! 改动硬件时请同步改这里，并跑 `cargo test -p vci-core`。

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod adc;
pub mod can;
pub mod j1708;
pub mod j1939;
pub mod kline;
pub mod link;
pub mod slip;

/// 与 `Cargo.toml` 里的版本保持一致，用于链路握手的固件自报。
pub const VERSION: &str = "0.1.0";

/// 板卡标识。
///
/// 目前**没有**编进任何上行帧——[`link::Status`] 的 27 字节里没有板卡名字段，
/// 上位机区分设备靠的是串口号 / 各台设备自己的配置。
/// 留这个常量是为了以后加"设备信息"帧（`link::msg` 里还没分配）时直接用。
pub const BOARD_NAME: &str = "Arctic603-V1.3";

/// MCU 型号，仅用于自报。
pub const MCU_NAME: &str = "STM32F105RCT6";