//! 下行命令：类型安全的构造器。
//!
//! **核心原则**：`HOST_PROTOCOL.md` 里所有会被固件回 `BAD_ARG` 的条件，
//! 都在这一层用类型或校验拦下。固件的 `BAD_ARG` 因此只剩一种含义：
//! 固件与 APP 版本不一致。

use vci_core::can::CanFrame;
use vci_core::j1939;
use vci_core::link;
use vci_core::slip;

/// CAN 总线选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    /// CAN1 = J1939 口（接车）。
    Can1,
    /// CAN2 = CANEX 口。
    Can2,
}

impl Bus {
    /// 线上的 bus_id 字节。
    pub const fn id(self) -> u8 {
        match self {
            Bus::Can1 => 0,
            Bus::Can2 => 1,
        }
    }
}

/// CAN 波特率白名单（固件 `SET_CANx_BITRATE` 只认这 9 个）。
///
/// 不给自由输入：填非法值固件**静默忽略**，用户以为设成功了——
/// 这是 `HOST_PROTOCOL.md` §6 的坑之一。用枚举让非法值**构造不出来**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bps {
    K10,
    K20,
    K50,
    K100,
    K125,
    K250,
    K500,
    K800,
    M1,
}

impl Bps {
    /// 从任意数值解析，非白名单返回 `None`。
    pub const fn from_bps(v: u32) -> Option<Self> {
        Some(match v {
            10_000 => Bps::K10,
            20_000 => Bps::K20,
            50_000 => Bps::K50,
            100_000 => Bps::K100,
            125_000 => Bps::K125,
            250_000 => Bps::K250,
            500_000 => Bps::K500,
            800_000 => Bps::K800,
            1_000_000 => Bps::M1,
            _ => return None,
        })
    }

    /// 线上的 u32 值。
    pub const fn to_bps(self) -> u32 {
        match self {
            Bps::K10 => 10_000,
            Bps::K20 => 20_000,
            Bps::K50 => 50_000,
            Bps::K100 => 100_000,
            Bps::K125 => 125_000,
            Bps::K250 => 250_000,
            Bps::K500 => 500_000,
            Bps::K800 => 800_000,
            Bps::M1 => 1_000_000,
        }
    }

    /// 显示名（下拉框用）。
    pub const fn label(self) -> &'static str {
        match self {
            Bps::K10 => "10 kbps",
            Bps::K20 => "20 kbps",
            Bps::K50 => "50 kbps",
            Bps::K100 => "100 kbps",
            Bps::K125 => "125 kbps",
            Bps::K250 => "250 kbps (J1939)",
            Bps::K500 => "500 kbps",
            Bps::K800 => "800 kbps",
            Bps::M1 => "1 Mbps",
        }
    }

    /// 全部白名单值（UI 下拉框按此顺序）。
    pub const ALL: [Bps; 9] = [
        Bps::K10, Bps::K20, Bps::K50, Bps::K100,
        Bps::K125, Bps::K250, Bps::K500, Bps::K800, Bps::M1,
    ];
}

/// J1939 地址声明的源地址（`sa` 限制 0..=253 的类型化包装）。
///
/// 254 / 255 在 J1939-81 里分别是"不声明"和"全局地址"，都不能当 SA。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sa(u8);

impl Sa {
    /// 构造。`254..=255` 返回 `None`（固件会回 `BAD_ARG`，所以提前拦）。
    pub const fn new(v: u8) -> Option<Self> {
        if v <= j1939::ADDRESS_MAX {
            Some(Sa(v))
        } else {
            None
        }
    }

    /// 值。
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// K 线单帧载荷上限（固件接收缓冲 64 字节）。
pub const KLINE_MAX: usize = 64;

/// K 线波特率白名单（常用档位）。
///
/// 与 CAN 的 [`Bps`] 不同：固件 `SET_KLINE_BAUD` 直接调 `rx.set_baudrate(v)`，
/// 数值上接受任意 `u32`；这里列常用档位，避免下拉框里填出离谱值。
/// 默认 9600 与固件 `board::KLINE_BAUD` 一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KlineBps(u32);

impl KlineBps {
    /// 常用档位（UI 下拉框按此顺序）：
    /// 4800（KW1281 慢速）/ 9600 / 10400（ISO 9141-2、KWP2000 常用）/
    /// 38400 / 57600 / 115200。
    pub const ALL: [KlineBps; 6] = [
        KlineBps(4_800),
        KlineBps(9_600),
        KlineBps(10_400),
        KlineBps(38_400),
        KlineBps(57_600),
        KlineBps(115_200),
    ];

    /// 从数值构造；不在白名单里返回 `None`。
    pub const fn from_bps(v: u32) -> Option<Self> {
        match v {
            4_800 | 9_600 | 10_400 | 38_400 | 57_600 | 115_200 => Some(KlineBps(v)),
            _ => return None,
        }
    }

    /// 线上的 u32 值。
    pub const fn to_bps(self) -> u32 {
        self.0
    }
}

/// 下行命令。
#[derive(Debug, Clone)]
pub enum Command {
    /// 心跳探测，固件立即回一帧 STATUS。
    Ping,
    /// 设置 CAN1（J1939 口）波特率。注意 J1939 固定 250k。
    SetCan1Bitrate(Bps),
    /// 设置 CAN2（CANEX 口）波特率。
    SetCan2Bitrate(Bps),
    /// J1939 地址声明。ID 由固件按规范拼（`0x18EEFF00 | sa`），
    /// **不要**用 [`Command::SendCan`] 手拼地址声明帧。
    ClaimAddress {
        /// 源地址（0..=253，类型保证）。
        sa: Sa,
        /// 8 字节 NAME，按 J1939-81 的 64 位布局（小端）。
        name: u64,
    },
    /// 发一帧 CAN。
    SendCan {
        /// 目标总线。
        bus: Bus,
        /// 帧内容。标准帧 id > 0x7FF / 扩展帧 id > 0x1FFFFFFF 在这里拦下。
        frame: CanFrame,
    },
    /// 发一帧 K 线 / KW1281。
    ///
    /// ⚠️ Arctic603 V1.4 上 U5（L9637D）是 **DNP 不贴装**，焊盘与
    /// PC10/PC11 保留——手焊收发器后即可直接用，代码路径已通。
    SendKline { bytes: Vec<u8> },
    /// 设置 K 线波特率（固件热切换，下一次收发即生效）。
    ///
    /// V1.4 同样受 U5 DNP 限制；预留给焊了收发器的板子。
    SetKlineBaud(KlineBps),
    /// 软件复位（链路会断几秒）。
    Reset,
}

/// 命令构造失败的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeError {
    /// 标准帧 ID 超过 0x7FF，或扩展帧超过 0x1FFFFFFF。
    /// （固件不会静默截断，会回 BAD_ARG——但按设计根本不该上线。）
    CanIdOutOfRange {
        /// 是否扩展帧。
        extended: bool,
        /// 触发问题的值。
        id: u32,
    },
    /// K 线载荷超过 64 字节。
    KlineTooLong {
        /// 实际长度。
        len: usize,
    },
    /// 空载荷（K 线至少 1 字节才有意义）。
    EmptyPayload,
}

/// 命令构造器输出：写上线前的完整字节（link 帧 + SLIP 编码）。
///
/// 返回的 `Vec<u8>` 直接写给 BLE write 特征 / 串口即可。
pub(crate) fn build_bytes(cmd: &Command, seq: u16) -> Result<Vec<u8>, BridgeError> {
    // 1. 组 link 载荷（命令号 + 参数）
    let mut payload = [0u8; link::MAX_PAYLOAD];
    let plen = encode_payload(cmd, &mut payload)?;

    // 2. 组 link 帧
    let mut frame = [0u8; link::MAX_FRAME];
    let flen = link::build(
        link::msg::COMMAND,
        0, // 下行 flags 恒 0
        seq,
        &payload[..plen],
        &mut frame,
    )
    .expect("payload 已在 encode_payload 里保证 <= MAX_PAYLOAD");

    // 3. SLIP 编码
    let mut out = vec![0u8; slip::encoded_max(flen)];
    let n = slip::encode(&frame[..flen], &mut out)
        .expect("encoded_max 已保证缓冲够");
    out.truncate(n);
    Ok(out)
}

/// 组命令载荷：`命令号(1) + 参数`。
fn encode_payload(cmd: &Command, out: &mut [u8]) -> Result<usize, BridgeError> {
    match cmd {
        Command::Ping => {
            out[0] = link::cmd::PING;
            Ok(1)
        }
        Command::SetCan1Bitrate(bps) => {
            out[0] = link::cmd::SET_CAN1_BITRATE;
            out[1..5].copy_from_slice(&bps.to_bps().to_le_bytes());
            Ok(5)
        }
        Command::SetCan2Bitrate(bps) => {
            out[0] = link::cmd::SET_CAN2_BITRATE;
            out[1..5].copy_from_slice(&bps.to_bps().to_le_bytes());
            Ok(5)
        }
        Command::ClaimAddress { sa, name } => {
            out[0] = link::cmd::J1939_CLAIM_ADDRESS;
            out[1] = sa.get();
            out[2..10].copy_from_slice(&name.to_le_bytes());
            Ok(10)
        }
        Command::SendCan { bus, frame } => {
            // ID 范围前置校验——语义与固件 `send_can` 一致（bus.rs §1）：
            // 固件不会静默截断，APP 也不该把非法 ID 发上线。
            if frame.extended {
                if frame.id > 0x1FFF_FFFF {
                    return Err(BridgeError::CanIdOutOfRange {
                        extended: true,
                        id: frame.id,
                    });
                }
            } else if frame.id > 0x07FF {
                return Err(BridgeError::CanIdOutOfRange {
                    extended: false,
                    id: frame.id,
                });
            }
            out[0] = link::cmd::TX_CAN_FRAME;
            // CanFrame::encode 布局与上行 CAN_FRAME 载荷完全一致（协议约定）
            let n = frame
                .encode(bus.id(), &mut out[1..])
                .expect("out 剩余空间足够（MAX_PAYLOAD=512 >> 15）");
            Ok(1 + n)
        }
        Command::SendKline { bytes } => {
            if bytes.is_empty() {
                return Err(BridgeError::EmptyPayload);
            }
            if bytes.len() > KLINE_MAX {
                return Err(BridgeError::KlineTooLong { len: bytes.len() });
            }
            out[0] = link::cmd::TX_KLINE;
            out[1] = bytes.len() as u8;
            out[2..2 + bytes.len()].copy_from_slice(bytes);
            Ok(2 + bytes.len())
        }
        Command::SetKlineBaud(bps) => {
            out[0] = link::cmd::SET_KLINE_BAUD;
            out[1..5].copy_from_slice(&bps.to_bps().to_le_bytes());
            Ok(5)
        }
        Command::Reset => {
            out[0] = link::cmd::RESET;
            Ok(1)
        }
    }
}

// ---- 后面是给 Session 用的公共校验复用 ------------------------------

/// 校验 CAN 帧参数（供 Session 在 build_command 里提前返回）。
pub(crate) fn check_can(frame: &CanFrame) -> Result<(), BridgeError> {
    if frame.extended {
        if frame.id > 0x1FFF_FFFF {
            return Err(BridgeError::CanIdOutOfRange { extended: true, id: frame.id });
        }
    } else if frame.id > 0x07FF {
        return Err(BridgeError::CanIdOutOfRange { extended: false, id: frame.id });
    }
    Ok(())
}

/// 给测试用：直接暴露 payload 编码，便于逐字节断言。
#[cfg(test)]
pub(crate) fn payload_of(cmd: &Command) -> Result<Vec<u8>, BridgeError> {
    let mut buf = [0u8; link::MAX_PAYLOAD];
    let n = encode_payload(cmd, &mut buf)?;
    Ok(buf[..n].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bps_whitelist_roundtrip() {
        for b in Bps::ALL {
            assert_eq!(Bps::from_bps(b.to_bps()), Some(b));
        }
        // 非白名单一律 None（固件会静默忽略的值）
        for bad in [0u32, 3333, 33333, 125_001, 2_000_000, u32::MAX] {
            assert_eq!(Bps::from_bps(bad), None, "bqr {bad} 不该进白名单");
        }
    }

    #[test]
    fn sa_rejects_null_and_global() {
        assert_eq!(Sa::new(0), Some(Sa(0)));
        assert_eq!(Sa::new(253), Some(Sa(253)));
        assert_eq!(Sa::new(254), None, "254 = ADDRESS_NULL 不能当 SA");
        assert_eq!(Sa::new(255), None, "255 = 全局地址不能当 SA");
    }

    #[test]
    fn standard_id_over_7ff_is_rejected() {
        // CanFrame::new 会把 ID 掩到合法范围（标准帧 0x7FF / 扩展帧 0x1FFF_FFFF），
        // 所以「超范围」只能绕过构造函数、直接改字段来测 check_can 的兜底分支。
        let f = CanFrame::new(0x1_0000, &[1, 2, 3], true);
        assert!(check_can(&f).is_ok());

        let mut f = CanFrame::new(0, &[1], true);
        f.id = 0x2000_0000;
        assert_eq!(
            check_can(&f),
            Err(BridgeError::CanIdOutOfRange { extended: true, id: 0x2000_0000 })
        );

        let mut f = CanFrame::new(0, &[1], false);
        f.id = 0x800;
        assert_eq!(
            check_can(&f),
            Err(BridgeError::CanIdOutOfRange { extended: false, id: 0x800 })
        );
    }

    #[test]
    fn standard_frame_id_is_masked_by_constructor() {
        // CanFrame::new 对标准帧 id 会掩到 0x7FF，
        // 所以标准帧超范围在构造时就已收敛，check_can 拦的是扩展帧超范围。
        let f = CanFrame::new(0x1_0000, &[1], false);
        assert_eq!(f.id, 0);
    }

    #[test]
    fn claim_address_payload_layout() {
        let cmd = Command::ClaimAddress {
            sa: Sa::new(249).unwrap(),
            name: 0x0102_0304_0506_0708,
        };
        let p = payload_of(&cmd).unwrap();
        assert_eq!(p.len(), 10);
        assert_eq!(p[0], link::cmd::J1939_CLAIM_ADDRESS);
        assert_eq!(p[1], 249);
        assert_eq!(&p[2..10], &(0x0102_0304_0506_0708u64).to_le_bytes());
    }

    #[test]
    fn ping_payload_is_just_cmd() {
        let p = payload_of(&Command::Ping).unwrap();
        assert_eq!(p, vec![link::cmd::PING]);
    }

    #[test]
    fn full_wire_bytes_are_slip_framed() {
        // 完整链路：Command → link 帧 → SLIP。喂回 Session 应能解出 COMMAND 帧。
        let bytes = build_bytes(&Command::Ping, 7).unwrap();
        // SLIP 帧尾必须有 END
        assert_eq!(*bytes.last().unwrap(), slip::END);
        // 解回 link 帧
        let mut dec = vci_core::slip::Decoder::new();
        for &b in &bytes {
            dec.push(b);
        }
        let frame = dec.frame();
        let (hdr, payload) = vci_core::link::parse(frame).unwrap();
        assert_eq!(hdr.msg_type, link::msg::COMMAND);
        assert_eq!(hdr.seq, 7);
        assert_eq!(payload, &[link::cmd::PING]);
    }

    #[test]
    fn can_frame_payload_matches_rx_layout() {
        // 协议约定：TX_CAN_FRAME 载荷与上行 CAN_FRAME 布局完全一致。
        // 用 decode 验证 encode 的输出（同一对函数，自洽）。
        let cmd = Command::SendCan {
            bus: Bus::Can2,
            frame: CanFrame::new(0x18EE_FF00, &[0x11, 0x22, 0x33], true),
        };
        let p = payload_of(&cmd).unwrap();
        let (bus, frame) = CanFrame::decode(&p[1..]).unwrap();
        assert_eq!(bus, Bus::Can2.id());
        assert_eq!(frame.id, 0x18EE_FF00);
        assert!(frame.extended);
        assert_eq!(&frame.data[..frame.dlc as usize], &[0x11, 0x22, 0x33]);
    }

    #[test]
    fn kline_baud_whitelist_and_layout() {
        for b in KlineBps::ALL {
            assert_eq!(KlineBps::from_bps(b.to_bps()), Some(b));
        }
        for bad in [0u32, 1_200, 5_000, 20_000, 250_000, u32::MAX] {
            assert_eq!(KlineBps::from_bps(bad), None, "{bad} 不在 K 线白名单");
        }
        // SET_KLINE_BAUD 载荷：命令号(1) + u32 小端(4)
        let p = payload_of(&Command::SetKlineBaud(KlineBps::from_bps(10_400).unwrap())).unwrap();
        assert_eq!(p.len(), 5);
        assert_eq!(p[0], link::cmd::SET_KLINE_BAUD);
        assert_eq!(&p[1..5], &10_400u32.to_le_bytes());
    }

    #[test]
    fn send_kline_payload_layout() {
        let p = payload_of(&Command::SendKline {
            bytes: vec![0x68, 0x6A, 0xF1, 0x01, 0x00],
        })
        .unwrap();
        assert_eq!(p[0], link::cmd::TX_KLINE);
        assert_eq!(p[1], 5);
        assert_eq!(&p[2..], &[0x68, 0x6A, 0xF1, 0x01, 0x00]);
        // 空载荷与超长仍被拦
        assert_eq!(
            payload_of(&Command::SendKline { bytes: vec![] }),
            Err(BridgeError::EmptyPayload)
        );
        let err = payload_of(&Command::SendKline {
            bytes: vec![0u8; KLINE_MAX + 1],
        })
        .unwrap_err();
        assert_eq!(err, BridgeError::KlineTooLong { len: KLINE_MAX + 1 });
    }
}
