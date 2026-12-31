//! J1939 常用 PGN 的**数值解析**（仪表盘用）。
//!
//! 只做公开资料 / SAE J1939-71 核对过的标准 PGN，系数与偏移逐条对照：
//!
//! | PGN | 报文字母 | 量（SPN） | 位置（1 基字节） | 系数 | 偏移 |
//! |---|---|---|---|---|---|
//! | `0xF004` | EEC1 | 发动机转速（190） | 4-5，u16 LE | 0.125 r/min | 0 |
//! | `0xFEEE` | ET1 | 冷却液温度（110） | 1，u8 | 1 °C | −40 |
//! | `0xFEEE` | ET1 | 机油温度（175） | 3-4，u16 LE | 0.03125 °C | −273 |
//! | `0xFEF1` | CCVS1 | 车轮车速（84） | 2-3，u16 LE | 1/256 km/h | 0 |
//! | `0xFEF2` | LFE1 | 燃油消耗率（183） | 1-2，u16 LE | 0.05 L/h | 0 |
//! | `0xFEEF` | EFL/P1 | 机油压力（100） | 4，u8 | 4 kPa | 0 |
//! | `0xFEE5` | EH | 发动机小时（247） | 1-4，u32 LE | 0.05 h | 0 |
//!
//! 无效值（全 1：`0xFF` / `0xFFFF` / `0xFFFF_FFFF`）一律返回 `None`，不硬算。
//! 未列入的 PGN 返回空——厂商私有报文不在标准范围内，不做猜测。

/// 用到的 PGN（`pgn_db` 里也有同名条目）。
pub mod pgn {
    /// 电子发动机控制器 1（转速）。
    pub const EEC1: u32 = 0x00_F004;
    /// 发动机温度 1（冷却液 / 机油温度）。
    pub const ET1: u32 = 0x00_FEEE;
    /// 巡航控制 / 车辆速度 1（车轮车速）。
    pub const CCVS1: u32 = 0x00_FEF1;
    /// 燃油经济性 / 消耗 1（燃油消耗率）。
    pub const LFE1: u32 = 0x00_FEF2;
    /// 发动机流体液位 / 压力 1（机油压力）。
    pub const EFL_P1: u32 = 0x00_FEEF;
    /// 发动机小时 / 转数（发动机小时）。
    pub const EH: u32 = 0x00_FEE5;
}

/// 仪表量的标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// 发动机转速（r/min）。
    Rpm,
    /// 冷却液温度（°C）。
    Coolant,
    /// 机油温度（°C）。
    OilTemp,
    /// 车速（km/h）。
    Speed,
    /// 燃油消耗率（L/h）。
    FuelRate,
    /// 机油压力（kPa）。
    OilPressure,
    /// 发动机小时（h）。
    EngineHours,
}

/// 一条解析出来的数值。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// 是哪个量。
    pub key: Key,
    /// 工程值（已经乘过系数、加过偏移）。
    pub value: f64,
}

/// 解析一帧 J1939 载荷，返回所有能解出的仪表量。
///
/// 载荷不足对应字节、或该量报告为「不可用」（全 1）时，对应的量直接不出现。
pub fn decode(pgn: u32, data: &[u8]) -> Vec<Reading> {
    let mut out = Vec::new();
    match pgn {
        pgn::EEC1 => {
            if let Some(raw) = u16_at(data, 3) {
                if raw != 0xFFFF {
                    out.push(Reading {
                        key: Key::Rpm,
                        value: raw as f64 * 0.125,
                    });
                }
            }
        }
        pgn::ET1 => {
            if let Some(&raw) = data.first() {
                if raw != 0xFF {
                    out.push(Reading {
                        key: Key::Coolant,
                        value: raw as f64 - 40.0,
                    });
                }
            }
            if let Some(raw) = u16_at(data, 2) {
                if raw != 0xFFFF {
                    out.push(Reading {
                        key: Key::OilTemp,
                        value: raw as f64 * 0.03125 - 273.0,
                    });
                }
            }
        }
        pgn::CCVS1 => {
            if let Some(raw) = u16_at(data, 1) {
                if raw != 0xFFFF {
                    out.push(Reading {
                        key: Key::Speed,
                        value: raw as f64 / 256.0,
                    });
                }
            }
        }
        pgn::LFE1 => {
            if let Some(raw) = u16_at(data, 0) {
                if raw != 0xFFFF {
                    out.push(Reading {
                        key: Key::FuelRate,
                        value: raw as f64 * 0.05,
                    });
                }
            }
        }
        pgn::EFL_P1 => {
            if let Some(&raw) = data.get(3) {
                if raw != 0xFF {
                    out.push(Reading {
                        key: Key::OilPressure,
                        value: raw as f64 * 4.0,
                    });
                }
            }
        }
        pgn::EH => {
            if let Some(raw) = u32_at(data, 0) {
                if raw != 0xFFFF_FFFF {
                    out.push(Reading {
                        key: Key::EngineHours,
                        value: raw as f64 * 0.05,
                    });
                }
            }
        }
        _ => {}
    }
    out
}

/// 小端 u16（越界返回 `None`）。
fn u16_at(data: &[u8], i: usize) -> Option<u16> {
    let lo = *data.get(i)?;
    let hi = *data.get(i + 1)?;
    Some(u16::from_le_bytes([lo, hi]))
}

/// 小端 u32（越界返回 `None`）。
fn u32_at(data: &[u8], i: usize) -> Option<u32> {
    let b = data.get(i..i + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val(pgn: u32, data: &[u8], key: Key) -> Option<f64> {
        decode(pgn, data)
            .into_iter()
            .find(|r| r.key == key)
            .map(|r| r.value)
    }

    #[test]
    fn eec1_engine_speed_is_0125_rpm_per_bit() {
        // 文档里那帧：ec 12 → 0x12EC = 4844 → 605.5 r/min
        let d = [0x10, 0x7D, 0x86, 0xEC, 0x12, 0x00, 0x04, 0x86];
        let v = val(pgn::EEC1, &d, Key::Rpm).unwrap();
        assert!((v - 605.5).abs() < 1e-9, "rpm = {v}");
    }

    #[test]
    fn et1_coolant_and_oil_temp() {
        // 冷却液 0x50 = 80 → 40 °C；机油 0x2710 = 10000 → 312.5 − 273 = 39.5 °C
        let d = [0x50, 0x00, 0x10, 0x27, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(val(pgn::ET1, &d, Key::Coolant), Some(40.0));
        let oil = val(pgn::ET1, &d, Key::OilTemp).unwrap();
        assert!((oil - 39.5).abs() < 1e-9, "oil = {oil}");
    }

    #[test]
    fn ccvs1_speed_is_1_256_kmh_per_bit() {
        // 0x1234 = 4660 → 4660 / 256 = 18.203125 km/h
        let d = [0x00, 0x34, 0x12, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        let v = val(pgn::CCVS1, &d, Key::Speed).unwrap();
        assert!((v - 18.203_125).abs() < 1e-9, "speed = {v}");
    }

    #[test]
    fn lfe1_fuel_rate_is_005_lh_per_bit() {
        // 100 × 0.05 = 5.0 L/h
        let d = [0x64, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(val(pgn::LFE1, &d, Key::FuelRate), Some(5.0));
    }

    #[test]
    fn efl_p1_oil_pressure_is_4_kpa_per_bit() {
        let d = [0xFF, 0xFF, 0xFF, 0x64, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(val(pgn::EFL_P1, &d, Key::OilPressure), Some(400.0));
    }

    #[test]
    fn eh_engine_hours_is_005_h_per_bit() {
        // 0x2710 = 10000 → 500 h
        let d = [0x10, 0x27, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(val(pgn::EH, &d, Key::EngineHours), Some(500.0));
    }

    #[test]
    fn all_ones_means_not_available() {
        let ff = [0xFFu8; 8];
        assert!(decode(pgn::EEC1, &ff).is_empty());
        assert!(decode(pgn::ET1, &ff).is_empty());
        assert!(decode(pgn::CCVS1, &ff).is_empty());
        assert!(decode(pgn::LFE1, &ff).is_empty());
        assert!(decode(pgn::EFL_P1, &ff).is_empty());
        assert!(decode(pgn::EH, &ff).is_empty());
    }

    #[test]
    fn short_payload_and_unknown_pgn_are_safe() {
        // 载荷不足不 panic，只是解不出
        assert!(decode(pgn::EEC1, &[0x00, 0x01]).is_empty());
        assert!(decode(pgn::EH, &[0x10, 0x27]).is_empty());
        assert!(decode(0x00_FECA, &[0u8; 8]).is_empty());
        // 空载荷
        assert!(decode(pgn::ET1, &[]).is_empty());
        // ET1 只需要前 4 字节也能解
        let d = [0x50, 0x00, 0x10, 0x27];
        assert_eq!(val(pgn::ET1, &d, Key::Coolant), Some(40.0));
        assert!(val(pgn::ET1, &d, Key::OilTemp).is_some());
    }
}
