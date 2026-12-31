//! SAE J1939：标识符解析 + 传输层（TP）重组。
//!
//! 只做到"把一帧长报文拼回来"为止，**不解释 PGN 里的数据内容**
//! （比如转速怎么缩放、油耗怎么换算）。那些是应用层的事，
//! 而且不同 ECU 厂商有私有 PGN，硬编码进来只会变成维护负担。
//!
//! ## 29 位标识符布局
//!
//! ```text
//!  28..26  25  24  23..16  15..8   7..0
//! +-------+---+---+-------+-------+-------+
//! | PRTY  | R |DP |  PF   |  PS   |  SA   |
//! +-------+---+---+-------+-------+-------+
//!                        │       └── 源地址
//!                        └────── PDU Specific（PDU1 时是目标地址 DA）
//! ```
//!
//! - `PF < 240` → PDU1，PS 字段是 DA，PGN = `DP:PF:00`
//! - `PF >= 240` → PDU2，PS 字段是组扩展，PGN = `DP:PF:PS`
//!
//! ## 传输层
//!
//! J1939 单帧最多 8 字节，长报文（比如 DM1 之外的大块数据）要拆包：
//!
//! 1. 先发 TP.CM（PGN `0xEC00`），控制字节 `0x20`（BAM）或 `0x10`（RTS）
//! 2. 再连续发 TP.DT（PGN `0xEB00`），首字节是 1..=255 的包序号
//! 3. 收齐 `len` 字节后交给应用层
//!
//! 序号上限是 255 而不是 127：J1939-21 §5.10.1.1 规定 TP.DT 用满
//! `u8` 范围，255 包 × 7 字节 = 1785 字节，就是 [`TP_MAX_LEN`] 的来历。
//! 写成 127 会让 889 字节以上的报文在第 128 包被当成跳号而 abort。
//!
//! 本模块实现的是**接收侧**（RTS/BAM 都收）。
//! 发送侧的握手应答（收到 RTS 后回 CTS）留到需要主动请求 ECU 时再加，
//! 目前主动发送走的是 [`crate::bus`] 的单帧通路，不经过 TP。

/// 传输层控制报文 PGN（TP.CM）。
pub const PGN_TP_CM: u32 = 0x00_EC00;
/// 传输层数据报文 PGN（TP.DT）。
pub const PGN_TP_DT: u32 = 0x00_EB00;
/// 请求报文 PGN（用 TP.DT 广播"请把某某 PGN 发过来"）。
pub const PGN_REQUEST: u32 = 0x00_EA00;
/// 地址声明 PGN。
pub const PGN_ADDRESS_CLAIMED: u32 = 0x00_EE00;
/// 全局地址（广播）。
pub const ADDRESS_GLOBAL: u8 = 0xFF;
/// 空地址（尚未声明）。
pub const ADDRESS_NULL: u8 = 0xFE;

/// TP.CM 控制字节：请求发送（RTS）。
///
/// 值取自 J1939-21 §5.10.3.1：控制字节 = 16。
pub const TP_CM_RTS: u8 = 0x10;
/// TP.CM 控制字节：清除发送（CTS，接收方同意收）。
///
/// 值取自 J1939-21 §5.10.3.2：控制字节 = 17。
/// ⚠️ 不是 0x1C——那不在标准定义里，收到真 CTS 会掉进"忽略"分支。
pub const TP_CM_CTS: u8 = 0x11;
/// TP.CM 控制字节：结束确认（EndOfMsgAck）。
///
/// 值取自 J1939-21 §5.10.3.3：控制字节 = 19。
pub const TP_CM_END_ACK: u8 = 0x13;
/// TP.CM 控制字节：广播公告（BAM，无需握手）。
///
/// 值取自 J1939-21 §5.10.3.5：控制字节 = 32。
pub const TP_CM_BAM: u8 = 0x20;
/// TP.CM 控制字节：中止（Abort）。
///
/// 值取自 J1939-21 §5.10.3.4：控制字节 = 255。
/// ⚠️ 不是 0x19——写错的话收到对端的 Abort 不会中止会话。
pub const TP_CM_ABORT: u8 = 0xFF;

/// J1939 传输层单次会话的最大数据长度（规范上限）。
pub const TP_MAX_LEN: usize = 1785;

/// 地址声明报文的优先级（J1939-81 §5.2：固定为 6）。
///
/// 这个值不能改：整网所有 ECU 都按优先级 6 监听 `0x18EEFFxx`，
/// 用别的优先级发出去，别的节点会当成普通报文而不参与地址仲裁。
pub const ADDRESS_CLAIM_PRIORITY: u8 = 6;

/// 可声明的源地址上限（J1939-81 §5.2）。
///
/// - `0..=253`：正常可声明地址
/// - `254`（[`ADDRESS_NULL`]）：本节点不参与地址声明，不是合法源地址
/// - `255`（[`ADDRESS_GLOBAL`]）：全局目标地址，不能用作源地址
pub const ADDRESS_MAX: u8 = 253;

/// 解析后的 29 位标识符字段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdInfo {
    /// 优先级 0..=7，越小越高。
    pub priority: u8,
    /// 参数组编号。
    pub pgn: u32,
    /// 源地址。
    pub sa: u8,
    /// 目标地址（仅 PDU1 有，PDU2 为 `None` 即广播）。
    pub da: Option<u8>,
    /// PDU Format 原值。
    pub pdu_format: u8,
    /// PDU Specific 原值。
    pub ps: u8,
}

/// 拆解一个 29 位扩展帧标识符。
///
/// 传进来的 `id` 应该是已经剥掉 IDE / RTR / SRR 等控制位的**纯标识符**
/// （embassy 的 `ExtendedId.0` 就是这个形式）。
pub fn parse_ext_id(id: u32) -> IdInfo {
    let priority = ((id >> 26) & 0x07) as u8;
    let data_page = ((id >> 24) & 0x01) as u32;
    let pdu_format = ((id >> 16) & 0xFF) as u8;
    let ps = ((id >> 8) & 0xFF) as u8;
    let sa = (id & 0xFF) as u8;

    let (pgn, da) = if pdu_format < 240 {
        // PDU1：PS 是目标地址，PGN 的低 8 位为 0
        ((data_page << 16) | ((pdu_format as u32) << 8), Some(ps))
    } else {
        // PDU2：PS 是组扩展
        (
            (data_page << 16) | ((pdu_format as u32) << 8) | (ps as u32),
            None,
        )
    };

    IdInfo {
        priority,
        pgn,
        sa,
        da,
        pdu_format,
        ps,
    }
}

/// 组装一个 29 位扩展帧标识符。
///
/// `da` 只在 PDU1 有意义，PDU2 会被忽略。
pub fn build_ext_id(priority: u8, pgn: u32, sa: u8, da: Option<u8>) -> u32 {
    let pdu_format = ((pgn >> 8) & 0xFF) as u8;
    let ps = if pdu_format < 240 {
        da.unwrap_or(ADDRESS_GLOBAL)
    } else {
        (pgn & 0xFF) as u8
    };
    let data_page = (pgn >> 16) & 0x01;

    ((priority as u32 & 0x07) << 26)
        | (data_page << 24)
        | ((pdu_format as u32) << 16)
        | ((ps as u32) << 8)
        | (sa as u32 & 0xFF)
}

/// 从 TP.CM 载荷里取出真正被传输的 PGN（字节 5..8，小端 24 位）。
pub fn tp_cm_target_pgn(data: &[u8]) -> Option<u32> {
    if data.len() < 8 {
        return None;
    }
    Some((data[5] as u32) | ((data[6] as u32) << 8) | ((data[7] as u32) << 16))
}

/// 传输层处理结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TpOutcome {
    /// 这一帧跟当前会话无关（不是 TP 帧，或者 SA 不匹配）。
    Ignored,
    /// 收到首帧，会话开始。真正数据要等 [`TpOutcome::Complete`]。
    Started {
        /// 被传输的 PGN。
        pgn: u32,
        /// 发送方地址。
        sa: u8,
        /// 总长度。
        len: usize,
    },
    /// 会话进行中：这一帧是 TP.DT 的中间包，已被消费。
    ///
    /// **不要**把它当普通 J1939 报文上报——它的 PGN 是 `0xEB00`（TP.DT），
    /// 不是被传输的真实 PGN。调用方收到这个值应该什么都不做。
    Progress,
    /// 收齐了，数据在 [`TpReceiver::payload`] 里。
    Complete,
    /// 会话被对端中止或本地判定失序。
    Aborted {
        /// 中止时的目标 PGN（会话未建立时为 0）。
        pgn: u32,
    },
}

/// J1939 传输层接收机。
///
/// 一次只跟一个会话（单内核 64KB RAM，开多会话不划算）。
/// 现场总线上同时有两个 ECU 发长报文时，后到的会顶掉前一个——
/// 这是刻意的取舍，真要并发得换更大的板子。
pub struct TpReceiver {
    active: bool,
    pgn: u32,
    sa: u8,
    expected: usize,
    received: usize,
    next_seq: u8,
    buf: [u8; TP_MAX_LEN],
}

impl TpReceiver {
    /// 新建接收机。
    pub const fn new() -> Self {
        Self {
            active: false,
            pgn: 0,
            sa: 0,
            expected: 0,
            received: 0,
            next_seq: 1,
            buf: [0u8; TP_MAX_LEN],
        }
    }

    /// 当前是否在接收一个会话。
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// 已完成会话的数据。
    ///
    /// 长度等于 `Started { len }` 里的 `len`。
    pub fn payload(&self) -> &[u8] {
        &self.buf[..self.received.min(self.expected)]
    }

    /// 已收到的字节数 / 期望总长度。
    pub fn progress(&self) -> (usize, usize) {
        (self.received, self.expected)
    }

    /// 喂一帧。`data` 是 CAN 数据段（0..=8 字节）。
    pub fn on_frame(&mut self, id: u32, data: &[u8]) -> TpOutcome {
        let info = parse_ext_id(id);
        match info.pgn {
            PGN_TP_CM => self.on_cm(info, data),
            PGN_TP_DT => self.on_dt(info, data),
            _ => TpOutcome::Ignored,
        }
    }

    fn on_cm(&mut self, info: IdInfo, data: &[u8]) -> TpOutcome {
        if data.len() < 8 {
            return TpOutcome::Ignored;
        }
        match data[0] {
            TP_CM_BAM | TP_CM_RTS => {
                let len = u16::from_le_bytes([data[1], data[2]]) as usize;
                let Some(target) = tp_cm_target_pgn(data) else {
                    return TpOutcome::Ignored;
                };
                if len == 0 || len > TP_MAX_LEN {
                    // 长度非法：不进会话，避免后面写爆缓冲区
                    return TpOutcome::Aborted { pgn: target };
                }
                self.active = true;
                self.pgn = target;
                self.sa = info.sa;
                self.expected = len;
                self.received = 0;
                self.next_seq = 1;
                TpOutcome::Started {
                    pgn: target,
                    sa: info.sa,
                    len,
                }
            }
            TP_CM_ABORT => {
                let pgn = self.pgn;
                self.abort();
                TpOutcome::Aborted { pgn }
            }
            // CTS / EOMACK 是发送侧关心的，接收侧忽略
            _ => TpOutcome::Ignored,
        }
    }

    fn on_dt(&mut self, info: IdInfo, data: &[u8]) -> TpOutcome {
        if !self.active || info.sa != self.sa || data.is_empty() {
            return TpOutcome::Ignored;
        }

        let seq = data[0];
        if seq == 0 || seq != self.next_seq {
            // 序号从 0 开始、或跳号：链路不可信，直接中止
            let pgn = self.pgn;
            self.abort();
            return TpOutcome::Aborted { pgn };
        }

        let chunk = &data[1..data.len().min(8)];
        let remain = self.expected - self.received;
        let n = chunk.len().min(remain);
        self.buf[self.received..self.received + n].copy_from_slice(&chunk[..n]);
        self.received += n;

        // 序号 1..=255 循环（J1939-21 §5.10.1.1）
        //
        // ⚠️ 上限必须是 0xFF。写成 0x7F 时，第 128 包之后序号会被折回 1，
        // 而对端仍在发 129、130……，本端立刻判定"跳号"并 abort，
        // 表现为 889 字节以上的报文永远收不全。
        self.next_seq = if self.next_seq >= 0xFF { 1 } else { self.next_seq + 1 };

        if self.received >= self.expected {
            self.active = false;
            TpOutcome::Complete
        } else {
            TpOutcome::Progress
        }
    }

    fn abort(&mut self) {
        self.active = false;
        self.received = 0;
        self.expected = 0;
        self.pgn = 0;
    }
}

impl Default for TpReceiver {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdu1_pgn_has_zero_low_byte() {
        // 0x18EAFF00: priority 6, PF 0xEA, PS 0xFF (DA), SA 0x00
        let info = parse_ext_id(0x18EA_FF00);
        assert_eq!(info.priority, 6);
        assert_eq!(info.pdu_format, 0xEA);
        assert_eq!(info.pgn, 0x00_EA00);
        assert_eq!(info.da, Some(0xFF));
        assert_eq!(info.sa, 0x00);
    }

    #[test]
    fn pdu2_pgn_includes_group_extension() {
        // 0x18FEF100: PF 0xFE (>=240), PS 0xF1 -> PGN 0x00FEF1
        let info = parse_ext_id(0x18FE_F100);
        assert_eq!(info.pgn, 0x00_FEF1);
        assert_eq!(info.da, None);
        assert_eq!(info.sa, 0x00);
    }

    #[test]
    fn id_build_is_inverse_of_parse() {
        let id = build_ext_id(6, 0x00_FEF1, 0x22, None);
        let info = parse_ext_id(id);
        assert_eq!(info.pgn, 0x00_FEF1);
        assert_eq!(info.sa, 0x22);
        assert_eq!(info.priority, 6);
    }

    #[test]
    fn pdu1_build_uses_da() {
        let id = build_ext_id(3, 0x00_EA00, 0x11, Some(0xFF));
        let info = parse_ext_id(id);
        assert_eq!(info.pgn, 0x00_EA00);
        assert_eq!(info.da, Some(0xFF));
    }

    fn bam(len: usize, target_pgn: u32) -> [u8; 8] {
        let segs = ((len + 6) / 7) as u8;
        let mut d = [0xFFu8; 8];
        d[0] = TP_CM_BAM;
        d[1..3].copy_from_slice(&(len as u16).to_le_bytes());
        d[3] = segs;
        d[4] = 0xFF;
        d[5] = (target_pgn & 0xFF) as u8;
        d[6] = ((target_pgn >> 8) & 0xFF) as u8;
        d[7] = ((target_pgn >> 16) & 0xFF) as u8;
        d
    }

    #[test]
    fn reassemble_bam() {
        let target = 0x00_FEF1u32;
        let payload: std::vec::Vec<u8> = (0..20u8).collect();
        let id_cm = build_ext_id(6, PGN_TP_CM, 0x33, Some(ADDRESS_GLOBAL));
        let id_dt = build_ext_id(6, PGN_TP_DT, 0x33, Some(ADDRESS_GLOBAL));

        let mut tp = TpReceiver::new();
        assert_eq!(
            tp.on_frame(id_cm, &bam(payload.len(), target)),
            TpOutcome::Started {
                pgn: target,
                sa: 0x33,
                len: 20
            }
        );

        // 20 字节 → 3 个包（7 + 7 + 6）
        for (i, chunk) in payload.chunks(7).enumerate() {
            let mut d = [0u8; 8];
            d[0] = (i + 1) as u8;
            d[1..1 + chunk.len()].copy_from_slice(chunk);
            let out = tp.on_frame(id_dt, &d);
            if i < 2 {
                assert_eq!(out, TpOutcome::Progress);
            } else {
                assert_eq!(out, TpOutcome::Complete);
            }
        }

        assert_eq!(tp.payload(), &payload[..]);
        assert!(!tp.is_active());
    }

    /// 地址声明的 29 位标识符必须是 `0x18EEFF00 | sa`。
    ///
    /// 回归测试。这是最容易写错的一个 ID：PGN 60928 (`0x00EE00`) 是 PDU1，
    /// PS 字段必须填 255（全局目标地址），**不能**填 PGN 的低字节 0x00。
    /// 填错的后果是整网把这一帧当成别的 PGN，地址声明静默失效。
    #[test]
    fn address_claim_id_is_fixed_pattern() {
        let id = build_ext_id(ADDRESS_CLAIM_PRIORITY, PGN_ADDRESS_CLAIMED, 249, None);
        assert_eq!(id, 0x18EE_FFF9);

        let info = parse_ext_id(id);
        assert_eq!(info.priority, 6);
        assert_eq!(info.pgn, 60_928);
        assert_eq!(info.da, Some(ADDRESS_GLOBAL));
        assert_eq!(info.sa, 249);
    }

    /// TP.DT 序号必须用满 1..=255，1785 字节能一次收全。
    ///
    /// 回归测试。序号回绕上限曾写成 `0x7F`，表现是第 128 包被判定为
    /// "跳号"并 abort——而 889 字节以内的报文完全正常，
    /// 所以只测短报文的用例永远发现不了。
    #[test]
    fn full_length_uses_seq_up_to_255() {
        let target = 0x00_FEF1u32;
        let len = TP_MAX_LEN;
        let payload: std::vec::Vec<u8> = (0..len).map(|i| (i & 0xFF) as u8).collect();
        let id_cm = build_ext_id(6, PGN_TP_CM, 0x33, Some(ADDRESS_GLOBAL));
        let id_dt = build_ext_id(6, PGN_TP_DT, 0x33, Some(ADDRESS_GLOBAL));

        let mut tp = TpReceiver::new();
        assert_eq!(
            tp.on_frame(id_cm, &bam(len, target)),
            TpOutcome::Started {
                pgn: target,
                sa: 0x33,
                len
            }
        );

        let chunks: std::vec::Vec<&[u8]> = payload.chunks(7).collect();
        assert_eq!(chunks.len(), 255, "1785 / 7 应该是 255 包");

        for (i, chunk) in chunks.iter().enumerate() {
            let mut d = [0xFFu8; 8];
            d[0] = (i + 1) as u8;
            d[1..1 + chunk.len()].copy_from_slice(chunk);
            let out = tp.on_frame(id_dt, &d);
            if i + 1 < chunks.len() {
                assert_eq!(out, TpOutcome::Progress, "第 {} 包不应结束会话", i + 1);
            } else {
                assert_eq!(out, TpOutcome::Complete);
            }
        }

        assert_eq!(tp.payload().len(), 1785);
        assert_eq!(tp.payload(), &payload[..]);
        assert!(!tp.is_active());
    }

    #[test]
    fn out_of_order_aborts() {
        let id_cm = build_ext_id(6, PGN_TP_CM, 0x33, Some(ADDRESS_GLOBAL));
        let id_dt = build_ext_id(6, PGN_TP_DT, 0x33, Some(ADDRESS_GLOBAL));
        let mut tp = TpReceiver::new();
        tp.on_frame(id_cm, &bam(20, 0x00_FEF1));

        let mut d = [0u8; 8];
        d[0] = 2; // 期望 1，收到 2
        assert_eq!(
            tp.on_frame(id_dt, &d),
            TpOutcome::Aborted { pgn: 0x00_FEF1 }
        );
        assert!(!tp.is_active());
    }

    #[test]
    fn other_sa_is_ignored() {
        let id_cm = build_ext_id(6, PGN_TP_CM, 0x33, Some(ADDRESS_GLOBAL));
        let id_dt = build_ext_id(6, PGN_TP_DT, 0x44, Some(ADDRESS_GLOBAL));
        let mut tp = TpReceiver::new();
        tp.on_frame(id_cm, &bam(14, 0x00_FEF1));

        let d = [1u8, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(tp.on_frame(id_dt, &d), TpOutcome::Ignored);
    }

    #[test]
    fn absurd_length_is_rejected() {
        let id_cm = build_ext_id(6, PGN_TP_CM, 0x33, Some(ADDRESS_GLOBAL));
        let mut tp = TpReceiver::new();
        // 长度字段填 0xFFFF，远超 1785
        let mut d = bam(20, 0x00_FEF1);
        d[1] = 0xFF;
        d[2] = 0xFF;
        assert_eq!(tp.on_frame(id_cm, &d), TpOutcome::Aborted { pgn: 0x00_FEF1 });
        assert!(!tp.is_active());
    }
}