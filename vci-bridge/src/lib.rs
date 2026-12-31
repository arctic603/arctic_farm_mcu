//! `vci-bridge`：Arctic603 上位机会话层。
//!
//! 定位：夹在「字节流」（BLE 通知 / 串口 / 回放文件）和「UI 事件」之间。
//!
//! ```text
//! 字节流 ──feed()──► Session ──► Vec<Event>   （数据面：只出事件，不碰 IO）
//! UI 动作 ──build_command()──► Vec<u8>        （控制面：只出字节，不碰 IO）
//! ```
//!
//! ## 设计约束（对应 docs/APP_ARCHITECTURE.md §2.2）
//!
//! 1. **同步纯函数推进**：不建线程、不开 channel、不碰 IO。
//!    谁调用谁驱动（Dart 的 BLE 回调、桌面的读循环、测试的回放循环）。
//! 2. **帧边界只在这里**：BLE 一次通知可能是一帧的碎片、也可能是好几帧，
//!    调用方喂多少都行，`feed` 内部是逐字节的 SLIP 状态机。
//! 3. **非法命令在构造层拦死**：波特率白名单、`sa > 253`、K 线长度，
//!    全部用类型和校验挡在上线之前——固件的 `BAD_ARG` 只剩
//!    “固件与 APP 版本不一致”一种含义。

#![forbid(unsafe_code)]

pub mod command;
pub mod event;
pub mod session;
pub mod signals;
pub mod uds;
pub use command::{Bps, BridgeError, Bus, Command, KlineBps, Sa};
pub use event::{AckOutcome, DecodeDiag, Event, LinkStats};
pub use session::Session;

/// J1939 常用 PGN 名字表（只收本项目文档中确认使用过的标准 PGN）。
///
/// 厂商私有 PGN 不进这张表——显示十六进制即可，
/// 硬编码猜名字只会误导现场排查（立场与 `vci-core::j1939` 一致）。
/// 数值与 `docs/J1939_PROTOCOL.md` 及 `HOST_PROTOCOL.md` §5 逐一核对过。
pub mod pgn_db {
    /// PGN → 显示名。未知返回 `None`，调用方显示十六进制。
    pub fn name(pgn: u32) -> Option<&'static str> {
        Some(match pgn {
            // 诊断协议骨架（请求 / 清码 / 应答）
            0x00_E800 => "ACK 应答",           // 59392
            0x00_EA00 => "请求",               // 59904（清码是请求 65235 / 65228）
            0x00_EB00 => "TP.DT",              // 60160
            0x00_EC00 => "TP.CM",              // 60416
            0x00_EE00 => "地址声明",            // 60928
            0x00_E300 => "DM7 指令测试",        // 58112
            // 农机/发动机常用遥测
            0x00_F004 => "EEC1 转速",          // 61444
            0x00_FEF2 => "LFE1 燃油",          // 65266
            // 故障码
            0x00_FECA => "DM1 活动故障",        // 65226
            0x00_FECB => "DM2 历史故障",        // 65227
            0x00_FECC => "DM3 清历史故障",      // 65228
            0x00_FED3 => "DM11 清当前故障",     // 65235
            // 温度 / 车速
            0x00_FEEE => "ET1 发动机温度",      // 65262
            0x00_FEF1 => "CCVS1 车速",         // 65265
            _ => return None,
        })
    }
}
