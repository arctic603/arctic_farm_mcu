//! 经典 CAN（CAN 2.0A / 2.0B）帧的抽象与链路编码。
//!
//! 这块板子上的 CAN 控制器是 **bxCAN**（不是 FDCAN），所以：
//! - 数据段固定 0..=8 字节
//! - 没有 BRS / ESI，也没有 CAN FD 的 64 字节
//! - 位定时由 `set_bitrate` 算，见固件里的 `board.rs`
//!
//! 上位机侧只要拿到 [`CanFrame`] 就能画波形、解 J1939，
//! 所以这里把 29 位扩展帧和 11 位标准帧统一成 `u32 + extended`。

/// 经典 CAN 单帧最大数据长度。
pub const MAX_DATA: usize = 8;

/// 一帧 CAN 报文的平台无关表示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanFrame {
    /// 11 位或 29 位标识符（不含 RTR / IDE 位，那些在 `extended` / `rtr` 里）。
    pub id: u32,
    /// 有效数据长度，0..=8。
    pub dlc: u8,
    /// 数据区。`data[dlc..]` 恒为 0。
    pub data: [u8; MAX_DATA],
    /// `true` = 扩展帧（29 位），`false` = 标准帧（11 位）。
    pub extended: bool,
    /// 远程帧（只要数据不要数据段）。
    pub rtr: bool,
}

impl CanFrame {
    /// 构造一帧。`data` 超过 8 字节时截断。
    pub fn new(id: u32, data: &[u8], extended: bool) -> Self {
        let dlc = data.len().min(MAX_DATA) as u8;
        let mut buf = [0u8; MAX_DATA];
        buf[..dlc as usize].copy_from_slice(&data[..dlc as usize]);
        Self {
            id: if extended { id & 0x1FFF_FFFF } else { id & 0x07FF },
            dlc,
            data: buf,
            extended,
            rtr: false,
        }
    }

    /// 载荷编码后的长度 = 7 + dlc。
    pub const FN_HEADER_LEN: usize = 7;

    /// 编码成 [`crate::link::msg::CAN_FRAME`] 的载荷。
    ///
    /// 布局（小端）：
    ///
    /// | 偏移 | 长度 | 字段 |
    /// |------|------|------|
    /// | 0    | 1    | `bus_id`（0 = CAN1，1 = CAN2） |
    /// | 1    | 1    | `flags`（见 [`crate::link::flags`]） |
    /// | 2    | 1    | `dlc` |
    /// | 3    | 4    | `id`，u32 小端 |
    /// | 7    | dlc  | 数据 |
    pub fn encode(&self, bus_id: u8, out: &mut [u8]) -> Option<usize> {
        let total = Self::FN_HEADER_LEN + self.dlc as usize;
        if out.len() < total {
            return None;
        }
        out[0] = bus_id;
        out[1] = if self.extended {
            crate::link::flags::CAN_EXTENDED
        } else {
            0
        } | if self.rtr { crate::link::flags::CAN_RTR } else { 0 };
        out[2] = self.dlc;
        out[3..7].copy_from_slice(&self.id.to_le_bytes());
        out[7..total].copy_from_slice(&self.data[..self.dlc as usize]);
        Some(total)
    }

    /// 从 [`crate::link::msg::CAN_FRAME`] 的载荷解码，返回 `(bus_id, frame)`。
    pub fn decode(buf: &[u8]) -> Option<(u8, Self)> {
        if buf.len() < Self::FN_HEADER_LEN {
            return None;
        }
        let bus_id = buf[0];
        let flags = buf[1];
        let dlc = buf[2];
        if dlc as usize > MAX_DATA {
            return None;
        }
        if buf.len() < Self::FN_HEADER_LEN + dlc as usize {
            return None;
        }

        let mut data = [0u8; MAX_DATA];
        data[..dlc as usize].copy_from_slice(&buf[7..7 + dlc as usize]);

        Some((
            bus_id,
            Self {
                id: u32::from_le_bytes([buf[3], buf[4], buf[5], buf[6]]),
                dlc,
                data,
                extended: flags & crate::link::flags::CAN_EXTENDED != 0,
                rtr: flags & crate::link::flags::CAN_RTR != 0,
            },
        ))
    }

    /// 是否为 J1939 的 29 位扩展帧（J1939 只用扩展帧）。
    pub fn is_j1939_candidate(&self) -> bool {
        self.extended && !self.rtr
    }
}

/// 总线编号 → 人类可读名字。
pub fn bus_name(bus_id: u8) -> &'static str {
    match bus_id {
        0 => "CAN1",
        1 => "CAN2",
        _ => "CAN?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_standard() {
        let f = CanFrame::new(0x7DF, &[1, 2, 3, 4, 5, 6, 7, 8], false);
        let mut buf = [0u8; 16];
        let n = f.encode(0, &mut buf).unwrap();
        assert_eq!(n, 15);
        let (bus, g) = CanFrame::decode(&buf[..n]).unwrap();
        assert_eq!(bus, 0);
        assert_eq!(f, g);
    }

    #[test]
    fn roundtrip_extended() {
        let f = CanFrame::new(0x18EAFF00, &[0x00, 0xFF], true);
        let mut buf = [0u8; 16];
        let n = f.encode(1, &mut buf).unwrap();
        let (bus, g) = CanFrame::decode(&buf[..n]).unwrap();
        assert_eq!(bus, 1);
        assert!(g.extended);
        assert_eq!(g.id, 0x18EAFF00);
        assert_eq!(g.dlc, 2);
    }

    #[test]
    fn id_is_masked_by_frame_type() {
        // 标准帧只允许 11 位
        let f = CanFrame::new(0x1FFFFFFF, &[0], false);
        assert_eq!(f.id, 0x07FF);
    }

    #[test]
    fn decode_rejects_short_buffer() {
        assert!(CanFrame::decode(&[0, 0, 8, 0, 0, 0, 0]).is_none());
    }

    #[test]
    fn decode_rejects_oversized_dlc() {
        let mut buf = [0u8; 16];
        buf[2] = 9;
        assert!(CanFrame::decode(&buf).is_none());
    }
}