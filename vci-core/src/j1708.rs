//! SAE J1708 / J1587：字节流组帧与校验。
//!
//! J1708 是**没有硬件帧边界**的协议：一条 9600bps 总线上，
//! 帧与帧之间靠"至少 2 个字节时间的空闲"来分隔。
//! 所以接收端只能靠**字节间超时**切帧——这也是本模块存在的意义。
//!
//! ## 帧格式
//!
//! ```text
//! +------+------+----------------+----------+
//! |  MID |  PID |  data (0..18)  | checksum |
//! +------+------+----------------+----------+
//!   1      1           0..18          1
//! ```
//!
//! - 总长 3..=21 字节（含校验）
//! - 校验 = 前面所有字节的 8 位累加和的**补码**，
//!   因此"含校验字节在内全部相加"的结果低 8 位为 0
//! - PID = 0xFF 时是 PID19 格式，真正 PID 是 `0xFF00 | data[0]`
//!
//! ## 与 J1587 的关系
//!
//! J1587 复用同一套物理层和帧结构，只是 PID 语义不同
//! （J1587 的 MID 叫"源地址"，PID 叫"参数编号"）。
//! 帧层面两者通用，所以这里合在一个模块里。

/// 单帧最大字节数（含校验）。
pub const MAX_LEN: usize = 21;
/// 组帧缓冲区大小。留 3 字节余量，超长帧能被发现而不是一头撞墙。
pub const BUF_LEN: usize = 24;
/// 帧间空闲判定阈值（微秒）。
///
/// 9600bps 下一个字节约 1042µs，规范要求 ≥2 字节时间 ≈ 2083µs。
/// 取 1500µs 是为了容忍晶振误差和 USB 转接带来的抖动，
/// 同时不会把正常的字节间空隙误判成帧边界。
pub const FRAME_GAP_US: u32 = 1500;

/// 计算校验字节（补码和）。
///
/// `bytes` 是**不含**校验字节的部分。
pub fn checksum_of(bytes: &[u8]) -> u8 {
    let sum = bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    sum.wrapping_neg()
}

/// 校验一整帧（**含**校验字节）。
///
/// 正确实现下 `sum(frame) == 0`。空帧和单字节帧一律判错。
pub fn checksum_valid(frame: &[u8]) -> bool {
    if frame.len() < 3 {
        return false;
    }
    frame.iter().fold(0u8, |acc, &b| acc.wrapping_add(b)) == 0
}

/// 帧头信息。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// 消息标识符（J1587 里叫源地址）。
    pub mid: u8,
    /// 参数标识符。PID19 时是 `0xFF00 | byte2`。
    pub pid: u16,
    /// 是否 PID19 格式（PID 字节为 0xFF）。
    pub pid19: bool,
    /// 数据区长度（不含 MID / PID / 校验）。
    pub data_len: usize,
}

impl Header {
    /// 解析帧头。帧太短返回 `None`。
    pub fn parse(frame: &[u8]) -> Option<Self> {
        if frame.len() < 3 {
            return None;
        }
        let mid = frame[0];
        let pid_byte = frame[1];
        let pid19 = pid_byte == 0xFF;
        let (pid, data_off) = if pid19 {
            // PID19：真正的 PID 低字节在 data[0]
            if frame.len() < 4 {
                return None;
            }
            (0xFF00u16 | frame[2] as u16, 3usize)
        } else {
            (pid_byte as u16, 2usize)
        };
        // 去掉 MID、PID（PID19 还要去掉 PID 低字节）和校验字节
        let data_len = frame.len() - data_off - 1;
        Some(Self {
            mid,
            pid,
            pid19,
            data_len,
        })
    }
}

/// 数据区切片。
pub fn data_of(frame: &[u8]) -> &[u8] {
    match Header::parse(frame) {
        Some(h) => {
            let off = if h.pid19 { 3 } else { 2 };
            &frame[off..off + h.data_len]
        }
        None => &[],
    }
}

/// 组装后的完整帧。
///
/// `len` 是有效长度，`buf[..len]` 是原始字节（含校验）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub len: u8,
    pub buf: [u8; BUF_LEN],
}

impl Frame {
    /// 原始字节。
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len as usize]
    }

    /// 校验是否通过。
    pub fn checksum_ok(&self) -> bool {
        checksum_valid(self.as_bytes())
    }

    /// 帧头。
    pub fn header(&self) -> Option<Header> {
        Header::parse(self.as_bytes())
    }
}

/// 字节流组帧器。
///
/// 用法：
///
/// ```
/// use vci_core::j1708;
///
/// let mut asm = j1708::Assembler::new();
/// let frame = [0x18u8, 0xF0, 0x10, 0x20, 0xC8]; // MID PID data cksum
/// let mut done = None;
/// for (i, &b) in frame.iter().enumerate() {
///     // 第一个字节前面是长空闲，其余字节紧挨着
///     let gap = if i == 0 { 5000 } else { 0 };
///     if let Some(f) = asm.push(b, gap) {
///         done = Some(f);
///     }
/// }
/// let f = asm.flush().unwrap();
/// assert!(f.checksum_ok());
/// assert_eq!(f.header().unwrap().mid, 0x18);
/// ```
pub struct Assembler {
    buf: [u8; BUF_LEN],
    len: usize,
    /// 成功组出的帧数。
    pub frames: u32,
    /// 丢弃的坏帧数（超长 / 过短 / 校验错）。
    pub bad: u32,
}

impl Assembler {
    /// 新建组帧器。
    pub const fn new() -> Self {
        Self {
            buf: [0u8; BUF_LEN],
            len: 0,
            frames: 0,
            bad: 0,
        }
    }

    /// 喂一个字节。
    ///
    /// `gap_us` 是这个字节与**上一个字节**之间的间隔（微秒）。
    /// 从 UART 读出一整块数据时，块内字节填 0，块首字节填两次读取之间的真实间隔。
    ///
    /// 返回 `Some(Frame)` 表示刚拼完一帧。
    pub fn push(&mut self, byte: u8, gap_us: u32) -> Option<Frame> {
        // 长空闲 = 上一帧结束
        if gap_us >= FRAME_GAP_US && self.len > 0 {
            if let Some(f) = self.finish() {
                // 帧结束后这个字节属于下一帧
                self.start(byte);
                return Some(f);
            }
        }

        self.buf[self.len] = byte;
        self.len += 1;

        if self.len >= BUF_LEN {
            // 连 21 字节都不到就说明对端在发垃圾，整段丢弃
            self.bad = self.bad.wrapping_add(1);
            self.len = 0;
        }
        None
    }

    fn start(&mut self, byte: u8) {
        self.len = 0;
        self.buf[0] = byte;
        self.len = 1;
    }

    fn finish(&mut self) -> Option<Frame> {
        let len = self.len;
        self.len = 0;

        if !(3..=MAX_LEN).contains(&len) {
            self.bad = self.bad.wrapping_add(1);
            return None;
        }

        let mut buf = [0u8; BUF_LEN];
        buf[..len].copy_from_slice(&self.buf[..len]);
        self.frames = self.frames.wrapping_add(1);

        Some(Frame {
            len: len as u8,
            buf,
        })
    }

    /// 丢弃当前半成品（比如上层判定波特率不对）。
    pub fn reset(&mut self) {
        self.len = 0;
    }

    /// 强制结束当前帧。
    ///
    /// 用于"总线上再没有字节了，但最后一帧还挂在缓冲区里"的情况。
    /// 正常采集时不需要调用——帧间空闲会自然触发。
    pub fn flush(&mut self) -> Option<Frame> {
        if self.len == 0 {
            return None;
        }
        self.finish()
    }
}

impl Default for Assembler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一帧：MID + PID + data，自动补校验。
    fn make(mid: u8, pid: u8, data: &[u8]) -> std::vec::Vec<u8> {
        let mut v = std::vec::Vec::new();
        v.push(mid);
        v.push(pid);
        v.extend_from_slice(data);
        let ck = checksum_of(&v);
        v.push(ck);
        v
    }

    #[test]
    fn checksum_roundtrip() {
        let f = make(0x18, 0xF0, &[0x10, 0x20, 0x30]);
        assert!(checksum_valid(&f));
        assert_eq!(f.iter().fold(0u8, |a, &b| a.wrapping_add(b)), 0);
    }

    #[test]
    fn checksum_detects_single_bit_error() {
        let mut f = make(0x18, 0xF0, &[0x10, 0x20]);
        f[2] ^= 0x01;
        assert!(!checksum_valid(&f));
    }

    #[test]
    fn header_plain() {
        let f = make(0x18, 0xF0, &[1, 2, 3]);
        let h = Header::parse(&f).unwrap();
        assert_eq!(h.mid, 0x18);
        assert_eq!(h.pid, 0xF0);
        assert!(!h.pid19);
        assert_eq!(h.data_len, 3);
        assert_eq!(data_of(&f), &[1, 2, 3]);
    }

    #[test]
    fn header_pid19() {
        let f = make(0x18, 0xFF, &[0x05, 0xAA]);
        let h = Header::parse(&f).unwrap();
        assert!(h.pid19);
        assert_eq!(h.pid, 0xFF05);
        assert_eq!(h.data_len, 1);
        assert_eq!(data_of(&f), &[0xAA]);
    }

    #[test]
    fn assemble_two_frames_with_gap() {
        let f1 = make(0x18, 0xF0, &[1]);
        let f2 = make(0x19, 0xF1, &[2, 3]);

        let mut asm = Assembler::new();
        let mut out = std::vec::Vec::new();
        for (i, &b) in f1.iter().enumerate() {
            if let Some(f) = asm.push(b, if i == 0 { 5000 } else { 0 }) {
                out.push(f);
            }
        }
        for (i, &b) in f2.iter().enumerate() {
            if let Some(f) = asm.push(b, if i == 0 { 4000 } else { 0 }) {
                out.push(f);
            }
        }
        // 最后一帧还没有遇到空闲，手动收尾
        if let Some(f) = asm.flush() {
            out.push(f);
        }

        assert_eq!(out.len(), 2);
        assert_eq!(out[0].as_bytes(), &f1[..]);
        assert_eq!(out[1].as_bytes(), &f2[..]);
        assert!(out.iter().all(|f| f.checksum_ok()));
    }

    #[test]
    fn too_short_frame_is_dropped() {
        let mut asm = Assembler::new();
        assert!(asm.push(0x18, 5000).is_none());
        assert!(asm.push(0xF0, 0).is_none());
        // 只有 2 字节就来了长空闲
        assert!(asm.push(0x00, 5000).is_none());
        assert_eq!(asm.bad, 1);
    }

    #[test]
    fn oversized_frame_is_dropped() {
        let mut asm = Assembler::new();
        let mut got = None;
        for i in 0..BUF_LEN + 5 {
            if let Some(f) = asm.push(i as u8, if i == 0 { 5000 } else { 0 }) {
                got = Some(f);
            }
        }
        assert!(got.is_none());
        assert_eq!(asm.bad, 1);
    }
}