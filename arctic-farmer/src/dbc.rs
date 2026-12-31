//! 轻量 DBC（CAN 数据库）解析：只取「报文 ID → 信号（起始位 / 长度 / 字节序 /
//! 符号 / 系数 / 偏移 / 单位）」，用于给 J1939 视图的「解析」列追加信号解码结果。
//!
//! 用户自选文件加载，不内嵌任何厂商标定。
//!
//! 支持：
//! - `BO_ <id> <name>: <dlc> <sender>`（id 带 `0x80000000` 扩展标志时自动剥离）
//! - `SG_ <name> : <start>|<len>@<order><sign> (<factor>,<offset>) [<min>|<max>] "<unit>" <receivers>`
//! - Intel（`@1`）与 Motorola（`@0`）字节序、有符号 / 无符号、系数 / 偏移
//!
//! 不支持（明确跳过）：多路复用（`m0` / `M`）、值表（`VAL_`）、复杂属性。
//! 多路复用信号直接忽略，避免把非当前复用分支的值当成有效数据。

use std::collections::HashMap;

/// 一个信号（DBC 的 `SG_` 行）。
#[derive(Debug, Clone)]
struct Signal {
    name: String,
    start_bit: u32,
    bit_len: u32,
    little_endian: bool,
    signed: bool,
    factor: f64,
    offset: f64,
    unit: String,
}

impl Signal {
    /// 从 8 字节 CAN 数据里解出物理量；越界 / 非法返回 `None`。
    fn decode(&self, data: &[u8]) -> Option<f64> {
        let raw = extract_bits(data, self.start_bit, self.bit_len, self.little_endian)?;
        let val = if self.signed {
            let signed = if self.bit_len < 64 && (raw & (1u64 << (self.bit_len - 1))) != 0 {
                (raw | (!0u64 << self.bit_len)) as i64
            } else {
                raw as i64
            };
            signed as f64 * self.factor + self.offset
        } else {
            raw as f64 * self.factor + self.offset
        };
        Some(val)
    }
}

/// 解析后的 DBC（按扩展后 CAN ID 索引）。
#[derive(Debug, Clone, Default)]
pub struct Dbc {
    by_id: HashMap<u32, Vec<Signal>>,
    total: usize,
}

impl Dbc {
    /// 解析 DBC 文本；没解析到任何信号时返回错误（多半是文件不对）。
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut dbc = Dbc::default();
        let mut cur_id: Option<u32> = None;
        for raw in text.lines() {
            let line = raw.trim();
            if let Some(rest) = line.strip_prefix("BO_ ") {
                // BO_ <id> <name>: <dlc> <sender>
                let id_s = rest.split_whitespace().next().unwrap_or("");
                match id_s.parse::<u64>() {
                    Ok(v) => cur_id = Some((v & 0x1FFF_FFFF) as u32),
                    Err(_) => cur_id = None,
                }
            } else if let Some(rest) = line.strip_prefix("SG_ ") {
                let Some(id) = cur_id else { continue };
                if let Some(sig) = parse_signal(rest) {
                    dbc.total += 1;
                    dbc.by_id.entry(id).or_default().push(sig);
                }
            }
        }
        if dbc.total == 0 {
            return Err("DBC 里没有解析到任何信号（只支持 BO_ / SG_ 基本定义）".to_string());
        }
        Ok(dbc)
    }

    /// 信号总数。
    pub fn signal_count(&self) -> usize {
        self.total
    }

    /// 报文条数。
    pub fn message_count(&self) -> usize {
        self.by_id.len()
    }

    /// 解码一帧：返回 `Name=Value unit; …`；没有匹配报文返回空串。
    pub fn decode(&self, can_id: u32, data: &[u8]) -> String {
        let Some(sigs) = self.by_id.get(&can_id) else {
            return String::new();
        };
        let mut parts: Vec<String> = Vec::new();
        for s in sigs {
            if let Some(v) = s.decode(data) {
                let num = if (v - v.round()).abs() < 1e-6 {
                    format!("{v:.0}")
                } else {
                    format!("{v:.2}")
                };
                if s.unit.is_empty() {
                    parts.push(format!("{}={num}", s.name));
                } else {
                    parts.push(format!("{}={num} {}", s.name, s.unit));
                }
            }
        }
        parts.join("; ")
    }
}

/// 解析一条 `SG_` 的剩余部分（冒号后）：
/// `<start>|<len>@<order><sign> (<factor>,<offset>) [<min>|<max>] "<unit>" <receivers>`
///
/// 多路复用信号（名字后面带 `mN` / `M`）直接跳过。
fn parse_signal(rest: &str) -> Option<Signal> {
    let (name_part, tail) = rest.split_once(':')?;
    let names: Vec<&str> = name_part.split_whitespace().collect();
    // 多路复用：`SG_ Name m0 : ...` 或 `SG_ Name M : ...`
    if names.len() > 1 {
        return None;
    }
    let name = names.first()?.to_string();

    let mut it = tail.split_whitespace();
    let spec = it.next()?;
    let (bits, rest_spec) = spec.split_once('@')?;
    let (start_s, len_s) = bits.split_once('|')?;
    let start_bit: u32 = start_s.parse().ok()?;
    let bit_len: u32 = len_s.parse().ok()?;
    if bit_len == 0 || bit_len > 64 {
        return None;
    }
    let mut chars = rest_spec.chars();
    let order = chars.next()?;
    let sign = chars.next()?;
    let little_endian = order == '1';
    let signed = sign == '-';

    // (factor,offset)
    let fac_off = it.next()?;
    let inner = fac_off.trim_start_matches('(').trim_end_matches(')');
    let (f_s, o_s) = inner.split_once(',')?;
    let factor: f64 = f_s.trim().parse().ok()?;
    let offset: f64 = o_s.trim().parse().ok()?;

    // 单位（第一个以 '"' 开头的 token）；没有就是空串
    let mut unit = String::new();
    for tok in it {
        if let Some(stripped) = tok.strip_prefix('"') {
            unit = stripped.trim_end_matches('"').to_string();
            break;
        }
    }

    Some(Signal {
        name,
        start_bit,
        bit_len,
        little_endian,
        signed,
        factor,
        offset,
        unit,
    })
}

/// 按 DBC 位编号取原始位（不含符号扩展）。
///
/// - Intel（小端）：从 `start_bit` 起向高位连续取 `len` 位（bit n 在 byte n/8 的 bit n%8）；
/// - Motorola（大端）：`start_bit` 是 MSB，按 DBC 规则跨字节游走（bit 0 之后跳到下一字节的 bit 7）。
fn extract_bits(data: &[u8], start_bit: u32, len: u32, little_endian: bool) -> Option<u64> {
    if len == 0 || len > 64 {
        return None;
    }
    let mut v: u64 = 0;
    if little_endian {
        for i in 0..len {
            let bit = start_bit + i;
            let byte = (bit / 8) as usize;
            let off = bit % 8;
            if byte >= data.len() {
                return None;
            }
            if (data[byte] >> off) & 1 == 1 {
                v |= 1u64 << i;
            }
        }
    } else {
        let mut bit = start_bit;
        for i in 0..len {
            let byte = (bit / 8) as usize;
            let off = bit % 8;
            if byte >= data.len() {
                return None;
            }
            if (data[byte] >> off) & 1 == 1 {
                v |= 1u64 << (len - 1 - i);
            }
            if off == 0 {
                // 本字节最低位 → 下一字节最高位
                bit += 15;
            } else {
                bit -= 1;
            }
        }
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
VERSION ""

NS_ :

BO_ 256 EngineData: 8 ECU1
 SG_ EngSpeed : 0|16@1+ (0.125,0) [0|8031.875] "rpm" Vector__XXX
 SG_ CoolantTemp : 16|8@1- (1,-40) [-40|210] "degC" Vector__XXX

BO_ 2147483921 ExtMsg: 8 ECU2
 SG_ BigEndian : 7|8@0+ (1,0) [0|255] "" Vector__XXX
 SG_ Muxed m0 : 8|8@1+ (1,0) [0|255] "" ECU2
"#;

    #[test]
    fn parse_counts_and_skips_multiplexed() {
        let dbc = Dbc::parse(SAMPLE).unwrap();
        // EngineData 2 个 + ExtMsg 1 个（Muxed 被跳过）
        assert_eq!(dbc.signal_count(), 3);
        assert_eq!(dbc.message_count(), 2);
    }

    #[test]
    fn decode_intel_signed_and_unsigned() {
        let dbc = Dbc::parse(SAMPLE).unwrap();
        // EngSpeed = 0x12EC = 4844 → 605.5 rpm；CoolantTemp = 0x50 = 80 → 80-40 = 40 degC
        let data = [0xEC, 0x12, 0x50, 0, 0, 0, 0, 0];
        let s = dbc.decode(0x100, &data);
        assert!(s.contains("EngSpeed=605.50 rpm"), "got {s}");
        assert!(s.contains("CoolantTemp=40 degC"), "got {s}");
        // -1（0xFF）→ -1 - 40 = -41
        let data2 = [0x00, 0x00, 0xFF, 0, 0, 0, 0, 0];
        let s2 = dbc.decode(0x100, &data2);
        assert!(s2.contains("CoolantTemp=-41 degC"), "got {s2}");
    }

    #[test]
    fn decode_motorola_and_extended_flag_stripped() {
        let dbc = Dbc::parse(SAMPLE).unwrap();
        // BO_ 2147483921 去掉 0x80000000 扩展标志 = 0x111
        let data = [0xAB, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(dbc.decode(0x111, &data), "BigEndian=171");
    }

    #[test]
    fn decode_unknown_id_is_empty_and_bad_input_rejected() {
        let dbc = Dbc::parse(SAMPLE).unwrap();
        assert_eq!(dbc.decode(0x999, &[0u8; 8]), "");
        assert!(Dbc::parse("not a dbc").is_err());
    }

    #[test]
    fn extract_bits_crosses_bytes() {
        // Intel：从 bit 8 起 16 位 → data[1] | data[2]<<8
        assert_eq!(
            extract_bits(&[0x00, 0x34, 0x12, 0], 8, 16, true),
            Some(0x1234)
        );
        // Motorola：start=7 len=16 → data[0] 为高 8 位、data[1] 为低 8 位
        assert_eq!(
            extract_bits(&[0x12, 0x34, 0], 7, 16, false),
            Some(0x1234)
        );
        // 越界
        assert_eq!(extract_bits(&[0x00], 0, 16, true), None);
    }
}
