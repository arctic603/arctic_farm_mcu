//! 上行事件：`Session::feed` 的输出。
//!
//! 每个变体对应 `HOST_PROTOCOL.md` §3 的一种上行消息，
//! 加上链路自身的诊断（`Link` / `DecodeErr`）。

use vci_core::can::CanFrame;
use vci_core::j1939::IdInfo;
use vci_core::link::{self, Ack};

/// 一次 `feed` 产生的一条事件。
#[derive(Debug, Clone)]
pub enum Event {
    /// link 层健康快照（每收到一帧有效帧都带一次增量）。
    Link(LinkStats),
    /// STATUS 心跳（每秒一帧，或 PING 立即回应）。
    Status(link::Status),
    /// 原始 CAN 帧（J1939 解析前的样子，报文页原始视图用）。
    CanFrame {
        /// 0 = CAN1（J1939 口），1 = CAN2。
        bus: u8,
        /// 帧内容。
        frame: CanFrame,
    },
    /// J1939 已解析视图（单帧 PGN 或 TP 重组完成的载荷）。
    J1939 {
        /// 拆好的 29 位标识符字段。
        id: IdInfo,
        /// PGN 显示名（查 [`crate::pgn_db`] 的结果，未知名为 `None`）。
        pgn_name: Option<&'static str>,
        /// 载荷。单帧 = 最多 8 字节；TP 完成 = 全量。
        data: Vec<u8>,
    },
    /// TP 长报文进度（会话中途，UI 显示重组进度条）。
    J1939TpProgress {
        /// 被传输的 PGN。
        pgn: u32,
        /// 发送方源地址。
        sa: u8,
        /// 已收 / 期望。
        received: usize,
        expected: usize,
    },
    /// ISO-TP 重组完成的报文（UDS 应答）。
    ///
    /// 只对 CAN1 上 11 位标准帧、ID 落在 `0x7E0..=0x7EF` 或 `0x7DF`
    /// 的帧做 ISO-TP 解析（见 `vci_core::isotp::is_obd_id`）。
    IsoTp {
        /// 响应 CAN ID（如 `0x7E8`）。
        id: u32,
        /// 完整载荷（UDS 报文）。
        data: Vec<u8>,
    },
    /// ISO-TP 多帧重组进度（收到首帧 / 续帧时）。
    IsoTpProgress {
        /// 响应 CAN ID。
        id: u32,
        /// 已收 / 期望。
        received: usize,
        expected: usize,
    },
    /// ISO-TP 流控帧（本机作为发送方时，接收方对首帧的 FC）。
    ///
    /// 只在 CAN1 上 11 位标准帧、ID 落在 OBD 范围时产生。
    /// 多数时候是 ECU 对我们多帧请求的应答（`0x7E8` → CTS/WAIT/OVERFLOW）。
    IsoTpFlow {
        /// 帧 CAN ID（如 `0x7E8`）。
        id: u32,
        /// 流状态：0 = CTS / 1 = WAIT / 2 = OVERFLOW（见 `vci_core::isotp::fs`）。
        flow: u8,
        /// 块大小 BS（0 = 不限）。
        block: u8,
        /// 最小间隔 STmin（原始字节，换算见 `vci_core::isotp::st_min_ms`）。
        st_min: u8,
    },
    /// K 线帧。
    Kline {
        /// 总线 flags。
        flags: u8,
        /// 有效字节。
        bytes: Vec<u8>,
    },
    /// ADC 快照，3 路毫伏（顺序固定，见 `vci_core::adc::CHANNELS`）。
    Adc([u16; vci_core::adc::CHANNEL_COUNT]),
    /// 命令回执（已按语义分类）。
    Ack {
        /// 被应答的命令号。
        cmd: u8,
        /// 语义化结果。
        outcome: AckOutcome,
        /// 命令相关的附加信息（成功时：发出的 dlc / 字节数 / sa）。
        detail: u16,
    },
    /// 链路解码异常（CRC 失败 / 失步丢弃）。
    DecodeErr(DecodeDiag),
}

/// link 层健康统计。
///
/// 计数都是**本会话累计**，且做了 u16 回绕防护（发增量语义由调用方选择）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinkStats {
    /// 收到的有效 link 帧总数。
    pub good_frames: u64,
    /// CRC 校验失败次数。
    pub crc_errors: u64,
    /// SLIP 层错误（溢出 / 失步后丢弃）次数。
    pub slip_errors: u64,
    /// 按上一帧 seq 估算的丢失帧数（u16 回绕已处理）。
    pub seq_gap: u64,
    /// 最后一个有效帧的 seq（`None` = 还没收到过帧）。
    pub last_seq: Option<u16>,
}

/// 解码异常的诊断信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeDiag {
    /// SLIP 解出一帧，但 link 校验失败（MAGIC/VERSION/CRC 任一不过）。
    /// 携带解出来的候选帧长度——现场排查"是不是版本不匹配"有用。
    BadFrame { len: usize },
    /// SLIP 溢出：一帧超过 [`vci_core::slip::MAX_FRAME`]，丢弃到下个 END。
    SlipOverflow,
}

/// ACK 的语义化结果（`HOST_PROTOCOL.md` §3.7 的表翻译成类型）。
///
/// UI 拿到它就已经知道"重试还是报错"，不需要再查结果码表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckOutcome {
    /// 成功：命令确实进了发送邮箱 / 写进了总线。
    Ok,
    /// 暂时做不了（邮箱满 / 通道满）。**可重试**。
    /// 携带建议的退避毫秒数（固件无此字段，bridge 按协议建议值 50ms 给）。
    Busy {
        /// 建议退避毫秒。
        retry_after_ms: u16,
    },
    /// 参数非法。**不要重试**——按设计非法命令根本不该上线，
    /// 看到它 = APP 与固件版本不一致，提示升级固件。
    BadArg,
    /// 当前固件未实现该命令。禁用对应功能入口。
    NotSupported,
    /// 总线 bus-off。提示检查接线 / 波特率，等恢复。
    BusOff,
}

impl AckOutcome {
    /// 从固件的原始 ACK 分类。
    pub fn from_ack(ack: &Ack) -> Self {
        match ack.status {
            link::ack::OK => AckOutcome::Ok,
            link::ack::BUSY => AckOutcome::Busy { retry_after_ms: 50 },
            link::ack::BAD_ARG => AckOutcome::BadArg,
            link::ack::NOT_SUPPORTED => AckOutcome::NotSupported,
            link::ack::BUS_OFF => AckOutcome::BusOff,
            // 未知结果码：按最保守的"不可重试"处理，
            // 宁可让用户看到一个怪错误，也不要自动重发不明结果。
            _ => AckOutcome::NotSupported,
        }
    }
}
