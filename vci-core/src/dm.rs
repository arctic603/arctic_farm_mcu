//! J1939 诊断报文（DM1 / DM2）解析。
//!
//! 参考 SAE J1939-73（应用层 · 诊断）。
//!
//! ## 报文结构
//!
//! ```text
//! DM1 (PGN 0xFECA) / DM2 (PGN 0xFECB) 载荷：
//!
//! 字节 0    灯状态：MIL / 红灯 / 黄灯 / 保护灯，各 2 bit
//! 字节 1    闪烁状态：同上，各 2 bit
//! 字节 2..  DTC 列表，每条 4 字节：
//!             字节 0  SPN bits 7..0
//!             字节 1  SPN bits 15..8
//!             字节 2  bits 7..5 = SPN bits 18..16，bits 4..0 = FMI
//!             字节 3  bit 7 = CM，bits 6..0 = OC
//! ```
//!
//! 单帧 DM1 只有 8 字节：2 字节灯 + 1 条 DTC（4 字节）= 6 字节，剩 2 字节填充。
//! 多条 DTC 的 DM1 走 J1939 TP 多帧（`j1939::TpReceiver` 重组后再喂进来）。

/// 灯的 2 bit 状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lamp {
    /// 灭。
    Off,
    /// 亮。
    On,
    /// 保留。
    Reserved,
    /// 不可用。
    NotAvailable,
}

impl Lamp {
    fn from_bits(b: u8) -> Self {
        match b & 0x03 {
            0 => Lamp::Off,
            1 => Lamp::On,
            2 => Lamp::Reserved,
            _ => Lamp::NotAvailable,
        }
    }

    /// 中文显示。
    pub fn text(self) -> &'static str {
        match self {
            Lamp::Off => "灭",
            Lamp::On => "亮",
            Lamp::Reserved => "保留",
            Lamp::NotAvailable => "不可用",
        }
    }
}

/// 闪烁状态的 2 bit。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flash {
    /// 慢闪（1 Hz）。
    Slow,
    /// 快闪（2 Hz）。
    Fast,
    /// 保留。
    Reserved,
    /// 不可用。
    NotAvailable,
}

impl Flash {
    fn from_bits(b: u8) -> Self {
        match b & 0x03 {
            0 => Flash::Slow,
            1 => Flash::Fast,
            2 => Flash::Reserved,
            _ => Flash::NotAvailable,
        }
    }

    /// 中文显示。
    pub fn text(self) -> &'static str {
        match self {
            Flash::Slow => "慢闪",
            Flash::Fast => "快闪",
            Flash::Reserved => "保留",
            Flash::NotAvailable => "不可用",
        }
    }
}

/// 四个灯的状态（DM1 字节 0）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lamps {
    /// 故障指示灯（MIL）。
    pub mil: Lamp,
    /// 红色停机灯（RSL）。
    pub red: Lamp,
    /// 黄色警告灯（AWL）。
    pub amber: Lamp,
    /// 保护灯（PL）。
    pub protect: Lamp,
}

/// 四个灯的闪烁状态（DM1 字节 1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flashes {
    /// MIL 闪烁。
    pub mil: Flash,
    /// 红灯闪烁。
    pub red: Flash,
    /// 黄灯闪烁。
    pub amber: Flash,
    /// 保护灯闪烁。
    pub protect: Flash,
}

/// 一条故障码（4 字节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dtc {
    /// 可疑参数编号（19 位，0..=524287）。
    pub spn: u32,
    /// 故障模式标识（5 位，0..=31）。
    pub fmi: u8,
    /// 发生次数（7 位，0..=126；127 = 不可用）。
    pub oc: u8,
    /// SPN 转换方法（1 位，通常 0）。
    pub cm: bool,
}

impl Dtc {
    /// 从 4 字节解析。
    pub fn from_bytes(b: [u8; 4]) -> Self {
        Self {
            spn: b[0] as u32 | ((b[1] as u32) << 8) | (((b[2] >> 5) as u32) << 16),
            fmi: b[2] & 0x1F,
            oc: b[3] & 0x7F,
            cm: (b[3] & 0x80) != 0,
        }
    }
}

/// 解析后的 DM1 / DM2。
#[derive(Debug, Clone, Copy)]
pub struct Dm<'a> {
    /// 四个灯。
    pub lamps: Lamps,
    /// 四个灯的闪烁状态。
    pub flashes: Flashes,
    /// 原始 DTC 区（每条 4 字节）。
    data: &'a [u8],
}

impl<'a> Dm<'a> {
    /// 解析载荷。不足 2 字节（灯状态）返回 `None`。
    ///
    /// 尾部不足 4 字节的残片会被忽略（不报错）。
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        if data.len() < 2 {
            return None;
        }
        let b0 = data[0];
        let b1 = data[1];
        Some(Self {
            lamps: Lamps {
                mil: Lamp::from_bits(b0),
                red: Lamp::from_bits(b0 >> 2),
                amber: Lamp::from_bits(b0 >> 4),
                protect: Lamp::from_bits(b0 >> 6),
            },
            flashes: Flashes {
                mil: Flash::from_bits(b1),
                red: Flash::from_bits(b1 >> 2),
                amber: Flash::from_bits(b1 >> 4),
                protect: Flash::from_bits(b1 >> 6),
            },
            data: &data[2..],
        })
    }

    /// 迭代 DTC。
    pub fn dtcs(&self) -> impl Iterator<Item = Dtc> + '_ {
        self.data.chunks_exact(4).map(|c| {
            Dtc::from_bytes([c[0], c[1], c[2], c[3]])
        })
    }

    /// DTC 条数。
    pub fn count(&self) -> usize {
        self.data.len() / 4
    }
}

/// SPN 中文名（只收常见参数，未知返回 `None`）。
///
/// 数值取自 SAE J1939-71 标准参数编号；厂商私有 SPN 不在表里，
/// 显示十六进制即可——硬编猜测只会误导现场排查。
pub fn spn_name(spn: u32) -> Option<&'static str> {
    Some(match spn {
        // ---- 发动机 ----
        84 => "车速",
        91 => "油门踏板位置",
        92 => "发动机负载百分比",
        94 => "燃油压力",
        98 => "机油液位",
        100 => "机油压力",
        102 => "进气歧管压力",
        103 => "涡轮增压器转速",
        105 => "进气歧管温度",
        107 => "空气滤清器堵塞",
        108 => "大气压力",
        110 => "冷却液温度",
        111 => "冷却液液位",
        157 => "燃油轨压力",
        166 => "进气温度",
        167 => "充电系统电压",
        168 => "电池电压",
        171 => "环境温度",
        172 => "进气温度",
        173 => "机油温度",
        174 => "燃油温度",
        175 => "机油温度 1",
        176 => "燃油温度",
        190 => "发动机转速",
        237 => "车辆识别码 VIN",
        247 => "发动机总小时数",
        249 => "总燃油消耗",
        250 => "行程燃油消耗",
        251 => "时钟",
        252 => "日期",
        513 => "实际发动机扭矩百分比",
        515 => "请求发动机扭矩",
        899 => "发动机扭矩限制",
        976 => "PTO 转速",
        1127 => "涡轮增压压力",
        1180 => "VGT 涡轮入口温度",
        1184 => "涡轮出口温度",
        2630 => "中冷器出口温度",
        2791 => "EGR 阀驱动电路",
        3226 => "NOx 传感器",
        3251 => "DPF 压差",
        4364 => "SCR 转化效率",
        _ => return None,
    })
}

/// FMI 中文描述（0..=31）。
///
/// 标准 SAE J1939-73 的 31 个故障模式。
pub fn fmi_text(fmi: u8) -> &'static str {
    match fmi {
        0 => "数值超上限（最严重）",
        1 => "数值低于下限（最严重）",
        2 => "数据不稳/间歇/错误",
        3 => "电压高于正常（短路到高电平）",
        4 => "电压低于正常（短路到低电平）",
        5 => "电流低于正常（开路）",
        6 => "电流高于正常（短路到地）",
        7 => "机械系统无响应",
        8 => "频率/脉宽/周期异常",
        9 => "更新速率异常",
        10 => "变化速率异常",
        11 => "故障模式不可识别",
        12 => "智能设备/部件损坏",
        13 => "未标定",
        14 => "特殊说明",
        15 => "数值超上限（轻微）",
        16 => "数值超上限（中等）",
        17 => "数值低于下限（轻微）",
        18 => "数值低于下限（中等）",
        19 => "网络数据错误",
        20..=30 => "保留",
        31 => "条件存在",
        _ => "未知",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // vci-core 是 no_std，测试模块里要用 Vec / vec! 得显式从 std 引入
    // （lib.rs 已有 `#[cfg(test)] extern crate std;`）。
    use std::vec;
    use std::vec::Vec;

    /// 构造一条 DTC 的 4 字节。
    fn dtc_bytes(spn: u32, fmi: u8, oc: u8, cm: bool) -> [u8; 4] {
        [
            (spn & 0xFF) as u8,
            ((spn >> 8) & 0xFF) as u8,
            (((spn >> 16) & 0x07) as u8) << 5 | (fmi & 0x1F),
            (oc & 0x7F) | ((cm as u8) << 7),
        ]
    }

    #[test]
    fn parse_single_dtc() {
        // MIL 亮，其余灭；DTC：SPN 100 FMI 1 OC 5 CM 0
        let mut data = vec![0x01, 0x00];
        data.extend_from_slice(&dtc_bytes(100, 1, 5, false));

        let dm = Dm::parse(&data).unwrap();
        assert_eq!(dm.lamps.mil, Lamp::On);
        assert_eq!(dm.lamps.red, Lamp::Off);
        assert_eq!(dm.lamps.amber, Lamp::Off);
        assert_eq!(dm.lamps.protect, Lamp::Off);
        assert_eq!(dm.flashes.mil, Flash::Slow);
        assert_eq!(dm.count(), 1);

        let dtc = dm.dtcs().next().unwrap();
        assert_eq!(dtc.spn, 100);
        assert_eq!(dtc.fmi, 1);
        assert_eq!(dtc.oc, 5);
        assert!(!dtc.cm);
    }

    #[test]
    fn parse_max_values() {
        // SPN 524287 (0x7FFFF)、FMI 31、OC 127、CM 1
        let mut data = vec![0xFF, 0xFF];
        data.extend_from_slice(&dtc_bytes(0x7FFFF, 31, 127, true));

        let dm = Dm::parse(&data).unwrap();
        let dtc = dm.dtcs().next().unwrap();
        assert_eq!(dtc.spn, 0x7FFFF);
        assert_eq!(dtc.fmi, 31);
        assert_eq!(dtc.oc, 127);
        assert!(dtc.cm);
    }

    #[test]
    fn parse_multiple_dtcs() {
        let mut data = vec![0x05, 0x00];
        data.extend_from_slice(&dtc_bytes(100, 1, 3, false));
        data.extend_from_slice(&dtc_bytes(110, 0, 1, false));
        data.extend_from_slice(&dtc_bytes(190, 8, 2, false));

        let dm = Dm::parse(&data).unwrap();
        assert_eq!(dm.count(), 3);
        let v: Vec<(u32, u8)> = dm.dtcs().map(|d| (d.spn, d.fmi)).collect();
        assert_eq!(v, vec![(100, 1), (110, 0), (190, 8)]);
    }

    #[test]
    fn parse_short_payload() {
        assert!(Dm::parse(&[]).is_none());
        assert!(Dm::parse(&[0x01]).is_none());
        // 只有灯状态、没有 DTC：合法，0 条
        let dm = Dm::parse(&[0x00, 0x00]).unwrap();
        assert_eq!(dm.count(), 0);
    }

    #[test]
    fn trailing_partial_dtc_is_ignored() {
        let mut data = vec![0x00, 0x00];
        data.extend_from_slice(&dtc_bytes(100, 1, 5, false));
        data.extend_from_slice(&[0xAA, 0xBB]); // 不足 4 字节的尾巴
        let dm = Dm::parse(&data).unwrap();
        assert_eq!(dm.count(), 1);
        assert_eq!(dm.dtcs().next().unwrap().spn, 100);
    }

    #[test]
    fn lamps_decode_all_four() {
        // 0b11_01_00_01：protect=N/A, amber=On, red=Off, mil=On
        let dm = Dm::parse(&[0b11_01_00_01, 0x00]).unwrap();
        assert_eq!(dm.lamps.mil, Lamp::On);
        assert_eq!(dm.lamps.red, Lamp::Off);
        assert_eq!(dm.lamps.amber, Lamp::On);
        assert_eq!(dm.lamps.protect, Lamp::NotAvailable);
    }

    #[test]
    fn spn_and_fmi_tables() {
        assert_eq!(spn_name(100), Some("机油压力"));
        assert_eq!(spn_name(110), Some("冷却液温度"));
        assert_eq!(spn_name(190), Some("发动机转速"));
        // 厂商私有 SPN 不在表里
        assert_eq!(spn_name(999_999), None);

        assert_eq!(fmi_text(0), "数值超上限（最严重）");
        assert_eq!(fmi_text(1), "数值低于下限（最严重）");
        assert_eq!(fmi_text(31), "条件存在");
        assert_eq!(fmi_text(200), "未知");
    }
}
