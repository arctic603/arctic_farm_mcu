//! SLIP（RFC 1055）编解码。
//!
//! MCU 与 ESP32 之间走 USART2 @ 921600，字节流没有天然边界，
//! 用 SLIP 把二进制帧"框"起来。选 SLIP 而不是 COBS 的原因：
//! 代码量小、无分配、串口助手里肉眼可辨（`0xC0` 分隔）。
//!
//! 转义规则：
//!
//! | 原始字节 | 线上字节 |
//! |----------|----------|
//! | `0xC0`   | `0xDB 0xDC` |
//! | `0xDB`   | `0xDB 0xDD` |
//!
//! 帧首尾各放一个 `0xC0`。连续 `0xC0` 视为空帧丢弃（兼作空闲填充）。

/// 帧定界符。
pub const END: u8 = 0xC0;
/// 转义引导符。
pub const ESC: u8 = 0xDB;
/// `END` 的转义形式。
pub const ESC_END: u8 = 0xDC;
/// `ESC` 的转义形式。
pub const ESC_ESC: u8 = 0xDD;

/// 单帧解转义后的最大字节数。
///
/// 上限由 [`crate::link::MAX_FRAME`] 决定（522 字节），这里留 2 倍余量，
/// 防止对端固件版本不一致时把缓冲区写爆。
pub const MAX_FRAME: usize = 1024;

/// 解码过程中的可恢复错误（只计数，不中断数据流）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// 一帧还没结束就超过了 [`MAX_FRAME`]，整帧丢弃。
    Overflow,
    /// 收到 `ESC` 后跟了既不是 `ESC_END` 也不是 `ESC_ESC` 的字节。
    ///
    /// 按"原样保留"处理，不丢帧——现场线材干扰偶发，丢整帧比多一个错字节更糟。
    BadEscape,
}

/// 增量式 SLIP 解码器。
///
/// 用法：
///
/// ```
/// use vci_core::slip;
///
/// let mut dec = slip::Decoder::new();
/// let mut got = None;
/// for b in [0xC0u8, 0x01, 0x02, 0xC0] {
///     if dec.push(b).is_some() {
///         got = Some(dec.frame().to_vec());
///     }
/// }
/// assert_eq!(got.as_deref(), Some(&[0x01u8, 0x02][..]));
/// ```
pub struct Decoder {
    buf: [u8; MAX_FRAME],
    /// 正在累积的写入位置。
    len: usize,
    /// 最近一帧的完整长度，供 `frame()` 使用。
    frame_len: usize,
    /// 上一个字节是 `ESC`，本字节需要反转义。
    esc: bool,
    /// 是否已经收到本帧的第一个有效字节（用于区分空帧）。
    started: bool,
    /// 本帧已溢出，后续字节全部丢弃直到下一个 `END`。
    overflow: bool,
    /// 成功解出的帧数。
    pub frames: u32,
    /// 出错次数（溢出 + 坏转义）。
    pub errors: u32,
}

impl Decoder {
    /// 新建解码器。`const fn`，可以直接放 `static`。
    pub const fn new() -> Self {
        Self {
            buf: [0u8; MAX_FRAME],
            len: 0,
            frame_len: 0,
            esc: false,
            started: false,
            overflow: false,
            frames: 0,
            errors: 0,
        }
    }

    /// 喂一个字节。
    ///
    /// 返回 `Some(len)` 表示刚刚拼出一帧，长度 `len` 存在内部的
    /// [`frame`](Self::frame) 里，**在下次调用 `push` 之前有效**。
    ///
    /// 返回 `None` 表示这一字节还没凑成帧（或者是个空帧 / 被丢弃的帧）。
    pub fn push(&mut self, byte: u8) -> Option<usize> {
        if byte == END {
            // 帧边界
            if self.started && self.len > 0 && !self.overflow {
                self.frame_len = self.len;
                self.len = 0;
                self.started = false;
                self.overflow = false;
                self.esc = false;
                self.frames = self.frames.wrapping_add(1);
                return Some(self.frame_len);
            }
            // 空帧（连续 END）或溢出帧：静默丢弃
            self.drop_partial();
            return None;
        }

        self.started = true;

        let byte = if self.esc {
            self.esc = false;
            match byte {
                ESC_END => END,
                ESC_ESC => ESC,
                other => {
                    self.errors = self.errors.wrapping_add(1);
                    other
                }
            }
        } else if byte == ESC {
            self.esc = true;
            return None;
        } else {
            byte
        };

        if self.overflow {
            return None;
        }
        if self.len >= MAX_FRAME {
            self.overflow = true;
            self.errors = self.errors.wrapping_add(1);
            self.len = 0;
            return None;
        }

        // 新帧的第一个字节，之前那帧的结果作废
        if self.len == 0 {
            self.frame_len = 0;
        }
        self.buf[self.len] = byte;
        self.len += 1;
        None
    }

    /// 取最近一帧的内容。
    ///
    /// 生命周期到下一次 `push` 为止（下一次 `push` 会把它清空）。
    pub fn frame(&self) -> &[u8] {
        &self.buf[..self.frame_len]
    }

    /// 丢弃当前正在拼的帧（例如上层发现长度字段非法）。
    pub fn drop_partial(&mut self) {
        self.len = 0;
        self.frame_len = 0;
        self.esc = false;
        self.started = false;
        self.overflow = false;
    }

    /// 丢弃当前帧并清空统计。
    pub fn clear(&mut self) {
        self.drop_partial();
        self.frames = 0;
        self.errors = 0;
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// 把一帧编码成 SLIP 字节流。
///
/// 输出包含**首尾各一个 `END`**，因此最坏情况长度是 `2 * frame.len() + 2`。
/// 缓冲区不够时返回 `None`，且 `out` 内容不可信。
pub fn encode(frame: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.len() < 2 {
        return None;
    }

    let mut i = 0;
    out[i] = END;
    i += 1;

    for &b in frame {
        let need = if b == END || b == ESC { 2 } else { 1 };
        if i + need + 1 > out.len() {
            return None;
        }
        match b {
            END => {
                out[i] = ESC;
                out[i + 1] = ESC_END;
                i += 2;
            }
            ESC => {
                out[i] = ESC;
                out[i + 1] = ESC_ESC;
                i += 2;
            }
            _ => {
                out[i] = b;
                i += 1;
            }
        }
    }

    out[i] = END;
    i += 1;
    Some(i)
}

/// 编码一帧所需的最大字节数，用于在栈上开固定缓冲区。
pub const fn encoded_max(frame_len: usize) -> usize {
    frame_len * 2 + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(wire: &[u8]) -> Option<std::vec::Vec<u8>> {
        let mut dec = Decoder::new();
        let mut got = None;
        for &b in wire {
            if dec.push(b).is_some() {
                got = Some(dec.frame().to_vec());
            }
        }
        got
    }

    #[test]
    fn roundtrip_plain() {
        let src = [0x01u8, 0x02, 0x03];
        let mut wire = [0u8; 32];
        let n = encode(&src, &mut wire).unwrap();
        assert_eq!(&wire[..n], &[END, 0x01, 0x02, 0x03, END]);
        assert_eq!(decode_all(&wire[..n]).as_deref(), Some(&src[..]));
    }

    #[test]
    fn roundtrip_escaped() {
        let src = [END, ESC, 0x00, END, ESC];
        let mut wire = [0u8; 32];
        let n = encode(&src, &mut wire).unwrap();
        assert_eq!(
            &wire[..n],
            &[END, ESC, ESC_END, ESC, ESC_ESC, 0x00, ESC, ESC_END, ESC, ESC_ESC, END]
        );
        assert_eq!(decode_all(&wire[..n]).as_deref(), Some(&src[..]));
    }

    #[test]
    fn consecutive_end_is_empty_frame() {
        let mut dec = Decoder::new();
        assert_eq!(dec.push(END), None);
        assert_eq!(dec.push(END), None);
        assert_eq!(dec.push(END), None);
        assert_eq!(dec.frames, 0);
    }

    #[test]
    fn overflow_drops_frame() {
        let mut dec = Decoder::new();
        assert_eq!(dec.push(END), None);
        for _ in 0..MAX_FRAME + 10 {
            assert_eq!(dec.push(0x55), None);
        }
        // 溢出后即使收到 END 也不会产出帧
        assert_eq!(dec.push(END), None);
        assert_eq!(dec.errors, 1);
        assert_eq!(dec.frames, 0);
    }

    #[test]
    fn bad_escape_keeps_byte() {
        let mut dec = Decoder::new();
        dec.push(END);
        dec.push(0x01);
        dec.push(ESC);
        dec.push(0x99); // 非法转义，按原样保留
        let n = dec.push(END).unwrap();
        assert_eq!(dec.frame(), &[0x01, 0x99]);
        assert_eq!(n, 2);
        assert_eq!(dec.errors, 1);
    }

    #[test]
    fn two_frames_back_to_back() {
        let mut wire = [0u8; 32];
        let n1 = encode(&[0xAA], &mut wire).unwrap();
        let n2 = encode(&[0xBB, 0xCC], &mut wire[n1..]).unwrap();
        let mut dec = Decoder::new();
        let mut got = std::vec::Vec::new();
        for &b in &wire[..n1 + n2] {
            if dec.push(b).is_some() {
                got.push(dec.frame().to_vec());
            }
        }
        assert_eq!(got, std::vec![std::vec![0xAA], std::vec![0xBB, 0xCC]]);
    }
}