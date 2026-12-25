//! K 线：KW1281 / KWP2000（ISO 14230）帧格式与校验。
//!
//! 板子上 K 线走 **UART4（PC10 = TX，PC11 = RX）** + **L9637D** 收发器，
//! 支持 4800 / 9600 两档（`docs/PROTOCOLS.md` §2）。
//!
//! ## 这一层做什么、不做什么
//!
//! 做：帧头解析、校验和、长度提取。
//! 不做：5 波特初始化（fast init）。
//!
//! 原因：5 波特 = 每比特 200ms，普通 UART 产生不出来，
//! 必须用 GPIO 位碰撞（或者在极低频下硬凑）。这属于固件层的活，
//! 而且不同 ECU 的握手字节有差异，需要拿实车报文核对后再定，
//! 写死在协议库里反而容易误导。时序常量放在 [`FAST_INIT`] 里备用。
//!
//! ## KWP2000 帧格式
//!
//! ```text
//! +--------+--------+--------+--------+------+----------+
//! | format | target | source | [len]  | data | checksum |
//! +--------+--------+--------+--------+------+----------+
//!   1        1        1        0/1      N       1
//! ```
//!
//! `format` 字节：`bit7..6 = 10`，`bit5 = 0`（无地址扩展），
//! `bit4..0` = 数据长度；为 0 时后面跟一个长度字节。
//!
//! 校验和 = 除校验字节外所有字节的 8 位累加和（模 256）。
//! ⚠️ 这一点各厂商实现有差异（有的用补码），
//! 拿到实车报文后请用 [`checksum_valid`] 验证，再决定是否要改。

/// KW1281 常用波特率。
pub const KW1281_BAUD: u32 = 9600;
/// KW1281 的另一档（部分日系/韩系车）。
pub const KW1281_BAUD_LOW: u32 = 4800;
/// KWP2000 常用波特率（ISO 14230 默认 10400）。
pub const KWP2000_BAUD: u32 = 10_400;

/// 5 波特初始化的时序参数。
///
/// 每比特 200ms，起始位为 0（拉低 200ms），停止位为 1。
pub mod fast_init {
    /// 5 波特的比特周期（微秒）。
    pub const BIT_US: u32 = 200_000;
    /// 初始化前把 K 线拉低的时间（微秒）。
    pub const PREAMBLE_US: u32 = 300_000;
    /// 发起初始化用的地址字节（发动机控制器）。
    pub const ADDRESS_BYTE: u8 = 0x33;
    /// 等待 ECU 首字节的超时（微秒）。
    pub const RESPONSE_TIMEOUT_US: u32 = 50_000;
}

/// KWP2000 帧头。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// 格式字节原值。
    pub format: u8,
    /// 目标地址。
    pub target: u8,
    /// 源地址。
    pub source: u8,
    /// 数据长度。
    pub data_len: usize,
    /// 数据区在整帧中的起始偏移。
    pub data_offset: usize,
    /// 是否带独立的长度字节。
    pub has_length_byte: bool,
}

impl Header {
    /// 解析帧头。帧不完整返回 `None`。
    pub fn parse(frame: &[u8]) -> Option<Self> {
        if frame.len() < 4 {
            return None;
        }
        let format = frame[0];
        // 必须形如 10xxxxxx
        if format & 0xC0 != 0x80 {
            return None;
        }
        let short_len = (format & 0x1F) as usize;
        let has_length_byte = short_len == 0;
        let data_offset = if has_length_byte { 4 } else { 3 };
        if frame.len() < data_offset {
            return None;
        }
        let data_len = if has_length_byte { frame[3] as usize } else { short_len };
        Some(Self {
            format,
            target: frame[1],
            source: frame[2],
            data_len,
            data_offset,
            has_length_byte,
        })
    }

    /// 整帧长度（含校验字节）。
    pub fn frame_len(&self) -> usize {
        self.data_offset + self.data_len + 1
    }
}

/// 计算校验和（除校验字节外所有字节之和，模 256）。
pub fn checksum_of(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

/// 校验整帧。
pub fn checksum_valid(frame: &[u8]) -> bool {
    if frame.len() < 2 {
        return false;
    }
    let (body, ck) = frame.split_at(frame.len() - 1);
    checksum_of(body) == ck[0]
}

/// 取数据区。
pub fn data_of(frame: &[u8]) -> &[u8] {
    match Header::parse(frame) {
        Some(h) => {
            let end = (h.data_offset + h.data_len).min(frame.len());
            &frame[h.data_offset..end]
        }
        None => &[],
    }
}

/// 是否像一个合法的 KWP2000 帧（长度自洽 + 校验通过）。
pub fn is_valid_frame(frame: &[u8]) -> bool {
    let Some(h) = Header::parse(frame) else {
        return false;
    };
    frame.len() == h.frame_len() && checksum_valid(frame)
}

/// 单帧捕获上限。
///
/// KWP2000 的长格式理论上能到 260 字节，但那要 260 字节的缓冲，
/// 在 64 KB RAM 的板子上跟 CAN 上行通道抢地方不划算。
/// 实车常见的诊断帧（读故障码、读数据流）都在 16 字节以内，64 足够；
/// 超长的帧会被截断并置 [`crate::link::bus_flags::TRUNCATED`]。
pub const CAPTURE_MAX: usize = 64;

/// 组好的帧。
///
/// `flags` 见 [`crate::link::bus_flags`]：校验通过 / 校验失败 / 被截断。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// 校验与截断标志。
    pub flags: u8,
    /// 有效字节数。
    pub len: u8,
    /// 原始字节（含校验字节），`data[len..]` 恒为 0。
    pub data: [u8; CAPTURE_MAX],
}

impl Frame {
    /// 有效字节切片。
    pub fn as_bytes(&self) -> &[u8] {
        &self.data[..self.len as usize]
    }

    /// 校验是否通过。
    pub fn checksum_ok(&self) -> bool {
        self.flags & crate::link::bus_flags::CHECKSUM_OK != 0
    }

    /// 是否被截断。
    pub fn is_truncated(&self) -> bool {
        self.flags & crate::link::bus_flags::TRUNCATED != 0
    }

    /// 帧头。
    pub fn header(&self) -> Option<Header> {
        Header::parse(self.as_bytes())
    }
}

/// 字节流组帧器。
///
/// K 线的帧长写在帧头里，所以**不需要量字节间隔**，收到足够字节就出帧。
/// 这一点跟 J1708（[`crate::j1708::Assembler`]）正好相反。
///
/// ```
/// use vci_core::kline;
///
/// let mut asm = kline::Assembler::new();
/// let mut got = None;
/// for b in [0x83u8, 0x33, 0xF1, 0x01, 0x02, 0x03, 0xAD] {
///     if let Some(f) = asm.push(b) {
///         got = Some(f);
///     }
/// }
/// let f = got.unwrap();
/// assert!(f.checksum_ok());
/// assert_eq!(f.header().unwrap().target, 0x33);
/// ```
pub struct Assembler {
    buf: [u8; CAPTURE_MAX],
    len: usize,
    /// 0 = 长度还没定（在等长度字节）；否则是整帧长度（含校验字节）。
    expect: usize,
}

impl Assembler {
    /// 新建组帧器。
    pub const fn new() -> Self {
        Self {
            buf: [0u8; CAPTURE_MAX],
            len: 0,
            expect: 0,
        }
    }

    /// 丢掉半截帧。
    pub fn reset(&mut self) {
        self.len = 0;
        self.expect = 0;
    }

    /// 喂一个字节。
    ///
    /// 返回 `Some(Frame)` 表示刚拼完一帧。
    ///
    /// 帧首不是 `10xxxxxx` 的字节一律丢弃——那可能是 5 波特初始化的地址字节，
    /// 也可能是总线噪声，都不该进组帧器。
    pub fn push(&mut self, byte: u8) -> Option<Frame> {
        if self.len == 0 && byte & 0xC0 != 0x80 {
            return None;
        }

        if self.len >= self.buf.len() {
            // 理论上到不了（expect 会先触发），防御性处理
            self.reset();
            return None;
        }

        self.buf[self.len] = byte;
        self.len += 1;

        if self.expect == 0 {
            let short = (self.buf[0] & 0x1F) as usize;
            if short != 0 {
                self.expect = 3 + short + 1;
            } else if self.len >= 4 {
                // 长度字节到了，现在才知道整帧多长
                self.expect = 4 + self.buf[3] as usize + 1;
            }
        }

        if self.expect != 0 && self.len >= self.expect {
            return Some(self.take(false));
        }
        None
    }

    /// 空闲超时收尾。
    ///
    /// 对端发了一半就断线时，组帧器会一直等剩下的字节。
    /// 调用方在若干毫秒没有新字节时调这个，把半截帧作为截断帧上报。
    pub fn flush(&mut self) -> Option<Frame> {
        if self.len == 0 {
            return None;
        }
        Some(self.take(true))
    }

    fn take(&mut self, truncated: bool) -> Frame {
        let len = self.len.min(CAPTURE_MAX);
        let mut f = Frame {
            flags: 0,
            len: len as u8,
            data: [0u8; CAPTURE_MAX],
        };
        f.data[..len].copy_from_slice(&self.buf[..len]);

        if checksum_valid(&f.data[..len]) {
            f.flags |= crate::link::bus_flags::CHECKSUM_OK;
        } else {
            f.flags |= crate::link::bus_flags::CHECKSUM_BAD;
        }
        if truncated {
            f.flags |= crate::link::bus_flags::TRUNCATED;
        }

        self.reset();
        f
    }
}

impl Default for Assembler {
    fn default() -> Self {
        Self::new()
    }
}

/// 构造一帧 KWP2000。
///
/// 返回写入 `out` 的字节数；缓冲区不够返回 `None`。
pub fn build(target: u8, source: u8, data: &[u8], out: &mut [u8]) -> Option<usize> {
    if data.len() > 31 {
        return None;
    }
    let total = 4 + data.len() + 1;
    if out.len() < total {
        return None;
    }

    // 上面的长度检查已经保证 data.len() <= 31，
    // 所以长度总能塞进 format 字节，不需要独立的长度字节。
    out[0] = 0x80 | (data.len() as u8);
    out[1] = target;
    out[2] = source;
    out[3..3 + data.len()].copy_from_slice(data);
    let ck = checksum_of(&out[..3 + data.len()]);
    out[3 + data.len()] = ck;
    Some(3 + data.len() + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_then_parse() {
        let mut buf = [0u8; 64];
        let n = build(0x33, 0xF1, &[0x01, 0x02, 0x03], &mut buf).unwrap();
        assert_eq!(n, 7);

        let h = Header::parse(&buf[..n]).unwrap();
        assert_eq!(h.target, 0x33);
        assert_eq!(h.source, 0xF1);
        assert_eq!(h.data_len, 3);
        assert!(!h.has_length_byte);
        assert_eq!(data_of(&buf[..n]), &[0x01, 0x02, 0x03]);
        assert!(is_valid_frame(&buf[..n]));
    }

    #[test]
    fn rejects_bad_format_byte() {
        // bit7..6 不是 10
        assert!(Header::parse(&[0x40, 0x33, 0xF1, 0x00]).is_none());
    }

    #[test]
    fn detects_checksum_error() {
        let mut buf = [0u8; 64];
        let n = build(0x33, 0xF1, &[0xAA], &mut buf).unwrap();
        buf[n - 1] ^= 0x01;
        assert!(!checksum_valid(&buf[..n]));
        assert!(!is_valid_frame(&buf[..n]));
    }

    #[test]
    fn long_data_uses_length_byte() {
        // 手工构造一个带长度字节的帧：format = 0x80（长度位为 0）
        let data = [0u8; 40];
        let mut frame = std::vec::Vec::new();
        frame.push(0x80u8);
        frame.push(0x33);
        frame.push(0xF1);
        frame.push(data.len() as u8);
        frame.extend_from_slice(&data);
        let ck = checksum_of(&frame);
        frame.push(ck);

        let h = Header::parse(&frame).unwrap();
        assert!(h.has_length_byte);
        assert_eq!(h.data_len, 40);
        assert_eq!(h.frame_len(), frame.len());
        assert!(is_valid_frame(&frame));
    }

    #[test]
    fn build_rejects_oversized_data() {
        let mut buf = [0u8; 128];
        assert!(build(0x33, 0xF1, &[0u8; 32], &mut buf).is_none());
    }

    #[test]
    fn assembler_short_frame() {
        let mut frame = std::vec::Vec::new();
        frame.extend_from_slice(&[0x83u8, 0x33, 0xF1, 0x01, 0x02, 0x03]);
        let ck = checksum_of(&frame);
        frame.push(ck);

        let mut asm = Assembler::new();
        let mut got = None;
        for &b in &frame {
            if let Some(f) = asm.push(b) {
                got = Some(f);
            }
        }
        let f = got.expect("should assemble");
        assert_eq!(f.len as usize, frame.len());
        assert_eq!(f.as_bytes(), &frame[..]);
        assert!(f.checksum_ok());
        assert!(!f.is_truncated());
        assert_eq!(f.header().unwrap().target, 0x33);
    }

    #[test]
    fn assembler_length_byte_frame() {
        let data = [0xAAu8; 20];
        let mut frame = std::vec::Vec::new();
        frame.push(0x80u8);
        frame.push(0x33);
        frame.push(0xF1);
        frame.push(data.len() as u8);
        frame.extend_from_slice(&data);
        let ck = checksum_of(&frame);
        frame.push(ck);

        let mut asm = Assembler::new();
        let mut got = None;
        for &b in &frame {
            if let Some(f) = asm.push(b) {
                got = Some(f);
            }
        }
        let f = got.expect("should assemble");
        assert_eq!(f.len as usize, frame.len());
        assert!(f.checksum_ok());
        assert_eq!(f.header().unwrap().data_len, 20);
    }

    #[test]
    fn assembler_rejects_noise() {
        let mut asm = Assembler::new();
        // 0x33 是 5 波特初始化的地址字节，不是帧头
        assert!(asm.push(0x33).is_none());
        assert!(asm.push(0x00).is_none());
        assert!(asm.push(0xFF).is_none());
        assert!(asm.push(0x40).is_none());
    }

    #[test]
    fn assembler_flush_marks_truncated() {
        let mut asm = Assembler::new();
        assert!(asm.push(0x83).is_none());
        assert!(asm.push(0x33).is_none());
        let f = asm.flush().expect("half frame");
        assert!(f.is_truncated());
        assert_eq!(f.len, 2);
        // 收尾后状态归零
        assert!(asm.flush().is_none());
    }

    #[test]
    fn assembler_flags_bad_checksum() {
        let mut frame = std::vec::Vec::new();
        frame.extend_from_slice(&[0x81u8, 0x33, 0xF1, 0x00]);
        let ck = checksum_of(&frame);
        frame.push(ck ^ 0xFF);

        let mut asm = Assembler::new();
        let mut got = None;
        for &b in &frame {
            if let Some(f) = asm.push(b) {
                got = Some(f);
            }
        }
        let f = got.expect("should assemble even with bad checksum");
        assert!(!f.checksum_ok());
        assert_eq!(f.flags & crate::link::bus_flags::CHECKSUM_BAD, crate::link::bus_flags::CHECKSUM_BAD);
    }

    #[test]
    fn assembler_back_to_back_frames() {
        let mut f1 = std::vec::Vec::new();
        f1.extend_from_slice(&[0x81u8, 0x33, 0xF1, 0x01]);
        let c1 = checksum_of(&f1);
        f1.push(c1);

        let mut f2 = std::vec::Vec::new();
        f2.extend_from_slice(&[0x81u8, 0x33, 0xF1, 0x02]);
        let c2 = checksum_of(&f2);
        f2.push(c2);

        let mut asm = Assembler::new();
        let mut out = std::vec::Vec::new();
        for &b in f1.iter().chain(f2.iter()) {
            if let Some(f) = asm.push(b) {
                out.push(f);
            }
        }
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].as_bytes(), &f1[..]);
        assert_eq!(out[1].as_bytes(), &f2[..]);
    }
}