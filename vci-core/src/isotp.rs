//! ISO 15765-2（ISO-TP）帧编解码与重组。
//!
//! ## 这层做什么
//!
//! 把「8 字节 CAN 帧」和「任意长度 UDS 报文」互转：
//!
//! ```text
//! 报文 ≤ 7 字节   → 单帧 SF（0x0L + 数据）
//! 报文 > 7 字节   → 首帧 FF（0x1L 0x1H + 6 字节）+ 若干续帧 CF（0x2N + 7 字节）
//! 接收方回        → 流控帧 FC（0x3S + BS + STmin）
//! ```
//!
//! ## 不做什么
//!
//! - **不认 CAN ID**：0x7E0/0x7E8 还是 0x18DAxxF1，由调用方决定哪些帧喂进来
//!   （[`is_obd_id`] 只是给 11 位 OBD 寻址的便利判断）
//! - **不做超时**：会话超时（N_Bs / N_Cr）交给上层；这里只保证序号错就丢弃会话
//! - **发送侧不读时钟**：[`Sender`] 是纯帧级状态机（FF → 等 FC → CF），
//!   `STmin` 换算见 [`st_min_ms`]，计时由调用方做（`uds::Tester` 即如此）
//!
//! 参考：ISO 15765-2:2004 §9（网络层协议）。

/// 单帧最大数据长度（经典 CAN 8 字节帧，PCI 占 1 字节）。
pub const SF_MAX: usize = 7;

/// 首帧 12 位长度上限。
pub const FF_MAX_LEN: usize = 4095;

/// 默认填充字节（ISO 15765-2 允许 0x00 或 0xCC，多数 ECU 用 0xCC）。
pub const PAD: u8 = 0xCC;

/// 流控帧的流状态（`FS` 字段）。
pub mod fs {
    /// 继续发送（Continue To Send）。
    pub const CTS: u8 = 0;
    /// 等待。
    pub const WAIT: u8 = 1;
    /// 溢出（接收方缓冲不够）。
    pub const OVERFLOW: u8 = 2;
}

/// 11 位标准寻址下，OBD/ISO 15765-4 的常用 CAN ID 是否落在 ISO-TP 范围。
///
/// - `0x7DF`：功能寻址请求
/// - `0x7E0..=0x7E7`：物理寻址请求（ECU #0..#7）
/// - `0x7E8..=0x7EF`：对应的响应
///
/// 只用于「要不要把这帧交给 ISO-TP 解析」的初筛；29 位寻址
/// （`0x18DAxxF1` / `0x18DAF1xx`）见 [`is_obd29_id`]。
pub fn is_obd_id(id: u32) -> bool {
    id == 0x7DF || (0x7E0..=0x7EF).contains(&id)
}

/// 29 位「正常固定寻址」的 OBD/UDS ID 是否在 ISO-TP 范围（`0x18DA..`）。
///
/// ISO 15765-2 §10.3.5.3 / ISO 15765-4：请求 `0x18DA<Target><Tester>`（常见
/// `0x18DAxxF1`），响应 `0x18DA<Tester><Target>`（常见 `0x18DAF1xx`）。
pub fn is_obd29_id(id: u32) -> bool {
    (id & 0xFFFF_0000) == 0x18DA_0000
}

/// 29 位 OBD 寻址的对端 ID：交换末两字节。
///
/// 收到 ECU 的首帧（如 `0x18DAF100`）时要回给它的请求 ID 就是 `0x18DA00F1`。
/// 非 `0x18DA..` 返回 `None`。
pub fn obd29_peer(id: u32) -> Option<u32> {
    if !is_obd29_id(id) {
        return None;
    }
    let hi = id & 0xFFFF_0000;
    let a = (id >> 8) & 0xFF;
    let b = id & 0xFF;
    Some(hi | (b << 8) | a)
}

/// 解析后的一帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame<'a> {
    /// 单帧：数据长度 1..=7。
    Single(&'a [u8]),
    /// 首帧：报文总长度 + 前 6 字节数据。
    First {
        /// 整条报文的总长度（12 位，8..=4095）。
        len: usize,
        /// 首帧里带的 6 字节。
        data: &'a [u8],
    },
    /// 续帧：序号（1..=15，然后回绕到 0）+ 最多 7 字节。
    Consecutive {
        /// 序号 0..=15。
        seq: u8,
        /// 本帧数据段的有效字节（**含末尾 `PAD` 填充**）。
        ///
        /// CF 没有长度字段，填充只能在重组时按首帧声明的总长裁掉
        /// （见 [`Reassembler::on_frame`]）；**不能**按 `PAD` 值去裁——
        /// `0xCC` 完全可能是真数据。
        data: &'a [u8],
    },
    /// 流控帧。
    FlowControl {
        /// `fs` 模块里的常量。
        flow: u8,
        /// 块大小 BS（0 = 不限）。
        block: u8,
        /// 最小间隔 STmin（毫秒）。
        st_min: u8,
    },
}

/// 解析一帧 CAN 数据。非法返回 `None`。
///
/// `data` 是 CAN 数据段（`dlc` 已截好）。
pub fn parse(data: &[u8]) -> Option<Frame<'_>> {
    let &pci = data.first()?;
    match pci >> 4 {
        // 单帧：0x0L
        0 => {
            let len = (pci & 0x0F) as usize;
            if len == 0 || len > SF_MAX || data.len() < 1 + len {
                return None;
            }
            Some(Frame::Single(&data[1..1 + len]))
        }
        // 首帧：0x1L 0x1H + 6 字节
        1 => {
            if data.len() < 8 {
                return None;
            }
            let len = (((pci & 0x0F) as usize) << 8) | data[1] as usize;
            if len <= SF_MAX || len > FF_MAX_LEN {
                return None;
            }
            Some(Frame::First {
                len,
                data: &data[2..8],
            })
        }
        // 续帧：0x2N + 最多 7 字节
        2 => {
            if data.len() < 2 {
                return None;
            }
            let n = (data.len() - 1).min(SF_MAX);
            Some(Frame::Consecutive {
                seq: pci & 0x0F,
                data: &data[1..1 + n],
            })
        }
        // 流控帧：0x3S BS STmin
        3 => {
            if data.len() < 3 {
                return None;
            }
            Some(Frame::FlowControl {
                flow: pci & 0x0F,
                block: data[1],
                st_min: data[2],
            })
        }
        _ => None,
    }
}

/// 构造单帧，填满 8 字节（不足部分填 [`PAD`]）。
///
/// 返回实际写入的字节数（恒为 8）。载荷为空或超过 [`SF_MAX`] 返回 `None`。
pub fn encode_single(payload: &[u8], out: &mut [u8; 8]) -> Option<usize> {
    encode_single_pad(payload, PAD, out)
}

/// 同 [`encode_single`]，但填充字节可指定（`0x00` 或 `0xCC`，部分 ECU 要求 `0x00`）。
pub fn encode_single_pad(payload: &[u8], pad: u8, out: &mut [u8; 8]) -> Option<usize> {
    if payload.is_empty() || payload.len() > SF_MAX {
        return None;
    }
    out[0] = payload.len() as u8;
    out[1..1 + payload.len()].copy_from_slice(payload);
    out[1 + payload.len()..].fill(pad);
    Some(8)
}

/// 构造首帧。
///
/// `len` 是整条报文长度（8..=4095），`data` 至少 6 字节。
/// 返回写入的字节数（恒为 8）。
pub fn encode_first(len: usize, data: &[u8], out: &mut [u8; 8]) -> Option<usize> {
    if len <= SF_MAX || len > FF_MAX_LEN || data.len() < 6 {
        return None;
    }
    out[0] = 0x10 | ((len >> 8) as u8 & 0x0F);
    out[1] = (len & 0xFF) as u8;
    out[2..8].copy_from_slice(&data[..6]);
    Some(8)
}

/// 构造续帧，填满 8 字节。
///
/// `seq` 是 1..=15（然后 0 回绕）。`data` 为空返回 `None`。
pub fn encode_consecutive(seq: u8, data: &[u8], out: &mut [u8; 8]) -> Option<usize> {
    encode_consecutive_pad(seq, data, PAD, out)
}

/// 同 [`encode_consecutive`]，填充字节可指定。
pub fn encode_consecutive_pad(seq: u8, data: &[u8], pad: u8, out: &mut [u8; 8]) -> Option<usize> {
    if data.is_empty() {
        return None;
    }
    let n = data.len().min(SF_MAX);
    out[0] = 0x20 | (seq & 0x0F);
    out[1..1 + n].copy_from_slice(&data[..n]);
    out[1 + n..].fill(pad);
    Some(8)
}

/// 构造流控帧，填满 8 字节。
pub fn encode_flow(flow: u8, block: u8, st_min: u8, out: &mut [u8; 8]) -> usize {
    out[0] = 0x30 | (flow & 0x0F);
    out[1] = block;
    out[2] = st_min;
    out[3..].fill(PAD);
    8
}

/// 重组结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 收到完整报文（单帧，或续帧把首帧补齐）。长度见 [`Reassembler::payload`]。
    Complete,
    /// 收到首帧，会话开始。
    Started {
        /// 整条报文的总长度。
        len: usize,
    },
    /// 收到一个续帧，还没齐。
    Progress {
        /// 已收字节数。
        received: usize,
        /// 期望总长度。
        expected: usize,
    },
    /// 收到流控帧（本机作为发送方时才有意义）。
    FlowControl {
        /// 流状态。
        flow: u8,
        /// 块大小。
        block: u8,
        /// 最小间隔。
        st_min: u8,
    },
    /// 不是 ISO-TP 帧 / 序号错 / 长度非法。
    Ignored,
}

/// ISO-TP 重组器。
///
/// 一次只跟一条会话（与 `j1939::TpReceiver` 同样的取舍）：
/// 新首帧会直接顶掉未完成的旧会话。
pub struct Reassembler {
    active: bool,
    expected: usize,
    received: usize,
    next_seq: u8,
    buf: [u8; FF_MAX_LEN],
}

impl Reassembler {
    /// 新建重组器。
    pub const fn new() -> Self {
        Self {
            active: false,
            expected: 0,
            received: 0,
            next_seq: 1,
            buf: [0u8; FF_MAX_LEN],
        }
    }

    /// 是否正在重组一条多帧报文。
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// 已完成（或当前已收到）的数据。
    pub fn payload(&self) -> &[u8] {
        &self.buf[..self.received.min(self.expected)]
    }

    /// 已收 / 期望。
    pub fn progress(&self) -> (usize, usize) {
        (self.received, self.expected)
    }

    /// 喂一帧 CAN 数据。
    pub fn on_frame(&mut self, data: &[u8]) -> Outcome {
        match parse(data) {
            None => Outcome::Ignored,

            Some(Frame::Single(p)) => {
                // 单帧直接就是完整报文，不需要进入多帧状态。
                let n = p.len();
                self.buf[..n].copy_from_slice(p);
                self.received = n;
                self.expected = n;
                self.active = false;
                Outcome::Complete
            }

            Some(Frame::First { len, data }) => {
                // 新首帧顶掉旧会话（与 J1939 TP 同样的单会话取舍）。
                self.active = true;
                self.expected = len;
                self.received = data.len();
                self.buf[..data.len()].copy_from_slice(data);
                self.next_seq = 1;
                Outcome::Started { len }
            }

            Some(Frame::Consecutive { seq, data }) => {
                if !self.active {
                    return Outcome::Ignored;
                }
                if seq != self.next_seq {
                    // 序号错：这条会话作废，等下一条首帧重新开始。
                    self.active = false;
                    return Outcome::Ignored;
                }
                let n = (self.expected - self.received).min(data.len());
                self.buf[self.received..self.received + n].copy_from_slice(&data[..n]);
                self.received += n;
                self.next_seq = (self.next_seq + 1) & 0x0F;
                if self.received >= self.expected {
                    self.active = false;
                    Outcome::Complete
                } else {
                    Outcome::Progress {
                        received: self.received,
                        expected: self.expected,
                    }
                }
            }

            Some(Frame::FlowControl {
                flow,
                block,
                st_min,
            }) => Outcome::FlowControl {
                flow,
                block,
                st_min,
            },
        }
    }
}

impl Default for Reassembler {
    fn default() -> Self {
        Self::new()
    }
}

/// STmin 字节换算成毫秒（[`Sender::on_fc`] 收到的 `st_min`）。
///
/// ISO 15765-2 的编码：
/// - `0x00..=0x7F`：直接是毫秒；
/// - `0xF1..=0xF9`：100~900 µs，低于毫秒调度粒度，按 0 处理；
/// - 其余保留值：按标准视为最大值 127 ms。
pub fn st_min_ms(st_min: u8) -> u32 {
    match st_min {
        0x00..=0x7F => st_min as u32,
        0xF1..=0xF9 => 0,
        _ => 127,
    }
}

/// 发送侧收到流控帧的反馈（[`Sender::on_fc`] 的返回）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FcOutcome {
    /// 继续发送（CTS）：块大小 / 最小间隔已记下，接下来可以调 [`Sender::next_frame`]。
    Continue,
    /// 接收方还没准备好（WAIT），继续等下一次 FC。
    Wait,
    /// 接收方缓冲不够（OVERFLOW），发送中止。
    Overflow,
    /// 当前没有在等 FC（或流状态非法），忽略。
    Ignored,
}

/// 发送侧多帧状态机的下一步（[`Sender::next_frame`] 的返回）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxStep {
    /// 要发出去的一帧（8 字节数据段；CAN ID / 标准帧由调用方套）。
    Frame([u8; 8]),
    /// 在等 FC，或一个块发完等下一个 FC —— 暂时没帧可发。
    Wait,
    /// 报文已经全部发完（单帧在 [`Sender::start`] 之后立刻是 `Done`）。
    Done,
}

/// ISO-TP 发送器：把一条长报文拆成首帧 FF + 续帧 CF，并跟接收方的 FC 走。
///
/// 一次只发一条报文（与 [`Reassembler`] 同样的单会话取舍）。只做帧级状态机、
/// **不读时钟**：`STmin` / 超时由调用方结合 [`Sender::st_min`] 与 [`st_min_ms`]
/// 自己计时（`vci_bridge::uds::Tester` 就是这么做的）。
///
/// 典型用法：
///
/// ```ignore
/// let first = sender.start(&payload)?;      // 单帧，或首帧（之后等 FC）
/// send(first);
/// // 收到 FC 后：
/// if sender.on_fc(flow, block, st_min) == FcOutcome::Continue {
///     while let TxStep::Frame(f) = sender.next_frame() { send(f); }
/// }
/// ```
#[derive(Clone)]
pub struct Sender {
    buf: [u8; FF_MAX_LEN],
    total: usize,
    offset: usize,
    next_seq: u8,
    block: u8,
    in_block: u8,
    st_min: u8,
    /// 填充字节（单帧 / 续帧尾部；默认 [`PAD`]，可改 `0x00`）。
    pad: u8,
    waiting_fc: bool,
    done: bool,
    overflow: bool,
}

impl Sender {
    /// 新建（空闲态）。
    pub const fn new() -> Self {
        Self {
            buf: [0u8; FF_MAX_LEN],
            total: 0,
            offset: 0,
            next_seq: 1,
            block: 0,
            in_block: 0,
            st_min: 0,
            pad: PAD,
            waiting_fc: false,
            done: true,
            overflow: false,
        }
    }

    /// 设置填充字节（`0x00` 或 `0xCC` 常见；对下一次 [`start`](Self::start) 生效）。
    pub fn set_pad(&mut self, pad: u8) {
        self.pad = pad;
    }

    /// 当前填充字节。
    pub fn pad(&self) -> u8 {
        self.pad
    }

    /// 开始发一条报文：返回要发的第一帧（单帧或首帧）。
    ///
    /// 空载荷或超过 [`FF_MAX_LEN`] 返回 `None`（状态不动）。
    pub fn start(&mut self, payload: &[u8]) -> Option<[u8; 8]> {
        if payload.is_empty() || payload.len() > FF_MAX_LEN {
            return None;
        }
        let mut out = [0u8; 8];
        self.overflow = false;
        self.block = 0;
        self.in_block = 0;
        self.st_min = 0;
        self.total = payload.len();
        if payload.len() <= SF_MAX {
            // 单帧：一帧发完，不需要 FC。
            encode_single_pad(payload, self.pad, &mut out)?;
            self.offset = payload.len();
            self.waiting_fc = false;
            self.done = true;
            return Some(out);
        }
        self.buf[..payload.len()].copy_from_slice(payload);
        encode_first(payload.len(), &payload[..6], &mut out)?;
        self.offset = 6;
        self.next_seq = 1;
        self.waiting_fc = true;
        self.done = false;
        Some(out)
    }

    /// 多帧发送是否还在进行（已发完或被 OVERFLOW 中止后为 `false`）。
    pub fn is_active(&self) -> bool {
        !self.done && !self.overflow
    }

    /// 是否在等接收方 FC。
    pub fn waiting_fc(&self) -> bool {
        self.waiting_fc && self.is_active()
    }

    /// 是否被 OVERFLOW 中止。
    pub fn is_overflow(&self) -> bool {
        self.overflow
    }

    /// 当前 FC 给的最小间隔字节（用 [`st_min_ms`] 换算）。
    pub fn st_min(&self) -> u8 {
        self.st_min
    }

    /// 已发 / 总长（字节）。
    pub fn progress(&self) -> (usize, usize) {
        (self.offset, self.total)
    }

    /// 收到流控帧。
    pub fn on_fc(&mut self, flow: u8, block: u8, st_min: u8) -> FcOutcome {
        if !self.waiting_fc || !self.is_active() {
            return FcOutcome::Ignored;
        }
        match flow {
            fs::CTS => {
                self.block = block;
                self.in_block = 0;
                self.st_min = st_min;
                self.waiting_fc = false;
                FcOutcome::Continue
            }
            fs::WAIT => FcOutcome::Wait,
            fs::OVERFLOW => {
                self.overflow = true;
                self.waiting_fc = false;
                FcOutcome::Overflow
            }
            _ => FcOutcome::Ignored,
        }
    }

    /// 取下一帧（续帧）。
    ///
    /// 在等 FC、一个块发完、或已经发完时返回 [`TxStep::Wait`] / [`TxStep::Done`]。
    /// 调用方每拿到一个 `Frame` 应根据 [`st_min_ms`] 决定下一帧要不要等。
    pub fn next_frame(&mut self) -> TxStep {
        if !self.is_active() {
            return TxStep::Done;
        }
        if self.waiting_fc {
            return TxStep::Wait;
        }
        if self.block != 0 && self.in_block >= self.block {
            // 一个块发完，等接收方的下一个 FC。
            self.waiting_fc = true;
            return TxStep::Wait;
        }
        let n = (self.total - self.offset).min(SF_MAX);
        let mut out = [0u8; 8];
        // n 恒 >= 1（is_active 保证 offset < total），这里只是兜底断言
        let written = encode_consecutive_pad(
            self.next_seq,
            &self.buf[self.offset..self.offset + n],
            self.pad,
            &mut out,
        );
        debug_assert_eq!(written, Some(8));
        self.offset += n;
        self.next_seq = (self.next_seq + 1) & 0x0F;
        self.in_block = self.in_block.saturating_add(1);
        if self.offset >= self.total {
            self.done = true;
        }
        TxStep::Frame(out)
    }

    /// 中止当前传输（超时 / 取消 / 被新请求顶掉）。
    pub fn cancel(&mut self) {
        self.done = true;
        self.waiting_fc = false;
        self.overflow = false;
        self.total = 0;
        self.offset = 0;
    }
}

impl Default for Sender {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for Sender {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sender")
            .field("total", &self.total)
            .field("offset", &self.offset)
            .field("waiting_fc", &self.waiting_fc)
            .field("done", &self.done)
            .field("overflow", &self.overflow)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn single_frame_roundtrip() {
        let mut buf = [0u8; 8];
        let payload = [0x22u8, 0xF1, 0x90];
        assert_eq!(encode_single(&payload, &mut buf), Some(8));
        assert_eq!(&buf[..4], &[0x03, 0x22, 0xF1, 0x90]);
        assert_eq!(&buf[4..], &[PAD; 4]);

        match parse(&buf) {
            Some(Frame::Single(p)) => assert_eq!(p, &payload),
            other => panic!("应该是单帧，实际 {other:?}"),
        }
    }

    #[test]
    fn single_frame_rejects_bad_length() {
        // 长度 0 非法
        assert_eq!(parse(&[0x00, 0, 0, 0, 0, 0, 0, 0]), None);
        // 长度 8 超过 SF_MAX
        assert_eq!(parse(&[0x08, 0, 0, 0, 0, 0, 0, 0]), None);
        // 数据不够
        assert_eq!(parse(&[0x03, 0x22, 0xF1]), None);
    }

    #[test]
    fn first_frame_parse_and_encode() {
        let mut buf = [0u8; 8];
        // 长度 0x0123 = 291，数据 6 字节
        assert_eq!(encode_first(0x0123, &[1, 2, 3, 4, 5, 6], &mut buf), Some(8));
        assert_eq!(&buf[..2], &[0x11, 0x23]);
        assert_eq!(&buf[2..8], &[1, 2, 3, 4, 5, 6]);

        match parse(&buf) {
            Some(Frame::First { len, data }) => {
                assert_eq!(len, 0x0123);
                assert_eq!(data, &[1, 2, 3, 4, 5, 6]);
            }
            other => panic!("应该是首帧，实际 {other:?}"),
        }
    }

    #[test]
    fn first_frame_rejects_small_len() {
        // len <= SF_MAX 应该用单帧，不是首帧
        let mut buf = [0u8; 8];
        assert_eq!(encode_first(7, &[0; 6], &mut buf), None);
        assert_eq!(parse(&[0x10, 0x07, 0, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn consecutive_frame_parse() {
        let mut buf = [0u8; 8];
        assert_eq!(encode_consecutive(1, &[0xAA, 0xBB, 0xCC], &mut buf), Some(8));
        assert_eq!(buf[0], 0x21);
        assert_eq!(&buf[1..4], &[0xAA, 0xBB, 0xCC]);
        assert_eq!(&buf[4..], &[PAD; 4]);

        match parse(&buf) {
            Some(Frame::Consecutive { seq, data }) => {
                assert_eq!(seq, 1);
                // CF 没有长度字段，parse 原样给出 7 个数据字节（含末尾 PAD）。
                // 截掉填充是重组器按「首帧声明的总长」做的——本例第 3 字节
                // 恰好等于 PAD（0xCC），也印证了不能按 PAD 值裁剪。
                assert_eq!(data, &[0xAA, 0xBB, 0xCC, PAD, PAD, PAD, PAD]);
            }
            other => panic!("应该是续帧，实际 {other:?}"),
        }
    }

    #[test]
    fn flow_control_parse() {
        let mut buf = [0u8; 8];
        let n = encode_flow(fs::CTS, 0, 0, &mut buf);
        assert_eq!(n, 8);
        assert_eq!(&buf[..3], &[0x30, 0x00, 0x00]);

        match parse(&buf) {
            Some(Frame::FlowControl {
                flow,
                block,
                st_min,
            }) => {
                assert_eq!(flow, fs::CTS);
                assert_eq!(block, 0);
                assert_eq!(st_min, 0);
            }
            other => panic!("应该是流控帧，实际 {other:?}"),
        }
    }

    #[test]
    fn reassemble_ten_bytes() {
        // 10 字节报文：首帧 6 字节 + 续帧 4 字节
        let payload: [u8; 10] = [0x62, 0xF1, 0x90, 1, 2, 3, 4, 5, 6, 7];
        let mut r = Reassembler::new();

        let mut f = [0u8; 8];
        assert_eq!(encode_first(10, &payload[..6], &mut f), Some(8));
        assert_eq!(r.on_frame(&f), Outcome::Started { len: 10 });
        assert!(r.is_active());
        assert_eq!(r.progress(), (6, 10));

        assert_eq!(encode_consecutive(1, &payload[6..], &mut f), Some(8));
        assert_eq!(r.on_frame(&f), Outcome::Complete);
        assert!(!r.is_active());
        assert_eq!(r.payload(), &payload);
    }

    #[test]
    fn reassemble_20_bytes_two_consecutive() {
        // 20 字节：6 + 7 + 7
        let payload: [u8; 20] = core::array::from_fn(|i| i as u8);
        let mut r = Reassembler::new();
        let mut f = [0u8; 8];

        encode_first(20, &payload[..6], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Started { len: 20 });

        encode_consecutive(1, &payload[6..13], &mut f).unwrap();
        assert_eq!(
            r.on_frame(&f),
            Outcome::Progress {
                received: 13,
                expected: 20
            }
        );

        encode_consecutive(2, &payload[13..], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Complete);
        assert_eq!(r.payload(), &payload);
    }

    #[test]
    fn wrong_sequence_aborts_session() {
        let payload: [u8; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        let mut r = Reassembler::new();
        let mut f = [0u8; 8];

        encode_first(10, &payload[..6], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Started { len: 10 });

        // 序号应该是 1，喂 2 → 丢弃并结束会话
        encode_consecutive(2, &payload[6..], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Ignored);
        assert!(!r.is_active());
    }

    #[test]
    fn consecutive_without_first_is_ignored() {
        let mut r = Reassembler::new();
        let mut f = [0u8; 8];
        encode_consecutive(1, &[1, 2, 3], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Ignored);
    }

    #[test]
    fn sequence_wraps_after_15() {
        // 序号 1..=15 之后回绕到 0
        let mut r = Reassembler::new();
        let mut f = [0u8; 8];
        // 总长 = 6 + 15*7 + 1 = 112
        let len = 6 + 15 * 7 + 1;
        encode_first(len, &[0u8; 6], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Started { len });

        for seq in 1..=15u8 {
            encode_consecutive(seq, &[seq; 7], &mut f).unwrap();
            let o = r.on_frame(&f);
            if seq == 15 {
                assert_eq!(
                    o,
                    Outcome::Progress {
                        received: 6 + 15 * 7,
                        expected: len
                    }
                );
            }
        }
        // 回绕到 0
        encode_consecutive(0, &[0xEE], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Complete);
        assert_eq!(r.payload().len(), len);
    }

    #[test]
    fn last_consecutive_extra_bytes_are_truncated() {
        // 报文 9 字节：首帧 6 + 续帧应只取 3 字节，多出来的填充不算
        let payload: [u8; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        let mut r = Reassembler::new();
        let mut f = [0u8; 8];
        encode_first(9, &payload[..6], &mut f).unwrap();
        r.on_frame(&f);
        encode_consecutive(1, &[7, 8, 9, 0xCC, 0xCC, 0xCC, 0xCC], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Complete);
        assert_eq!(r.payload(), &payload);
    }

    #[test]
    fn new_first_frame_replaces_old_session() {
        let mut r = Reassembler::new();
        let mut f = [0u8; 8];
        encode_first(20, &[0u8; 6], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Started { len: 20 });
        // 又来一个首帧，直接顶掉
        encode_first(10, &[1; 6], &mut f).unwrap();
        assert_eq!(r.on_frame(&f), Outcome::Started { len: 10 });
        assert_eq!(r.progress(), (6, 10));
    }

    #[test]
    fn obd_id_ranges() {
        assert!(is_obd_id(0x7DF));
        assert!(is_obd_id(0x7E0));
        assert!(is_obd_id(0x7E7));
        assert!(is_obd_id(0x7E8));
        assert!(is_obd_id(0x7EF));
        // 边界外
        assert!(!is_obd_id(0x7DE));
        assert!(!is_obd_id(0x7F0));
        assert!(!is_obd_id(0x18DA_00F1));
    }

    // ---------------- 发送侧（Sender） ----------------

    #[test]
    fn sender_single_frame_short_circuits() {
        let mut s = Sender::new();
        let first = s.start(&[0x02, 0x3E, 0x00]).unwrap();
        assert_eq!(&first[..4], &[0x03, 0x02, 0x3E, 0x00]);
        assert_eq!(&first[4..], &[PAD; 4]);
        assert!(!s.is_active());
        assert_eq!(s.next_frame(), TxStep::Done);
        // 空载荷 / 超长都拒绝，且不破坏已有状态
        assert!(s.start(&[]).is_none());
        assert!(s.start(&[0u8; FF_MAX_LEN + 1]).is_none());
    }

    #[test]
    fn sender_multiframe_emits_ff_then_waits_for_fc() {
        let payload: Vec<u8> = (0u8..20).collect();
        let mut s = Sender::new();
        let ff = s.start(&payload).unwrap();
        assert_eq!(ff[0], 0x10);
        assert_eq!(ff[1], 0x14); // 20 字节
        assert_eq!(&ff[2..8], &payload[..6]);
        assert!(s.is_active());
        assert!(s.waiting_fc());
        // 没收到 FC 之前不出续帧
        assert_eq!(s.next_frame(), TxStep::Wait);

        // FC：CTS / BS=0 / STmin=0
        assert_eq!(s.on_fc(fs::CTS, 0, 0), FcOutcome::Continue);
        assert!(!s.waiting_fc());
        match s.next_frame() {
            TxStep::Frame(f) => {
                assert_eq!(f[0], 0x21);
                assert_eq!(&f[1..8], &payload[6..13]);
            }
            other => panic!("应该是续帧，实际 {other:?}"),
        }
        match s.next_frame() {
            TxStep::Frame(f) => {
                assert_eq!(f[0], 0x22);
                assert_eq!(&f[1..8], &payload[13..20]);
            }
            other => panic!("应该是续帧，实际 {other:?}"),
        }
        assert!(!s.is_active());
        assert_eq!(s.next_frame(), TxStep::Done);
        // 发完后不再接受 FC
        assert_eq!(s.on_fc(fs::CTS, 0, 0), FcOutcome::Ignored);
    }

    #[test]
    fn sender_last_consecutive_pads_tail() {
        let payload: Vec<u8> = (0u8..15).collect();
        let mut s = Sender::new();
        s.start(&payload).unwrap();
        assert_eq!(s.on_fc(fs::CTS, 0, 0), FcOutcome::Continue);
        assert!(matches!(s.next_frame(), TxStep::Frame(_)));
        match s.next_frame() {
            TxStep::Frame(f) => {
                assert_eq!(f[0], 0x22);
                assert_eq!(&f[1..3], &payload[13..15]);
                assert_eq!(&f[3..8], &[PAD; 5]);
            }
            other => panic!("应该是续帧，实际 {other:?}"),
        }
        assert!(!s.is_active());
    }

    #[test]
    fn sender_sequence_wraps_after_15() {
        // 6 + 7*16 = 118 字节 → 16 个续帧，序号 1..=15 后回绕到 0
        let payload: Vec<u8> = (0u8..118).collect();
        let mut s = Sender::new();
        assert_eq!(s.start(&payload).unwrap()[0], 0x10);
        assert_eq!(s.on_fc(fs::CTS, 0, 0), FcOutcome::Continue);
        let mut seqs = Vec::new();
        loop {
            match s.next_frame() {
                TxStep::Frame(f) => seqs.push(f[0] & 0x0F),
                TxStep::Done => break,
                TxStep::Wait => panic!("BS=0 不该等 FC"),
            }
        }
        assert_eq!(seqs.len(), 16);
        assert_eq!(seqs[0], 1);
        assert_eq!(seqs[14], 15);
        assert_eq!(seqs[15], 0);
    }

    #[test]
    fn sender_honours_block_size() {
        // 25 字节：FF 6 + CF1 7 + CF2 7 + CF3 5
        let payload: Vec<u8> = (0u8..25).collect();
        let mut s = Sender::new();
        s.start(&payload).unwrap();
        // BS=2：发两帧后续帧后要等下一个 FC
        assert_eq!(s.on_fc(fs::CTS, 2, 0), FcOutcome::Continue);
        assert!(matches!(s.next_frame(), TxStep::Frame(_)));
        assert!(matches!(s.next_frame(), TxStep::Frame(_)));
        assert_eq!(s.next_frame(), TxStep::Wait);
        assert!(s.waiting_fc());
        // WAIT：继续等
        assert_eq!(s.on_fc(fs::WAIT, 0, 0), FcOutcome::Wait);
        assert!(s.waiting_fc());
        assert_eq!(s.next_frame(), TxStep::Wait);
        // 再次 CTS：把最后一帧发完
        assert_eq!(s.on_fc(fs::CTS, 0, 0), FcOutcome::Continue);
        assert!(matches!(s.next_frame(), TxStep::Frame(_)));
        assert!(!s.is_active());
    }

    #[test]
    fn sender_overflow_aborts() {
        let payload: Vec<u8> = (0u8..20).collect();
        let mut s = Sender::new();
        s.start(&payload).unwrap();
        assert_eq!(s.on_fc(fs::OVERFLOW, 0, 0), FcOutcome::Overflow);
        assert!(s.is_overflow());
        assert!(!s.is_active());
        assert_eq!(s.next_frame(), TxStep::Done);
    }

    #[test]
    fn sender_cancel_resets() {
        let payload: Vec<u8> = (0u8..20).collect();
        let mut s = Sender::new();
        s.start(&payload).unwrap();
        s.on_fc(fs::CTS, 0, 0);
        let _ = s.next_frame();
        s.cancel();
        assert!(!s.is_active());
        assert!(!s.is_overflow());
        assert_eq!(s.next_frame(), TxStep::Done);
        // 取消后能重新发新报文
        assert!(s.start(&[0x02, 0x3E, 0x00]).is_some());
    }

    #[test]
    fn st_min_mapping() {
        assert_eq!(st_min_ms(0), 0);
        assert_eq!(st_min_ms(10), 10);
        assert_eq!(st_min_ms(0x7F), 127);
        // 100~900 µs：低于毫秒粒度按 0
        assert_eq!(st_min_ms(0xF1), 0);
        assert_eq!(st_min_ms(0xF9), 0);
        // 保留值按最大值
        assert_eq!(st_min_ms(0x80), 127);
        assert_eq!(st_min_ms(0xFF), 127);
    }

    #[test]
    fn sender_pad_byte_is_configurable() {
        // 单帧：3 字节载荷 + 4 字节 tail
        let mut s = Sender::new();
        assert_eq!(s.pad(), PAD);
        s.set_pad(0x00);
        assert_eq!(s.pad(), 0x00);
        let sf = s.start(&[0x02, 0x3E, 0x00]).unwrap();
        assert_eq!(&sf[..4], &[0x03, 0x02, 0x3E, 0x00]);
        assert_eq!(&sf[4..], &[0x00; 4]);

        // 续帧：15 字节 → 最后一帧 2 字节 + 5 字节 tail
        let payload: Vec<u8> = (0u8..15).collect();
        s.start(&payload).unwrap();
        assert_eq!(s.on_fc(fs::CTS, 0, 0), FcOutcome::Continue);
        assert!(matches!(s.next_frame(), TxStep::Frame(_)));
        match s.next_frame() {
            TxStep::Frame(f) => {
                assert_eq!(f[0], 0x22);
                assert_eq!(&f[1..3], &payload[13..15]);
                assert_eq!(&f[3..8], &[0x00; 5]);
            }
            other => panic!("应该是续帧，实际 {other:?}"),
        }
    }

    #[test]
    fn obd29_id_helpers() {
        assert!(is_obd29_id(0x18DA_00F1));
        assert!(is_obd29_id(0x18DA_F100));
        assert!(!is_obd29_id(0x18FE_F100));
        assert!(!is_obd29_id(0x7E8));
        // 对端 = 交换末两字节
        assert_eq!(obd29_peer(0x18DA_F100), Some(0x18DA_00F1));
        assert_eq!(obd29_peer(0x18DA_00F1), Some(0x18DA_F100));
        assert_eq!(obd29_peer(0x18FE_F100), None);
    }
}
