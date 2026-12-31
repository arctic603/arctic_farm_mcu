//! MCU ↔ ESP32 ↔ 上位机的应用层帧格式。
//!
//! 这一层跑在 SLIP 之上，负责"这帧是什么、多长、有没有坏"。
//! 设计目标只有三个：**定长头好解析**、**CRC 能挡住误码**、**加字段不破坏旧固件**。
//!
//! ## 帧布局（小端）
//!
//! ```text
//! 偏移  长度  字段
//! 0     1     MAGIC = 0xA5          魔数，用于失步后快速重新对齐
//! 1     1     VERSION = 0x01        帧格式版本
//! 2     1     msg_type              见 [`msg`]
//! 3     1     flags                 见 [`flags`]（含义随 msg_type 变化）
//! 4     2     seq                   u16，发送方自增，用于丢帧统计
//! 6     2     payload_len           u16，0..=512
//! 8     N     payload
//! 8+N   2     CRC16-CCITT           覆盖 [0 .. 8+N]
//! ```
//!
//! 接收端先找 `0xA5`，再校验 `VERSION`、`payload_len` 上限和 CRC。
//! 三步都过才算一帧，任何一步失败就把窗口右移 1 字节继续找。

/// 帧头魔数。
pub const MAGIC: u8 = 0xA5;
/// 当前帧格式版本。
pub const VERSION: u8 = 0x01;
/// 帧头长度（不含魔数之后的 CRC）。
pub const HEADER_LEN: usize = 8;
/// 载荷上限。CAN 帧只要 15 字节，留 512 是为了以后塞 J1939 长报文。
pub const MAX_PAYLOAD: usize = 512;
/// 整帧最大长度 = 帧头 + 载荷 + CRC。
pub const MAX_FRAME: usize = HEADER_LEN + MAX_PAYLOAD + 2;

/// 消息类型。
pub mod msg {
    /// CAN 帧（CAN1 或 CAN2），载荷见 [`crate::can`]。
    ///
    /// 这是**主通路**：UDS（ISO 15765-4）和 J1939 都走它，固件只做裸帧转发，
    /// ISO-TP 多帧重组 / J1939 TP 重组都由上位机负责。
    pub const CAN_FRAME: u8 = 0x01;
    /// K 线 / KW1281 帧，载荷：`flags(1) | len(1) | bytes(len)`。
    ///
    /// ⚠️ V1.4 上 K 线的收发器 U5（L9637D）是 DNP，当前没有物理通路，
    /// 但协议位保留。
    pub const KLINE_FRAME: u8 = 0x03;
    /// ADC 快照，载荷：[`crate::adc::CHANNEL_COUNT`] × u16（毫伏，小端）。
    ///
    /// ⚠️ V1.4 上是 **3 路**（电池电压 + 两路表笔），不是早期版本的 10 路。
    pub const ADC_SNAPSHOT: u8 = 0x04;
    /// 运行状态 / 心跳，载荷是 [`Status`]。
    pub const STATUS: u8 = 0x05;
    /// 下行命令（ESP32 → MCU），载荷见 [`cmd`]。
    pub const COMMAND: u8 = 0x10;
    /// 命令应答（MCU → ESP32 → 上位机），载荷是 [`Ack`]。
    ///
    /// 跟 [`STATUS`] 分开是因为语义不同：STATUS 是周期性心跳，
    /// ACK 是对某一条具体命令的回执，上位机要靠它做"发没发出去"的判断。
    pub const CMD_ACK: u8 = 0x11;
}

/// 下行命令编号（`msg_type == COMMAND` 时的载荷首字节）。
pub mod cmd {
    /// 心跳探测，载荷空。回应一帧 [`super::msg::STATUS`]。
    pub const PING: u8 = 0x01;
    /// 设置 CAN1 波特率，载荷：u32 小端，单位 bps。
    ///
    /// CAN1 是 J1939 / UDS 口，这是日常最常用的命令。
    pub const SET_CAN1_BITRATE: u8 = 0x02;
    /// 设置 CAN2 波特率，载荷：u32 小端，单位 bps。
    pub const SET_CAN2_BITRATE: u8 = 0x03;
    /// 设置 K 线波特率，载荷：u32 小端。
    pub const SET_KLINE_BAUD: u8 = 0x04;
    /// 设置 ADC 采样周期，载荷：u16 小端，单位毫秒。
    pub const SET_ADC_PERIOD_MS: u8 = 0x06;
    /// 软件复位，载荷空。
    pub const RESET: u8 = 0x07;
    /// 透传给 ESP32（不改 MCU 状态），载荷：u8 通道 + 数据。
    pub const ESP32_PASSTHROUGH: u8 = 0x20;

    // ---- 发送类命令（0x11 起） ----
    //
    // 这三条是"让 MCU 往车上发东西"，跟上面 8 条配置命令性质不同：
    // 配置命令改的是本板状态，发送命令改的是总线上的数据，
    // 所以每一条都必须回一帧 [`super::msg::CMD_ACK`]，上位机才能确认。

    /// 发送一帧 CAN，载荷布局与上行 [`super::msg::CAN_FRAME`] 完全一致
    /// （`bus_id | flags | dlc | id | data`），见 [`crate::can::CanFrame`]。
    ///
    /// UDS 的请求（物理寻址 0x7DF / 功能寻址 0x7E0）与 J1939 的主动发帧都走这条。
    pub const TX_CAN_FRAME: u8 = 0x11;
    /// 发送一帧 K 线 / KW1281，载荷：`len(1) | bytes(len)`。
    pub const TX_KLINE: u8 = 0x13;
    /// J1939 地址声明（PGN 60928 / 0x00EE00），载荷：`sa(1) | name(8, u64 小端)`。
    ///
    /// ⚠️ 是 60928 不是 65227。65227 是 DM2（历史故障码），
    /// 地址声明用的是 PF=238 的 PDU1 报文，且 DA 固定填 255。
    ///
    /// J1939 规定主动发报文前必须先声明源地址，否则 ECU 不响应。
    /// MCU 会在声明后把结果通过 [`super::msg::CMD_ACK`] 回报，
    /// `detail` 字段是声明用的源地址。
    pub const J1939_CLAIM_ADDRESS: u8 = 0x14;
}

/// 命令应答码（[`msg::CMD_ACK`] 载荷的第 2 字节）。
pub mod ack {
    /// 执行成功。
    pub const OK: u8 = 0x00;
    /// 暂时做不了：发送邮箱满 / 通道满 / 正在发送。
    pub const BUSY: u8 = 0x01;
    /// 参数长度不对或取值非法（波特率不在白名单、dlc > 8 等）。
    pub const BAD_ARG: u8 = 0x02;
    /// 该命令在当前固件里没实现。
    pub const NOT_SUPPORTED: u8 = 0x03;
    /// 总线处于 bus-off，发不出去。
    pub const BUS_OFF: u8 = 0x04;
}

/// 帧头 `flags` 位定义（`CAN_FRAME` 用）。
pub mod flags {
    /// 扩展帧（29 位）。
    pub const CAN_EXTENDED: u8 = 0x01;
    /// 远程帧。
    pub const CAN_RTR: u8 = 0x02;
    /// 该帧在总线上被判定为错误帧。
    pub const BUS_ERROR: u8 = 0x80;
}

/// K 线帧的 `flags` 位定义（[`msg::KLINE_FRAME`] 用）。
pub mod bus_flags {
    /// 校验通过。
    pub const CHECKSUM_OK: u8 = 0x01;
    /// 校验失败（帧仍上报，便于现场排查）。
    pub const CHECKSUM_BAD: u8 = 0x02;
    /// 帧长超限或组装被中断。
    pub const TRUNCATED: u8 = 0x04;
}

/// 解析出来的帧头。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub msg_type: u8,
    pub flags: u8,
    pub seq: u16,
    pub payload_len: u16,
}

/// CRC16-CCITT（poly = 0x1021，init = 0xFFFF，不反射，无最终异或）。
///
/// 选它而不是 CRC-16/MODBUS：多项式更常见，且 `init = 0xFFFF` 能保证
/// 全 0 数据不会产生 0 校验值。
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            if crc & 0x8000 != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// 组一帧。
///
/// 成功返回整帧长度（含帧头与 CRC），失败（载荷超长 / 缓冲区不够）返回 `None`。
pub fn build(msg_type: u8, flags: u8, seq: u16, payload: &[u8], out: &mut [u8]) -> Option<usize> {
    if payload.len() > MAX_PAYLOAD {
        return None;
    }
    let total = HEADER_LEN + payload.len() + 2;
    if out.len() < total {
        return None;
    }

    out[0] = MAGIC;
    out[1] = VERSION;
    out[2] = msg_type;
    out[3] = flags;
    out[4..6].copy_from_slice(&seq.to_le_bytes());
    out[6..8].copy_from_slice(&(payload.len() as u16).to_le_bytes());
    out[8..8 + payload.len()].copy_from_slice(payload);

    let crc = crc16(&out[..HEADER_LEN + payload.len()]);
    out[HEADER_LEN + payload.len()..total].copy_from_slice(&crc.to_le_bytes());

    Some(total)
}

/// 解析一帧（要求 `frame` 已经是一个完整的候选帧，即从 `MAGIC` 开始）。
///
/// 返回帧头与载荷切片。任何一项校验失败返回 `None`。
pub fn parse(frame: &[u8]) -> Option<(Header, &[u8])> {
    if frame.len() < HEADER_LEN + 2 {
        return None;
    }
    if frame[0] != MAGIC || frame[1] != VERSION {
        return None;
    }

    let msg_type = frame[2];
    let flags = frame[3];
    let seq = u16::from_le_bytes([frame[4], frame[5]]);
    let payload_len = u16::from_le_bytes([frame[6], frame[7]]) as usize;

    if payload_len > MAX_PAYLOAD {
        return None;
    }
    let total = HEADER_LEN + payload_len + 2;
    if frame.len() < total {
        return None;
    }

    let crc = u16::from_le_bytes([frame[HEADER_LEN + payload_len], frame[HEADER_LEN + payload_len + 1]]);
    if crc != crc16(&frame[..HEADER_LEN + payload_len]) {
        return None;
    }

    Some((
        Header {
            msg_type,
            flags,
            seq,
            payload_len: payload_len as u16,
        },
        &frame[HEADER_LEN..HEADER_LEN + payload_len],
    ))
}

/// 命令应答载荷（[`msg::CMD_ACK`]）。
///
/// 布局（小端）：
///
/// | 偏移 | 长度 | 字段 |
/// |------|------|------|
/// | 0    | 1    | 被应答的命令号（[`cmd`] 里的值） |
/// | 1    | 1    | 结果码，见 [`ack`] |
/// | 2    | 2    | `detail`，含义随命令变 |
///
/// `detail` 的约定：
/// - `TX_CAN_FRAME` / `TX_KLINE`：实际发出的字节数（成功时）；
/// - `J1939_CLAIM_ADDRESS`：声明用的源地址 `sa`；
/// - 其他：0。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ack {
    /// 被应答的命令号。
    pub cmd: u8,
    /// 结果码，见 [`ack`]。
    pub status: u8,
    /// 附加信息，含义见上。
    pub detail: u16,
}

impl Ack {
    /// 载荷长度。
    pub const LEN: usize = 4;

    /// 造一个应答。
    pub const fn new(cmd: u8, status: u8, detail: u16) -> Self {
        Self { cmd, status, detail }
    }

    /// 序列化。
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        if out.len() < Self::LEN {
            return None;
        }
        out[0] = self.cmd;
        out[1] = self.status;
        out[2..4].copy_from_slice(&self.detail.to_le_bytes());
        Some(Self::LEN)
    }

    /// 反序列化。
    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < Self::LEN {
            return None;
        }
        Some(Self {
            cmd: buf[0],
            status: buf[1],
            detail: u16::from_le_bytes([buf[2], buf[3]]),
        })
    }
}

/// 运行状态 / 心跳载荷。
///
/// 上位机靠它判断"链路活着"以及各总线有没有在收数据。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// 上电后的秒数。
    pub uptime_s: u32,
    /// CAN1 收到的帧数（含错误帧）。
    pub can1_rx: u32,
    /// CAN2 收到的帧数。
    pub can2_rx: u32,
    /// K 线收到的帧数。
    pub kline_rx: u32,
    /// 状态位，见 [`status_flags`]。
    pub flags: u8,
    /// SLIP 解码错误累计。
    pub slip_errors: u16,
    /// 上行发送失败累计（通道满）。
    pub tx_drop: u16,
}

/// [`Status::flags`] 位定义。
///
/// 位号不重排：`CAN1_BUS_OFF` / `CAN2_BUS_OFF` 沿用早期版本的值，
/// 避免已烧录的旧固件与新上位机之间出现位义错位。
pub mod status_flags {
    /// CAN1 处于 bus-off。
    pub const CAN1_BUS_OFF: u8 = 0x04;
    /// CAN2 处于 bus-off。
    pub const CAN2_BUS_OFF: u8 = 0x08;
}

impl Status {
    /// 载荷长度（16 字节计数 + 1 字节标志 + 2 字节 SLIP 错误 + 2 字节丢帧 + 2 字节保留）。
    ///
    /// ⚠️ V1.4 起是 23 字节（早期版本是 27 字节布局）。
    /// 上位机必须按新长度解析，否则 `flags` 之后的字段会整体错位。
    pub const LEN: usize = 23;

    /// 序列化到定长缓冲区。
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        if out.len() < Self::LEN {
            return None;
        }
        out[0..4].copy_from_slice(&self.uptime_s.to_le_bytes());
        out[4..8].copy_from_slice(&self.can1_rx.to_le_bytes());
        out[8..12].copy_from_slice(&self.can2_rx.to_le_bytes());
        out[12..16].copy_from_slice(&self.kline_rx.to_le_bytes());
        out[16] = self.flags;
        out[17..19].copy_from_slice(&self.slip_errors.to_le_bytes());
        out[19..21].copy_from_slice(&self.tx_drop.to_le_bytes());
        // 最后 2 字节保留，置 0
        out[21..23].copy_from_slice(&0u16.to_le_bytes());
        Some(Self::LEN)
    }

    /// 从载荷反序列化。
    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < Self::LEN {
            return None;
        }
        Some(Self {
            uptime_s: u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]),
            can1_rx: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
            can2_rx: u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]),
            kline_rx: u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]),
            flags: buf[16],
            slip_errors: u16::from_le_bytes([buf[17], buf[18]]),
            tx_drop: u16::from_le_bytes([buf[19], buf[20]]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known_vector() {
        // CRC-16/CCITT-FALSE("123456789") = 0x29B1
        assert_eq!(crc16(b"123456789"), 0x29B1);
    }

    #[test]
    fn build_parse_roundtrip() {
        let payload = [0xDEu8, 0xAD, 0xBE, 0xEF];
        let mut buf = [0u8; MAX_FRAME];
        let n = build(msg::CAN_FRAME, flags::CAN_EXTENDED, 0x1234, &payload, &mut buf).unwrap();
        assert_eq!(n, HEADER_LEN + 4 + 2);

        let (hdr, body) = parse(&buf[..n]).expect("should parse");
        assert_eq!(hdr.msg_type, msg::CAN_FRAME);
        assert_eq!(hdr.flags, flags::CAN_EXTENDED);
        assert_eq!(hdr.seq, 0x1234);
        assert_eq!(hdr.payload_len, 4);
        assert_eq!(body, &payload);
    }

    #[test]
    fn parse_rejects_bad_magic() {
        let mut buf = [0u8; MAX_FRAME];
        let n = build(msg::STATUS, 0, 0, &[], &mut buf).unwrap();
        buf[0] = 0x00;
        assert!(parse(&buf[..n]).is_none());
    }

    #[test]
    fn parse_rejects_bad_crc() {
        let mut buf = [0u8; MAX_FRAME];
        let n = build(msg::STATUS, 0, 1, &[1, 2, 3], &mut buf).unwrap();
        buf[n - 1] ^= 0xFF;
        assert!(parse(&buf[..n]).is_none());
    }

    #[test]
    fn parse_rejects_truncated() {
        let mut buf = [0u8; MAX_FRAME];
        let n = build(msg::ADC_SNAPSHOT, 0, 1, &[0u8; 6], &mut buf).unwrap();
        assert!(parse(&buf[..n - 1]).is_none());
    }

    #[test]
    fn payload_too_long_is_rejected() {
        let mut buf = [0u8; MAX_FRAME];
        assert!(build(msg::KLINE_FRAME, 0, 0, &[0u8; MAX_PAYLOAD + 1], &mut buf).is_none());
    }

    #[test]
    fn status_roundtrip() {
        let s = Status {
            uptime_s: 1234,
            can1_rx: 99_999,
            can2_rx: 7,
            kline_rx: 3,
            flags: status_flags::CAN1_BUS_OFF,
            slip_errors: 5,
            tx_drop: 6,
        };
        let mut buf = [0u8; Status::LEN];
        let n = s.encode(&mut buf).unwrap();
        assert_eq!(n, Status::LEN);
        assert_eq!(Status::decode(&buf).unwrap(), s);
    }

    /// 锁死 V1.4 的 23 字节布局：上位机（`vci-bridge` / `vci-host`）按同一张表解析，
    /// 这里一旦被误改，能第一时间暴露出来。
    #[test]
    fn status_layout_is_stable() {
        assert_eq!(Status::LEN, 23);

        let s = Status {
            uptime_s: 0x1122_3344,
            can1_rx: 0x5566_7788,
            can2_rx: 0x99AA_BBCC,
            kline_rx: 0xDDEE_FF00,
            flags: 0x5A,
            slip_errors: 0x1234,
            tx_drop: 0x5678,
        };
        let mut buf = [0u8; Status::LEN];
        assert_eq!(s.encode(&mut buf).unwrap(), 23);

        assert_eq!(&buf[0..4], &[0x44, 0x33, 0x22, 0x11]);
        assert_eq!(&buf[4..8], &[0x88, 0x77, 0x66, 0x55]);
        assert_eq!(&buf[8..12], &[0xCC, 0xBB, 0xAA, 0x99]);
        assert_eq!(&buf[12..16], &[0x00, 0xFF, 0xEE, 0xDD]);
        assert_eq!(buf[16], 0x5A);
        assert_eq!(&buf[17..19], &[0x34, 0x12]);
        assert_eq!(&buf[19..21], &[0x78, 0x56]);
        assert_eq!(&buf[21..23], &[0x00, 0x00]);
    }

    #[test]
    fn ack_roundtrip() {
        let a = Ack::new(cmd::TX_CAN_FRAME, ack::OK, 15);
        let mut buf = [0u8; Ack::LEN];
        assert_eq!(a.encode(&mut buf).unwrap(), Ack::LEN);
        assert_eq!(Ack::decode(&buf).unwrap(), a);
    }

    #[test]
    fn ack_decode_rejects_short() {
        assert!(Ack::decode(&[0, 0, 0]).is_none());
    }

    /// 发送类命令号必须落在配置命令段之外，
    /// 否则以后加配置命令会撞号。
    #[test]
    fn tx_cmd_ids_do_not_collide() {
        let cfg_ids = [
            cmd::PING,
            cmd::SET_CAN1_BITRATE,
            cmd::SET_CAN2_BITRATE,
            cmd::SET_KLINE_BAUD,
            cmd::SET_ADC_PERIOD_MS,
            cmd::RESET,
            cmd::ESP32_PASSTHROUGH,
        ];
        let tx_ids = [cmd::TX_CAN_FRAME, cmd::TX_KLINE, cmd::J1939_CLAIM_ADDRESS];
        for a in tx_ids {
            for b in cfg_ids {
                assert_ne!(a, b, "发送命令 {a:#04x} 与配置命令 {b:#04x} 撞号");
            }
            assert!(a > cmd::RESET, "发送命令必须排在前 8 条之后");
        }
    }
}