//! ADC 通道定义与电压换算。
//!
//! Arctic603 **V1.4** 上只剩 3 路模拟量：1 路电池电压（100k/10k 分压）
//! + 2 路表笔直通。早期版本的 8 路总线电压分压（CAN1 / CAN2 / K 线等）
//! 已随对应引脚在 V1.4 原理图上标为 `unconnected` 一起取消，
//! 固件也不再上报这些悬空引脚的随机噪声。
//!
//! **分压比必须和硬件一致**，否则量出来的电压全错。
//! 数据来源：`hardware/` 下的 `Arctic603.kicad_sch` 网表，逐条核过。
//!
//! ## 换算公式
//!
//! ```text
//! V_adc = V_in × R2 / (R1 + R2)
//! ⇒ V_in = V_adc × (R1 + R2) / R2
//! ```
//!
//! 代码里存的是 `(R1 + R2) : R2` 的整数比，避免浮点：
//!
//! | 分压 | `num` | `den` | 满量程 |
//! |------|-------|-------|--------|
//! | 100k / 10k | 110 | 10 | 36.3 V |
//! | 直通       | 1   | 1  | 3.3 V |
//!
//! ## 精度说明
//!
//! 默认按 `VDDA = 3.300 V` 换算。F105 内部有 1.20 V 的 `VrefInt` 通道（IN17），
//! 可以用它反推真实 VDDA：
//!
//! ```text
//! VDDA = 1200 mV × 4095 / VrefInt_raw
//! ```
//!
//! 想要更高的绝对精度，就在固件里先采一次 VrefInt，
//! 把结果传进 [`raw_to_mv_with_vref`]。车队上 12 V / 24 V 系统
//! 用 3.3 V 标称值已经够用（误差 < 2%）。

/// ADC 满量程码值（12 位）。
pub const ADC_FULL_SCALE: u32 = 4095;

/// 标称模拟供电电压（毫伏）。
pub const VDDA_NOMINAL_MV: u32 = 3300;

/// 通道定义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelDef {
    /// 网络名，和原理图一致。
    pub name: &'static str,
    /// MCU 引脚。
    pub pin: &'static str,
    /// ADC1 通道号。
    pub channel: u8,
    /// 分压比分子 = R1 + R2。
    pub num: u32,
    /// 分压比分母 = R2。
    pub den: u32,
    /// 满量程（毫伏），用于越界提示。
    pub full_scale_mv: u32,
    /// 单位说明。
    pub unit: &'static str,
}

impl ChannelDef {
    /// 是否为直通（无分压）。
    pub fn is_direct(&self) -> bool {
        self.num == self.den
    }
}

/// 通道数量（V1.4 硬件实际有效路数）。
pub const CHANNEL_COUNT: usize = 3;

/// V1.4 的 3 路模拟通道，顺序就是固件采样顺序，也是上行帧里的顺序。
///
/// 顺序不能随便调：上位机按**索引**取通道名和分压比，
/// 帧里只有裸的 `u16` 毫伏值，没有通道号。改顺序等于改协议。
pub const CHANNELS: [ChannelDef; CHANNEL_COUNT] = [
    ChannelDef {
        name: "ADC_VBAT",
        pin: "PA0",
        channel: 0,
        num: 110,
        den: 10,
        full_scale_mv: 36_300,
        unit: "V",
    },
    ChannelDef {
        name: "PROBE_CH1",
        pin: "PC0",
        channel: 10,
        num: 1,
        den: 1,
        full_scale_mv: 3_300,
        unit: "V",
    },
    ChannelDef {
        name: "PROBE_CH2",
        pin: "PC1",
        channel: 11,
        num: 1,
        den: 1,
        full_scale_mv: 3_300,
        unit: "V",
    },
];

/// 按索引取通道定义。
pub fn channel(index: usize) -> Option<&'static ChannelDef> {
    CHANNELS.get(index)
}

/// 原始码值 → 实际电压（毫伏）。
///
/// `raw` 是 12 位 ADC 码值，`vref_mv` 是当前的 VDDA（毫伏）。
pub fn raw_to_mv(raw: u16, def: &ChannelDef, vref_mv: u32) -> u32 {
    let adc_mv = (raw as u32) * vref_mv / ADC_FULL_SCALE;
    adc_mv * def.num / def.den
}

/// 用内部参考电压反推 VDDA 后再换算。
///
/// `vref_raw` 是 IN17（1.20 V）的采样值。
pub fn raw_to_mv_with_vref(raw: u16, def: &ChannelDef, vref_raw: u16) -> u32 {
    if vref_raw == 0 {
        return raw_to_mv(raw, def, VDDA_NOMINAL_MV);
    }
    let vdda_mv = 1200u32 * ADC_FULL_SCALE / vref_raw as u32;
    raw_to_mv(raw, def, vdda_mv)
}

/// 原始码值 → 实际电压（毫伏），按索引。
pub fn raw_to_mv_by_index(index: usize, raw: u16, vref_mv: u32) -> Option<u32> {
    channel(index).map(|d| raw_to_mv(raw, d, vref_mv))
}

/// 是否超过满量程（说明分压网络可能开路或输入过压）。
pub fn is_over_range(mv: u32, def: &ChannelDef) -> bool {
    mv > def.full_scale_mv + def.full_scale_mv / 20
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_table_matches_hardware() {
        // V1.4：只剩电池电压 + 两路表笔，其余 7 路在原理图上是 unconnected。
        assert_eq!(CHANNEL_COUNT, 3);
        assert_eq!(CHANNELS[0].name, "ADC_VBAT");
        assert_eq!(CHANNELS[0].pin, "PA0");
        assert_eq!(CHANNELS[0].channel, 0);
        assert_eq!(CHANNELS[1].name, "PROBE_CH1");
        assert_eq!(CHANNELS[1].pin, "PC0");
        assert_eq!(CHANNELS[1].channel, 10);
        assert_eq!(CHANNELS[2].name, "PROBE_CH2");
        assert_eq!(CHANNELS[2].pin, "PC1");
        assert_eq!(CHANNELS[2].channel, 11);
    }

    #[test]
    fn full_scale_math() {
        // 满码值应该正好落在标称满量程上
        for def in CHANNELS.iter() {
            let mv = raw_to_mv(ADC_FULL_SCALE as u16, def, VDDA_NOMINAL_MV);
            assert_eq!(mv, def.full_scale_mv, "{} 满量程不对", def.name);
        }
    }

    #[test]
    fn twelve_volt_battery() {
        // 12.0 V 经 110:10 分压 → 1.0909 V → 码值约 1353
        let def = &CHANNELS[0];
        let raw = (12_000u32 * 10 / 110 * ADC_FULL_SCALE / VDDA_NOMINAL_MV) as u16;
        let mv = raw_to_mv(raw, def, VDDA_NOMINAL_MV);
        // 允许 ±50 mV 的量化误差
        assert!((mv as i64 - 12_000).abs() <= 50, "算出来 {} mV", mv);
    }

    #[test]
    fn twenty_four_volt_battery() {
        let def = &CHANNELS[0];
        let raw = (24_000u32 * 10 / 110 * ADC_FULL_SCALE / VDDA_NOMINAL_MV) as u16;
        let mv = raw_to_mv(raw, def, VDDA_NOMINAL_MV);
        assert!((mv as i64 - 24_000).abs() <= 80, "算出来 {} mV", mv);
    }

    #[test]
    fn probe_is_direct() {
        // 两路表笔都是 1:1 直通
        for def in CHANNELS.iter().skip(1) {
            assert!(def.is_direct(), "{} 应该是直通", def.name);
            assert_eq!(raw_to_mv(2048, def, VDDA_NOMINAL_MV), 1650);
        }
    }

    #[test]
    fn over_range_detection() {
        let def = &CHANNELS[0];
        assert!(!is_over_range(12_000, def));
        assert!(is_over_range(40_000, def));
    }

    #[test]
    fn vref_fallback_when_zero() {
        // vref_raw = 0 时退回标称值，不能除零
        let def = &CHANNELS[0];
        assert_eq!(
            raw_to_mv_with_vref(1353, def, 0),
            raw_to_mv(1353, def, VDDA_NOMINAL_MV)
        );
    }
}