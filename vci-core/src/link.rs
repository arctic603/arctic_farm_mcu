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
    pub const CAN_FRAME: u8 = 0x01;
    /// J1708 / J1587 帧，载荷：`flags(1) | len(1) | bytes(len)`。
    pub const J1708_FRAME: u8 = 0x02;
    /// K 线 / KW1281 帧，载荷：`flags(1) | len(1) | bytes(len)`。
    pub const KLINE_FRAME: u8 = 0x03;
    /// ADC 10 通道快照，载荷：10 × u16（毫伏，小端）。
    pub const ADC_SNAPSHOT: u8 = 0x04;
    /// 运行状态 / 心跳，载荷是 [`Status`]。
    pub const STATUS: u8 = 0x05;
    /// 下行命令（ESP32 → MCU），载荷见 [`cmd`]。
    pub const COMMAND: u8 = 0x10;
}

/// 下行命令编号（`msg_type == COMMAND` 时的载荷首字节）。
pub mod cmd {
    /// 心跳探测，载荷空。回应一帧 [`super::msg::STATUS`]。
    pub const PING: u8 = 0x01;
    /// 设置 CAN1 波特率，载荷：u32 小端，单位 bps。
    pub const SET_CAN1_BITRATE: u8 = 0x02;
    /// 设置 CAN2 波特率，载荷：u32 小端，单位 bps。
    pub const SET_CAN2_BITRATE: u8 = 0x03;
    /// 设置 K 线波特率，载荷：u32 小端。
    pub const SET_KLINE_BAUD: u8 = 0x04;
    /// 设置 J1708 使能，载荷：u8（0/1）。
    pub const SET_J1708_ENABLE: u8 = 0x05;
    /// 设置 ADC 采样周期，载荷：u16 小端，单位毫秒。
    pub const SET_ADC_PERIOD_MS: u8 = 0x06;
    /// 软件复位，载荷空。
    pub const RESET: u8 = 0x07;
    /// 透传给 ESP32（不改 MCU 状态），载荷：u8 通道 + 数据。
    pub const ESP32_PASSTHROUGH: u8 = 0x20;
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

/// J1708 / K 线帧的 `flags` 位定义。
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
    /// J1708 收到的帧数。
    pub j1708_rx: u32,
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
pub mod status_flags {
    /// 按键当前被按住。
    pub const KEY_PRESSED: u8 = 0x01;
    /// 上行发送被按键暂停。
    pub const PAUSED: u8 = 0x02;
    /// CAN1 处于 bus-off。
    pub const CAN1_BUS_OFF: u8 = 0x04;
    /// CAN2 处于 bus-off。
    pub const CAN2_BUS_OFF: u8 = 0x08;
}

impl Status {
    /// 载荷长度（20 字节计数 + 1 字节标志 + 2 字节 SLIP 错误 + 2 字节丢帧 + 2 字节保留）。
    pub const LEN: usize = 27;

    /// 序列化到定长缓冲区。
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        if out.len() < Self::LEN {
            return None;
        }
        out[0..4].copy_from_slice(&self.uptime_s.to_le_bytes());
        out[4..8].copy_from_slice(&self.can1_rx.to_le_bytes());
        out[8..12].copy_from_slice(&self.can2_rx.to_le_bytes());
        out[12..16].copy_from_slice(&self.j1708_rx.to_le_bytes());
        out[16..20].copy_from_slice(&self.kline_rx.to_le_bytes());
        out[20] = self.flags;
        out[21..23].copy_from_slice(&self.slip_errors.to_le_bytes());
        out[23..25].copy_from_slice(&self.tx_drop.to_le_bytes());
        // 最后 2 字节保留，置 0
        out[25..27].copy_from_slice(&0u16.to_le_bytes());
        Some(27)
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
            j1708_rx: u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]),
            kline_rx: u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]),
            flags: buf[20],
            slip_errors: u16::from_le_bytes([buf[21], buf[22]]),
            tx_drop: u16::from_le_bytes([buf[23], buf[24]]),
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
        let n = build(msg::ADC_SNAPSHOT, 0, 1, &[0u8; 20], &mut buf).unwrap();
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
            j1708_rx: 42,
            kline_rx: 3,
            flags: status_flags::KEY_PRESSED,
            slip_errors: 5,
            tx_drop: 6,
        };
        let mut buf = [0u8; Status::LEN];
        let n = s.encode(&mut buf).unwrap();
        assert_eq!(n, Status::LEN);
        assert_eq!(Status::decode(&buf).unwrap(), s);
    }
}