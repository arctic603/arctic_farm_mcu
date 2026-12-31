//! UDS（ISO 14229-1）服务层：常用 SID 的**请求编码**与**响应解析**。
//!
//! ## 边界
//!
//! - 只处理**应用层字节**：`Request::encode()` 产出 UDS 报文（不含 ISO-TP 头）；
//!   [`Request::to_can_frame`] 再套一帧 ISO-TP 单帧（≤ 7 字节的请求，便捷方法）。
//! - 多帧响应（例如 `0x19` 返回多条 DTC）由 [`crate::Session`] 的 ISO-TP
//!   重组器负责：重组完成后拿到的是**完整 UDS 报文**，再喂给 [`parse`] /
//!   [`parse_dtcs`] / [`parse_read_data`]。
//! - **多帧请求由 [`Tester`] 负责**：`begin()` 对 >7 字节的请求自动发首帧 FF，
//!   等 ECU 的流控帧 FC（[`Tester::on_flow_control`]）后按 BS / STmin 陆续发续帧
//!   （[`Tester::poll_tx`]）。
//! - **超时与 0x78 等待由 [`Tester`] 处理**：它登记「已发请求 → 等哪条应答」，
//!   超时判失败，收到 `7F xx 78`（ResponsePending）自动延长等待。
//!   它不含 IO，时间由调用方以毫秒传入（`now_ms`），方便单测与 APP 共用。
//!
//! ## 默认寻址（11 位）
//!
//! 物理寻址请求 `0x7E0..=0x7E7` → 应答 `0x7E8..=0x7EF`（见 [`response_id`]）；
//! 功能寻址 `0x7DF` 没有对应的唯一应答 ID。

use vci_core::can::CanFrame;
use vci_core::isotp;

/// UDS 服务号（Service Identifier）。
pub mod sid {
    /// 诊断会话控制。
    pub const DIAGNOSTIC_SESSION_CONTROL: u8 = 0x10;
    /// ECU 复位。
    pub const ECU_RESET: u8 = 0x11;
    /// 清除诊断信息（清 DTC）。
    pub const CLEAR_DIAGNOSTIC_INFORMATION: u8 = 0x14;
    /// 读取 DTC 信息。
    pub const READ_DTC_INFORMATION: u8 = 0x19;
    /// 按 ID 读数据（数据流）。
    pub const READ_DATA_BY_IDENTIFIER: u8 = 0x22;
    /// 安全访问。
    pub const SECURITY_ACCESS: u8 = 0x27;
    /// 按 ID 写数据。
    pub const WRITE_DATA_BY_IDENTIFIER: u8 = 0x2E;
    /// 按 ID 控制输入输出（动作测试）。
    pub const INPUT_OUTPUT_CONTROL_BY_IDENTIFIER: u8 = 0x2F;
    /// 例程控制（特殊功能：DPF 再生、自检等）。
    pub const ROUTINE_CONTROL: u8 = 0x31;
    /// 在线保持（TesterPresent）。
    pub const TESTER_PRESENT: u8 = 0x3E;
    /// 负响应。
    pub const NEGATIVE_RESPONSE: u8 = 0x7F;
}

/// `0x10` 会话类型（sub-function）。
pub mod session {
    /// 默认会话。
    pub const DEFAULT: u8 = 0x01;
    /// 编程会话。
    pub const PROGRAMMING: u8 = 0x02;
    /// 扩展会话。
    pub const EXTENDED: u8 = 0x03;
}

/// `0x11` 复位类型（sub-function）。
pub mod reset {
    /// 硬复位。
    pub const HARD: u8 = 0x01;
    /// 点火开关复位（key off/on）。
    pub const KEY_OFF_ON: u8 = 0x02;
    /// 软复位。
    pub const SOFT: u8 = 0x03;
}

/// `0x2F` 输入输出控制参数（ISO 14229-1 Annex E）。
///
/// `0x00`~`0x02` 的请求不带控制状态字节，`0x03` 必须带目标值字节。
pub mod io_control {
    /// 把控制权交还 ECU。
    pub const RETURN_CONTROL_TO_ECU: u8 = 0x00;
    /// 恢复默认值。
    pub const RESET_TO_DEFAULT: u8 = 0x01;
    /// 冻结当前状态。
    pub const FREEZE_CURRENT_STATE: u8 = 0x02;
    /// 短时调整到指定值（请求要带控制状态字节）。
    pub const SHORT_TERM_ADJUSTMENT: u8 = 0x03;
}

/// `0x31` 例程控制类型（sub-function）。
pub mod routine {
    /// 启动例程。
    pub const START: u8 = 0x01;
    /// 停止例程。
    pub const STOP: u8 = 0x02;
    /// 查询例程结果。
    pub const REQUEST_RESULTS: u8 = 0x03;
}

/// `0x19` 子功能。
pub mod dtc_sub {
    /// 按状态掩码上报 DTC（reportDTCByStatusMask）。
    pub const REPORT_BY_STATUS_MASK: u8 = 0x02;
}

/// 负响应码（NRC）。
pub mod nrc {
    /// 一般拒绝。
    pub const GENERAL_REJECT: u8 = 0x10;
    /// 服务不支持。
    pub const SERVICE_NOT_SUPPORTED: u8 = 0x11;
    /// 子功能不支持。
    pub const SUB_FUNCTION_NOT_SUPPORTED: u8 = 0x12;
    /// 报文长度不对 / 格式非法。
    pub const INCORRECT_MESSAGE_LENGTH: u8 = 0x13;
    /// 条件不满足。
    pub const CONDITIONS_NOT_CORRECT: u8 = 0x22;
    /// 请求顺序错误。
    pub const REQUEST_SEQUENCE_ERROR: u8 = 0x24;
    /// 请求超出范围。
    pub const REQUEST_OUT_OF_RANGE: u8 = 0x31;
    /// 安全访问被拒。
    pub const SECURITY_ACCESS_DENIED: u8 = 0x33;
    /// 密钥无效。
    pub const INVALID_KEY: u8 = 0x35;
    /// 超过尝试次数。
    pub const EXCEED_NUMBER_OF_ATTEMPTS: u8 = 0x36;
    /// 延时未到（锁定中）。
    pub const REQUIRED_TIME_DELAY_NOT_EXPIRED: u8 = 0x37;
    /// 响应挂起（稍后再来，**不是错误**）。
    pub const RESPONSE_PENDING: u8 = 0x78;
    /// 当前会话不支持该服务。
    pub const SERVICE_NOT_SUPPORTED_IN_ACTIVE_SESSION: u8 = 0x7F;
}

/// `0x19 02` 响应里的 DTC 状态位（ISO 14229-1 Annex D）。
pub mod dtc_status {
    /// 本次测试失败（当前故障）。
    pub const TEST_FAILED: u8 = 0x01;
    /// 本操作循环内测试失败过。
    pub const TEST_FAILED_THIS_OPERATION_CYCLE: u8 = 0x02;
    /// 待定故障。
    pub const PENDING_DTC: u8 = 0x04;
    /// 已确认故障。
    pub const CONFIRMED_DTC: u8 = 0x08;
    /// 上次清码后测试还没完成。
    pub const TEST_NOT_COMPLETED_SINCE_LAST_CLEAR: u8 = 0x10;
    /// 上次清码后测试失败过。
    pub const TEST_FAILED_SINCE_LAST_CLEAR: u8 = 0x20;
    /// 本操作循环内测试还没完成。
    pub const TEST_NOT_COMPLETED_THIS_OPERATION_CYCLE: u8 = 0x40;
    /// 请求点亮警告灯。
    pub const WARNING_INDICATOR_REQUESTED: u8 = 0x80;
}

/// 负响应码的中文描述（未知码原样返回「未知 NRC」）。
pub fn nrc_text(code: u8) -> &'static str {
    match code {
        nrc::GENERAL_REJECT => "一般拒绝",
        nrc::SERVICE_NOT_SUPPORTED => "服务不支持",
        nrc::SUB_FUNCTION_NOT_SUPPORTED => "子功能不支持",
        nrc::INCORRECT_MESSAGE_LENGTH => "长度或格式非法",
        nrc::CONDITIONS_NOT_CORRECT => "条件不满足",
        nrc::REQUEST_SEQUENCE_ERROR => "请求顺序错误",
        nrc::REQUEST_OUT_OF_RANGE => "请求超出范围",
        nrc::SECURITY_ACCESS_DENIED => "安全访问被拒",
        nrc::INVALID_KEY => "密钥无效",
        nrc::EXCEED_NUMBER_OF_ATTEMPTS => "超过尝试次数",
        nrc::REQUIRED_TIME_DELAY_NOT_EXPIRED => "锁定期未到",
        nrc::RESPONSE_PENDING => "响应挂起",
        nrc::SERVICE_NOT_SUPPORTED_IN_ACTIVE_SESSION => "当前会话不支持该服务",
        _ => "未知 NRC",
    }
}

/// 服务号的中文名（传请求 SID 或正响应 SID 都行；如 `0x22` / `0x62` 都返回「读数据」）。
pub fn sid_text(service: u8) -> &'static str {
    // 正响应 = 请求 SID + 0x40
    let req = if (0x40..=0x7E).contains(&service) {
        service - 0x40
    } else {
        service
    };
    match req {
        sid::DIAGNOSTIC_SESSION_CONTROL => "会话控制",
        sid::ECU_RESET => "ECU 复位",
        sid::CLEAR_DIAGNOSTIC_INFORMATION => "清除故障码",
        sid::READ_DTC_INFORMATION => "读故障码",
        sid::READ_DATA_BY_IDENTIFIER => "读数据",
        sid::SECURITY_ACCESS => "安全访问",
        sid::WRITE_DATA_BY_IDENTIFIER => "写数据",
        sid::INPUT_OUTPUT_CONTROL_BY_IDENTIFIER => "输入输出控制",
        sid::ROUTINE_CONTROL => "例程控制",
        sid::TESTER_PRESENT => "在线保持",
        _ => "未知服务",
    }
}

/// 负响应码是不是「还没处理完，稍后再等」（`0x78` ResponsePending）。
///
/// 引擎 ECU 的 `0x19` / 大块读数据经常会先回 `7F xx 78`，等一会儿才回正响应；
/// 调度层看到它应该**继续等**而不是当失败。
pub fn is_pending(code: u8) -> bool {
    code == nrc::RESPONSE_PENDING
}

/// 11 位物理寻址：请求 ID → 应答 ID（`0x7E0..=0x7E7` → `0x7E8..=0x7EF`）。
///
/// 功能寻址 `0x7DF` 没有对应应答 ID，返回 `None`。
pub fn response_id(request_id: u32) -> Option<u32> {
    if (0x7E0..=0x7E7).contains(&request_id) {
        Some(request_id + 8)
    } else {
        None
    }
}

/// 一条 UDS 请求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// `0x10` 切换会话。
    DiagnosticSession {
        /// [`session`] 里的常量。
        session: u8,
    },
    /// `0x11` ECU 复位。
    EcuReset {
        /// [`reset`] 里的常量。
        kind: u8,
    },
    /// `0x3E 00` 在线保持。
    TesterPresent,
    /// `0x22` 按 DID 读数据。
    ReadDataById {
        /// 数据标识符（如 `0xF190` = VIN）。
        did: u16,
    },
    /// `0x19 02` 按状态掩码读 DTC（`0xFF` = 全部）。
    ReadDtcByStatusMask {
        /// 状态掩码。
        mask: u8,
    },
    /// `0x14` 清除 DTC（`0xFF_FFFF` = 全部组）。
    ClearDtc {
        /// 3 字节 DTC 组。
        group: u32,
    },
    /// `0x2F` 按 DID 控制输入输出（动作测试）。
    IoControl {
        /// 被控制的 DID（输入/输出信号标识）。
        did: u16,
        /// 控制参数，见 [`io_control`]。
        option: u8,
        /// 控制状态字节（`SHORT_TERM_ADJUSTMENT` 必填，其余可以为空）。
        state: Vec<u8>,
    },
    /// `0x31` 例程控制（特殊功能）。
    RoutineControl {
        /// 子功能，见 [`routine`]。
        kind: u8,
        /// 例程标识（RID）。
        rid: u16,
        /// 例程输入数据（可空，内容由 ECU 规格定义）。
        data: Vec<u8>,
    },
    /// `0x27` 请求种子（`level` 为奇数，如 `0x01`）。
    SecuritySeed {
        /// 安全等级。
        level: u8,
    },
    /// `0x27` 发送密钥（`level` 为偶数，如 `0x02`）。
    SecurityKey {
        /// 安全等级。
        level: u8,
        /// 密钥字节。
        key: Vec<u8>,
    },
    /// 原始 UDS 报文（任意服务号 + 数据，不做语义解释）。
    ///
    /// 给「高级 UDS 控制台」用：用户在输入框里敲 `22 F1 90` 就能发，
    /// 不用等我们把每个服务都封装成枚举。
    Raw {
        /// 完整 UDS 报文（含 SID）。
        data: Vec<u8>,
    },
}

impl Request {
    /// 这条请求的服务号。
    pub fn sid(&self) -> u8 {
        match self {
            Request::DiagnosticSession { .. } => sid::DIAGNOSTIC_SESSION_CONTROL,
            Request::EcuReset { .. } => sid::ECU_RESET,
            Request::TesterPresent => sid::TESTER_PRESENT,
            Request::ReadDataById { .. } => sid::READ_DATA_BY_IDENTIFIER,
            Request::ReadDtcByStatusMask { .. } => sid::READ_DTC_INFORMATION,
            Request::ClearDtc { .. } => sid::CLEAR_DIAGNOSTIC_INFORMATION,
            Request::IoControl { .. } => sid::INPUT_OUTPUT_CONTROL_BY_IDENTIFIER,
            Request::RoutineControl { .. } => sid::ROUTINE_CONTROL,
            Request::SecuritySeed { .. } | Request::SecurityKey { .. } => sid::SECURITY_ACCESS,
            Request::Raw { data } => data.first().copied().unwrap_or(0),
        }
    }

    /// 编码成 UDS 报文（不含 ISO-TP 头）。
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Request::DiagnosticSession { session } => vec![sid::DIAGNOSTIC_SESSION_CONTROL, *session],
            Request::EcuReset { kind } => vec![sid::ECU_RESET, *kind],
            Request::TesterPresent => vec![sid::TESTER_PRESENT, 0x00],
            Request::ReadDataById { did } => {
                let b = did.to_be_bytes();
                vec![sid::READ_DATA_BY_IDENTIFIER, b[0], b[1]]
            }
            Request::ReadDtcByStatusMask { mask } => {
                vec![sid::READ_DTC_INFORMATION, dtc_sub::REPORT_BY_STATUS_MASK, *mask]
            }
            Request::ClearDtc { group } => {
                vec![
                    sid::CLEAR_DIAGNOSTIC_INFORMATION,
                    ((group >> 16) & 0xFF) as u8,
                    ((group >> 8) & 0xFF) as u8,
                    (group & 0xFF) as u8,
                ]
            }
            Request::IoControl { did, option, state } => {
                let b = did.to_be_bytes();
                let mut v = Vec::with_capacity(4 + state.len());
                v.push(sid::INPUT_OUTPUT_CONTROL_BY_IDENTIFIER);
                v.push(b[0]);
                v.push(b[1]);
                v.push(*option);
                v.extend_from_slice(state);
                v
            }
            Request::RoutineControl { kind, rid, data } => {
                let b = rid.to_be_bytes();
                let mut v = Vec::with_capacity(4 + data.len());
                v.push(sid::ROUTINE_CONTROL);
                v.push(*kind);
                v.push(b[0]);
                v.push(b[1]);
                v.extend_from_slice(data);
                v
            }
            Request::SecuritySeed { level } => vec![sid::SECURITY_ACCESS, *level],
            Request::SecurityKey { level, key } => {
                let mut v = Vec::with_capacity(2 + key.len());
                v.push(sid::SECURITY_ACCESS);
                v.push(*level);
                v.extend_from_slice(key);
                v
            }
            Request::Raw { data } => data.clone(),
        }
    }

    /// 封成 CAN 帧：ISO-TP **单帧**（11 位标准帧）。
    ///
    /// 编码后超过 7 字节（长 `SecurityKey` 或长 `Raw`）返回 `None`——
    /// 发多帧请走 [`Tester::begin`]，那里自动拆首帧 + 续帧。
    pub fn to_can_frame(&self, can_id: u32) -> Option<CanFrame> {
        let payload = self.encode();
        let mut buf = [0u8; 8];
        isotp::encode_single(&payload, &mut buf)?;
        Some(CanFrame::new(can_id, &buf, false))
    }
}

/// 解析后的 UDS 响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response<'a> {
    /// 正响应：`sid` 是应答服务号（= 请求 SID + 0x40），`data` 为 SID 之后的字节。
    Positive {
        /// 应答服务号。
        sid: u8,
        /// SID 之后的数据（不含 SID 本身）。
        data: &'a [u8],
    },
    /// 负响应（`0x7F`）：原请求 SID + 负响应码。
    Negative {
        /// 原请求的服务号。
        sid: u8,
        /// 负响应码，见 [`nrc`]。
        nrc: u8,
    },
}

/// 解析一条 UDS 响应报文（完整报文，**不含** ISO-TP 头）。
///
/// 空载荷或负响应不足 3 字节返回 `None`。
pub fn parse(data: &[u8]) -> Option<Response<'_>> {
    let sid = *data.first()?;
    if sid == self::sid::NEGATIVE_RESPONSE {
        if data.len() < 3 {
            return None;
        }
        return Some(Response::Negative {
            sid: data[1],
            nrc: data[2],
        });
    }
    Some(Response::Positive {
        sid,
        data: &data[1..],
    })
}

/// `0x19 02`（reportDTCByStatusMask）响应里的一条 DTC。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dtc {
    /// 3 字节原始 DTC。
    pub raw: u32,
    /// 状态字节，见 [`dtc_status`]。
    pub status: u8,
}

/// `0x19 02` 的解析结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtcList<'a> {
    /// 可用状态掩码（DTCStatusAvailabilityMask）。
    pub availability: u8,
    /// 原始 DTC 记录区（每条 4 字节）。
    records: &'a [u8],
}

impl<'a> DtcList<'a> {
    /// 逐条迭代 DTC（末尾不足 4 字节的残片会被忽略）。
    pub fn iter(&self) -> impl Iterator<Item = Dtc> + 'a {
        let records = self.records;
        records.chunks_exact(4).map(|r| Dtc {
            raw: ((r[0] as u32) << 16) | ((r[1] as u32) << 8) | r[2] as u32,
            status: r[3],
        })
    }

    /// DTC 条数。
    pub fn count(&self) -> usize {
        self.records.len() / 4
    }
}

/// 解析 `0x19 02` 的正响应。
///
/// 期望 `data` 形如 `59 02 <availability> [DTC(3) status(1)]*`（含 `0x59`）。
pub fn parse_dtcs(data: &[u8]) -> Option<DtcList<'_>> {
    if data.len() < 3 || data[0] != 0x59 || data[1] != dtc_sub::REPORT_BY_STATUS_MASK {
        return None;
    }
    Some(DtcList {
        availability: data[2],
        records: &data[3..],
    })
}

/// 解析 `0x22` 的正响应：`62 <DID_HI> <DID_LO> <数据...>`。
///
/// `did` 不匹配也返回 `None`（防止串了别的请求的响应）。
pub fn parse_read_data(data: &[u8], did: u16) -> Option<&[u8]> {
    if data.len() < 3 || data[0] != 0x62 {
        return None;
    }
    if u16::from_be_bytes([data[1], data[2]]) != did {
        return None;
    }
    Some(&data[3..])
}

/// 一次性事务的结果（owned，可跨调用保存）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// 正响应：`sid` 是应答服务号（= 请求 SID + 0x40）。
    Positive {
        /// 应答服务号。
        sid: u8,
        /// SID 之后的字节。
        data: Vec<u8>,
    },
    /// 负响应（`0x7F`）。
    Negative {
        /// 原请求服务号。
        sid: u8,
        /// 负响应码。
        nrc: u8,
    },
}

impl Answer {
    /// 从完整 UDS 报文解析成 owned 结果。
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        match parse(data)? {
            Response::Positive { sid, data } => Some(Answer::Positive {
                sid,
                data: data.to_vec(),
            }),
            Response::Negative { sid, nrc } => Some(Answer::Negative { sid, nrc }),
        }
    }

    /// 是否正响应。
    pub fn is_positive(&self) -> bool {
        matches!(self, Answer::Positive { .. })
    }
}

/// [`Tester::on_isotp`] 的返回：一条响应报文对当前等待意味着什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Await {
    /// 收到 `7F xx 78`（ResponsePending）——请求还在处理，等待已延长。
    Pending,
    /// 收到与当前请求匹配的应答，事务结束。
    Answer(Answer),
}

/// 时序检查告警（ISO 14229 P2 / P2*）。
///
/// 只提示、不终止等待；真正的超时仍由 `timeout_ms` 兜底。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimingWarn {
    /// 没收到 ECU 任何响应，已超过 P2（默认 50 ms）——ECU 不守 P2 或总线忙。
    P2 {
        /// 已等待（ms）。
        waited_ms: u64,
    },
    /// 收到过 `0x78`（ResponsePending）之后，超过 P2*（默认 5000 ms）仍无最终响应。
    P2Star {
        /// 自最后一次 `0x78` 起已等待（ms）。
        waited_ms: u64,
    },
}

/// [`Tester::on_flow_control`] 的结果：接收方流控帧对发送意味着什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowOutcome {
    /// 收到 CTS：可以继续发续帧（调 [`Tester::poll_tx`] 取）。
    Continue,
    /// 收到 WAIT：接收方还没准备好，等待已延长，继续等下一次 FC。
    Wait,
    /// 收到 OVERFLOW：接收方缓冲不够，事务已结束。
    Overflow,
    /// 与当前发送无关（ID 不对、没在等 FC、或流状态非法）。
    Ignored,
}

/// UDS 事务器：登记「发了哪条请求、等到什么时候」，并负责多帧请求的收发节奏。
///
/// 只做状态机，不碰 IO、不读时钟（`now_ms` 由调用方传入）。
/// 典型用法：
///
/// ```ignore
/// let frame = tester.begin(&Request::ReadDtcByStatusMask { mask: 0xFF }, now)?;
/// send_can(frame);
/// // 每次 Session 吐出 Event::IsoTp 时：
/// match tester.on_isotp(id, &data, now) {
///     Some(Await::Pending) => { /* 继续等 */ }
///     Some(Await::Answer(ans)) => { /* 事务结束 */ }
///     None => { /* 与当前请求无关的报文 */ }
/// }
/// // 每次 Session 吐出 Event::IsoTpFlow（收到 ECU 的流控帧）时：
/// tester.on_flow_control(id, flow, block, st_min, now);
/// // 每帧轮询（把续帧发出去 + 判超时）：
/// while let Some(f) = tester.poll_tx(now) { send_can(f); }
/// if tester.poll_timeout(now) { /* 超时 */ }
/// ```
///
/// 默认寻址 0x7E0 → 0x7E8；用 [`Tester::with_ids`] 可换。
#[derive(Debug, Clone)]
pub struct Tester {
    request_id: u32,
    response_id: u32,
    /// 29 位寻址（扩展帧）；默认 false = 11 位标准帧。
    extended: bool,
    timeout_ms: u64,
    /// 收到 `0x78`（ResponsePending）后追加的等待（ms）。
    pending_extend_ms: u64,
    /// 强制覆盖 ECU 流控帧里的 STmin（`None` = 跟随 ECU）。
    stmin_override: Option<u8>,
    /// ISO-TP 帧尾填充字节（默认 `0xCC`；可设 `0x00`）。
    fill: u8,
    /// P2（默认 50 ms）/ P2*（默认 5000 ms）时序告警阈值。
    p2_ms: u64,
    p2_star_ms: u64,
    pending: Option<Pending>,
    /// 发送侧分段状态机（单帧 / 首帧 + 续帧）。
    tx: isotp::Sender,
    /// 下一帧续帧最早可以发的时刻（ms），由 FC 的 STmin 决定。
    next_cf_ms: u64,
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    /// 请求服务号。
    sid: u8,
    /// 发出时刻。
    sent_ms: u64,
    /// 截止时刻。
    deadline_ms: u64,
    /// 收到过多少次 `0x78`。
    pending_count: u32,
    /// 最近一次 `0x78` 的时刻（P2* 计时起点；没收到过时 = `sent_ms`）。
    last_pending_ms: u64,
    /// 已就 P2 告过警（每事务一次）。
    p2_warned: bool,
    /// 已就 P2* 告过警（每事务一次）。
    p2_star_warned: bool,
}

impl Tester {
    /// 默认单次等待（毫秒）。
    pub const DEFAULT_TIMEOUT_MS: u64 = 1000;
    /// 收到 `0x78` 之后追加的等待（毫秒）。
    pub const PENDING_EXTEND_MS: u64 = 5000;

    /// 新建：默认 0x7E0 → 0x7E8，11 位寻址，超时 1 s，0x78 延长 5 s，填充 0xCC。
    pub fn new() -> Self {
        Self {
            request_id: 0x7E0,
            response_id: 0x7E8,
            extended: false,
            timeout_ms: Self::DEFAULT_TIMEOUT_MS,
            pending_extend_ms: Self::PENDING_EXTEND_MS,
            stmin_override: None,
            fill: isotp::PAD,
            p2_ms: Self::DEFAULT_P2_MS,
            p2_star_ms: Self::DEFAULT_P2_STAR_MS,
            pending: None,
            tx: isotp::Sender::new(),
            next_cf_ms: 0,
        }
    }

    /// 默认 P2（正常响应上限，ms）。
    pub const DEFAULT_P2_MS: u64 = 50;
    /// 默认 P2*（`0x78` 之后的响应上限，ms）。
    pub const DEFAULT_P2_STAR_MS: u64 = 5000;

    /// 是否 29 位寻址（扩展帧）。
    pub fn is_extended(&self) -> bool {
        self.extended
    }

    /// 设置 29 位寻址（`true` = 扩展帧，ID 如 `0x18DA00F1` / `0x18DAF100`）。
    pub fn set_extended(&mut self, extended: bool) {
        self.extended = extended;
    }

    /// 强制覆盖的多帧间隔（字节，`None` = 跟随 ECU 的 FC）。
    pub fn stmin_override(&self) -> Option<u8> {
        self.stmin_override
    }

    /// 设置强制覆盖的多帧间隔（`None` = 跟随 ECU 的 FC）。
    pub fn set_stmin_override(&mut self, st_min: Option<u8>) {
        self.stmin_override = st_min;
    }

    /// ISO-TP 帧尾填充字节。
    pub fn fill(&self) -> u8 {
        self.fill
    }

    /// 设置 ISO-TP 帧尾填充字节（`0x00` 或 `0xCC`，其它值按 `0xCC` 处理）。
    pub fn set_fill(&mut self, fill: u8) {
        self.fill = if fill == 0x00 { 0x00 } else { isotp::PAD };
    }

    /// 当前 P2 / P2* 阈值（ms）。
    pub fn p2(&self) -> (u64, u64) {
        (self.p2_ms, self.p2_star_ms)
    }

    /// 设置 P2 / P2* 阈值（ms）。下限 1 / 10。
    pub fn set_p2(&mut self, p2_ms: u64, p2_star_ms: u64) {
        self.p2_ms = p2_ms.max(1);
        self.p2_star_ms = p2_star_ms.max(10);
    }

    /// 实际使用的续帧间隔（ms）：有强制覆盖用覆盖值，否则用 FC 给的。
    fn effective_stmin_ms(&self) -> u32 {
        match self.stmin_override {
            Some(st) => isotp::st_min_ms(st),
            None => isotp::st_min_ms(self.tx.st_min()),
        }
    }

    /// 当前等待超时（毫秒）。
    pub fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }

    /// 收到 `0x78` 后追加的等待（毫秒）。
    pub fn pending_extend_ms(&self) -> u64 {
        self.pending_extend_ms
    }

    /// 修改等待超时（毫秒）。下限 10 ms（避免 0 表示"立刻超时"）。
    pub fn set_timeout_ms(&mut self, ms: u64) {
        self.timeout_ms = ms.max(10);
    }

    /// 修改 `0x78` 延长等待（毫秒）。下限 50 ms。
    pub fn set_pending_extend_ms(&mut self, ms: u64) {
        self.pending_extend_ms = ms.max(50);
    }

    /// 自定义请求 / 应答 ID。
    pub fn with_ids(request_id: u32, response_id: u32) -> Self {
        Self {
            request_id,
            response_id,
            ..Self::new()
        }
    }

    /// 请求 CAN ID。
    pub fn request_id(&self) -> u32 {
        self.request_id
    }

    /// 应答 CAN ID。
    pub fn response_id(&self) -> u32 {
        self.response_id
    }

    /// 是否有请求在等应答。
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    /// 是否还在发多帧请求（首帧已出、续帧没发完）。
    pub fn is_sending(&self) -> bool {
        self.pending.is_some() && self.tx.is_active()
    }

    /// 是否在等 ECU 的流控帧（FC）。
    pub fn waiting_flow(&self) -> bool {
        self.pending.is_some() && self.tx.waiting_fc()
    }

    /// 正在等的请求服务号。
    pub fn pending_sid(&self) -> Option<u8> {
        self.pending.map(|p| p.sid)
    }

    /// 收到过多少次 `0x78`（当前事务）。
    pub fn pending_count(&self) -> u32 {
        self.pending.map_or(0, |p| p.pending_count)
    }

    /// 发出请求：登记等待，返回要发上总线的**第一帧**（单帧或首帧 FF）。
    ///
    /// - ≤ 7 字节：返回 ISO-TP 单帧，发送侧即完成，直接等应答；
    /// - > 7 字节：返回首帧 FF，之后等 ECU 的流控帧（[`Self::on_flow_control`]）
    ///   再按 [`Self::poll_tx`] 陆续发续帧；
    /// - 空报文或超过 4095 字节返回 `None`（不登记等待）。
    ///
    /// 已有一条在等时会被新请求**覆盖**——调用方应先查 [`is_busy`](Self::is_busy)。
    pub fn begin(&mut self, req: &Request, now_ms: u64) -> Option<CanFrame> {
        let payload = req.encode();
        self.tx.set_pad(self.fill);
        let first = self.tx.start(&payload)?;
        let sid = req.sid();
        self.pending = Some(Pending {
            sid,
            sent_ms: now_ms,
            deadline_ms: now_ms + self.timeout_ms,
            pending_count: 0,
            last_pending_ms: now_ms,
            p2_warned: false,
            p2_star_warned: false,
        });
        self.next_cf_ms = now_ms;
        Some(CanFrame::new(self.request_id, &first, self.extended))
    }

    /// 喂一帧流控帧（接收方对首帧的回应）。
    ///
    /// 只有当前正在等 FC（首帧已发、续帧未完成）且 ID 是 [`response_id`]
    /// 时才生效。返回 [`FlowOutcome::Continue`] 后调 [`Self::poll_tx`] 取续帧。
    ///
    /// 等待 FC 期间同样受超时约束；WAIT 会把截止时间往后推一个 `timeout_ms`。
    ///
    /// [`response_id`]: Self::response_id
    pub fn on_flow_control(
        &mut self,
        can_id: u32,
        flow: u8,
        block: u8,
        st_min: u8,
        now_ms: u64,
    ) -> FlowOutcome {
        if can_id != self.response_id || self.pending.is_none() {
            return FlowOutcome::Ignored;
        }
        match self.tx.on_fc(flow, block, st_min) {
            isotp::FcOutcome::Continue => {
                // STmin 是**续帧之间**的最小间隔：第一帧续帧立刻发，
                // 之后的由 poll_tx 按 next_cf_ms 控制。
                self.next_cf_ms = now_ms;
                if let Some(p) = self.pending.as_mut() {
                    p.deadline_ms = now_ms + self.timeout_ms;
                }
                FlowOutcome::Continue
            }
            isotp::FcOutcome::Wait => {
                if let Some(p) = self.pending.as_mut() {
                    p.deadline_ms = now_ms + self.timeout_ms;
                }
                FlowOutcome::Wait
            }
            isotp::FcOutcome::Overflow => {
                self.pending = None;
                self.tx.cancel();
                FlowOutcome::Overflow
            }
            isotp::FcOutcome::Ignored => FlowOutcome::Ignored,
        }
    }

    /// 发送侧推进：到点就返回下一帧续帧（CF）。
    ///
    /// 没在发多帧、在等 FC、或 STmin 还没到 → 返回 `None`。
    /// 调用方可以循环取到 `None` 为止；发完最后一帧后，超时重新按「等应答」计时。
    pub fn poll_tx(&mut self, now_ms: u64) -> Option<CanFrame> {
        self.pending?;
        if !self.tx.is_active() || now_ms < self.next_cf_ms {
            return None;
        }
        match self.tx.next_frame() {
            isotp::TxStep::Frame(buf) => {
                let frame = CanFrame::new(self.request_id, &buf, self.extended);
                if self.tx.is_active() {
                    // 还有下一帧：按 STmin（或强制覆盖值）排下一次发送时刻
                    self.next_cf_ms = now_ms + self.effective_stmin_ms() as u64;
                } else if let Some(p) = self.pending.as_mut() {
                    // 最后一帧已发出：切到「等应答」的计时起点
                    p.sent_ms = now_ms;
                    p.deadline_ms = now_ms + self.timeout_ms;
                    p.last_pending_ms = now_ms;
                }
                Some(frame)
            }
            _ => None,
        }
    }

    /// 喂一条 ISO-TP 重组完成的报文。
    ///
    /// 返回 `None` 表示与当前等待无关（没有 pending、ID 不对、或不是这条请求的应答）。
    pub fn on_isotp(&mut self, can_id: u32, data: &[u8], now_ms: u64) -> Option<Await> {
        let p = self.pending?;
        if can_id != self.response_id {
            return None;
        }
        match parse(data)? {
            Response::Negative { sid, nrc } => {
                if sid != p.sid {
                    // 别的请求的拒绝，不理
                    return None;
                }
                if is_pending(nrc) {
                    // 0x78：继续等，把截止时间往后推
                    let extend = self.pending_extend_ms;
                    if let Some(pend) = self.pending.as_mut() {
                        pend.deadline_ms = now_ms + extend;
                        pend.pending_count = pend.pending_count.saturating_add(1);
                        pend.last_pending_ms = now_ms;
                    }
                    return Some(Await::Pending);
                }
                self.pending = None;
                self.tx.cancel();
                Some(Await::Answer(Answer::Negative { sid, nrc }))
            }
            Response::Positive { sid, data: body } => {
                // 正响应 SID = 请求 SID + 0x40，但对 0x3E（TesterPresent）等也成立
                if sid != p.sid.wrapping_add(0x40) {
                    return None;
                }
                self.pending = None;
                self.tx.cancel();
                Some(Await::Answer(Answer::Positive {
                    sid,
                    data: body.to_vec(),
                }))
            }
        }
    }

    /// 是否超时。超时时清掉等待并返回 `true`（**只返回一次**）。
    pub fn poll_timeout(&mut self, now_ms: u64) -> bool {
        match self.pending {
            Some(p) if now_ms >= p.deadline_ms => {
                self.pending = None;
                self.tx.cancel();
                true
            }
            _ => false,
        }
    }

    /// 时序检查（ISO 14229 P2 / P2*）：超阈值时给一次告警，不结束等待。
    ///
    /// - 还没收到任何响应（没收到过 `0x78`）：超过 P2（默认 50 ms）告 [`TimingWarn::P2`]；
    /// - 收到过 `0x78`：自最后一次 `0x78` 起超过 P2*（默认 5000 ms）告 [`TimingWarn::P2Star`]。
    ///
    /// 每个事务每个级别只报一次；正常响应 / 超时 / 取消后自然复位。
    pub fn poll_timing(&mut self, now_ms: u64) -> Option<TimingWarn> {
        let p2 = self.p2_ms;
        let p2_star = self.p2_star_ms;
        let p = self.pending.as_mut()?;
        if p.pending_count == 0 {
            let waited = now_ms.saturating_sub(p.sent_ms);
            if !p.p2_warned && waited >= p2 {
                p.p2_warned = true;
                return Some(TimingWarn::P2 { waited_ms: waited });
            }
        } else {
            let waited = now_ms.saturating_sub(p.last_pending_ms);
            if !p.p2_star_warned && waited >= p2_star {
                p.p2_star_warned = true;
                return Some(TimingWarn::P2Star { waited_ms: waited });
            }
        }
        None
    }

    /// 放弃当前等待（例如用户点了取消）。
    pub fn cancel(&mut self) {
        self.pending = None;
        self.tx.cancel();
    }

    /// 距超时还剩多少毫秒（没有等待返回 0）。
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        match self.pending {
            Some(p) => p.deadline_ms.saturating_sub(now_ms),
            None => 0,
        }
    }

    /// 已经等了多久（没有等待返回 0）。
    pub fn elapsed_ms(&self, now_ms: u64) -> u64 {
        match self.pending {
            Some(p) => now_ms.saturating_sub(p.sent_ms),
            None => 0,
        }
    }
}

impl Default for Tester {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_control_encode() {
        let r = Request::DiagnosticSession {
            session: session::EXTENDED,
        };
        assert_eq!(r.encode(), vec![0x10, 0x03]);
        assert_eq!(r.sid(), 0x10);
    }

    #[test]
    fn tester_present_encode() {
        assert_eq!(Request::TesterPresent.encode(), vec![0x3E, 0x00]);
    }

    #[test]
    fn read_did_encode_is_big_endian() {
        let r = Request::ReadDataById { did: 0xF190 };
        assert_eq!(r.encode(), vec![0x22, 0xF1, 0x90]);
    }

    #[test]
    fn read_dtc_and_clear_encode() {
        assert_eq!(
            Request::ReadDtcByStatusMask { mask: 0xFF }.encode(),
            vec![0x19, 0x02, 0xFF]
        );
        assert_eq!(
            Request::ClearDtc { group: 0xFF_FFFF }.encode(),
            vec![0x14, 0xFF, 0xFF, 0xFF]
        );
        assert_eq!(
            Request::ClearDtc { group: 0x12_34_56 }.encode(),
            vec![0x14, 0x12, 0x34, 0x56]
        );
    }

    #[test]
    fn ecu_reset_encode() {
        assert_eq!(
            Request::EcuReset { kind: reset::SOFT }.encode(),
            vec![0x11, 0x03]
        );
    }

    #[test]
    fn io_control_and_routine_encode() {
        // 2F：DID 大端 + 控制参数 + 控制状态（0x03 短期调整必带）
        let io = Request::IoControl {
            did: 0x1234,
            option: io_control::SHORT_TERM_ADJUSTMENT,
            state: vec![0x01, 0x02],
        };
        assert_eq!(io.sid(), 0x2F);
        assert_eq!(io.encode(), vec![0x2F, 0x12, 0x34, 0x03, 0x01, 0x02]);
        // 0x00 交还控制权：可以不带控制状态
        let io2 = Request::IoControl {
            did: 0x9B00,
            option: io_control::RETURN_CONTROL_TO_ECU,
            state: vec![],
        };
        assert_eq!(io2.encode(), vec![0x2F, 0x9B, 0x00, 0x00]);
        // 31：子功能 + RID 大端 + 例程数据（可空）
        let rc = Request::RoutineControl {
            kind: routine::START,
            rid: 0x0203,
            data: vec![],
        };
        assert_eq!(rc.sid(), 0x31);
        assert_eq!(rc.encode(), vec![0x31, 0x01, 0x02, 0x03]);
        let rc2 = Request::RoutineControl {
            kind: routine::REQUEST_RESULTS,
            rid: 0xFF00,
            data: vec![0xAA],
        };
        assert_eq!(rc2.encode(), vec![0x31, 0x03, 0xFF, 0x00, 0xAA]);
        // 正响应 SID 的中文名（6F / 71 减 0x40 后命中）
        assert_eq!(sid_text(0x6F), "输入输出控制");
        assert_eq!(sid_text(0x71), "例程控制");
    }

    #[test]
    fn security_access_encode() {
        assert_eq!(
            Request::SecuritySeed { level: 0x01 }.encode(),
            vec![0x27, 0x01]
        );
        assert_eq!(
            Request::SecurityKey {
                level: 0x02,
                key: vec![0xDE, 0xAD, 0xBE, 0xEF],
            }
            .encode(),
            vec![0x27, 0x02, 0xDE, 0xAD, 0xBE, 0xEF]
        );
    }

    #[test]
    fn raw_request_passes_through() {
        let r = Request::Raw {
            data: vec![0x22, 0xF1, 0x90],
        };
        assert_eq!(r.sid(), 0x22);
        assert_eq!(r.encode(), vec![0x22, 0xF1, 0x90]);
        let f = r.to_can_frame(0x7E0).unwrap();
        assert_eq!(&f.data[..4], &[0x03, 0x22, 0xF1, 0x90]);
        // 空报文 sid 回 0（调用方会先拦空报文）
        assert_eq!(Request::Raw { data: vec![] }.sid(), 0);
        // 超过 ISO-TP 单帧 7 字节 → 没有单帧
        assert!(Request::Raw { data: vec![0u8; 8] }
            .to_can_frame(0x7E0)
            .is_none());
    }

    #[test]
    fn to_can_frame_wraps_isotp_single_frame() {
        let f = Request::ReadDtcByStatusMask { mask: 0xFF }
            .to_can_frame(0x7E0)
            .unwrap();
        assert_eq!(f.id, 0x7E0);
        assert!(!f.extended);
        assert_eq!(f.dlc, 8);
        assert_eq!(&f.data[..4], &[0x03, 0x19, 0x02, 0xFF]);
        assert_eq!(&f.data[4..], &[isotp::PAD; 4]);
    }

    #[test]
    fn long_request_has_no_single_frame() {
        // 2 + 8 = 10 字节，超过 ISO-TP 单帧 7 字节上限
        let r = Request::SecurityKey {
            level: 0x02,
            key: vec![0; 8],
        };
        assert_eq!(r.encode().len(), 10);
        assert!(r.to_can_frame(0x7E0).is_none());
    }

    #[test]
    fn parse_positive_and_negative() {
        assert_eq!(
            parse(&[0x59, 0x02, 0xFF]),
            Some(Response::Positive {
                sid: 0x59,
                data: &[0x02, 0xFF],
            })
        );
        assert_eq!(
            parse(&[0x7F, 0x22, 0x31]),
            Some(Response::Negative { sid: 0x22, nrc: 0x31 })
        );
    }

    #[test]
    fn parse_rejects_empty_and_short_negative() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0x7F, 0x22]), None);
    }

    #[test]
    fn parse_dtcs_reads_records() {
        let data = [
            0x59, 0x02, 0xFF, // 正响应 + 可用性掩码
            0x11, 0x22, 0x33, 0x09, // 第 1 条：DTC 0x112233，状态 0x09
            0x44, 0x55, 0x66, 0x08, // 第 2 条：DTC 0x445566，状态 0x08
        ];
        let list = parse_dtcs(&data).unwrap();
        assert_eq!(list.availability, 0xFF);
        assert_eq!(list.count(), 2);
        let v: Vec<(u32, u8)> = list.iter().map(|d| (d.raw, d.status)).collect();
        assert_eq!(v, vec![(0x112233, 0x09), (0x445566, 0x08)]);
    }

    #[test]
    fn parse_dtcs_ignores_trailing_fragment() {
        let data = [0x59, 0x02, 0xFF, 0x11, 0x22, 0x33, 0x09, 0xAA, 0xBB];
        let list = parse_dtcs(&data).unwrap();
        assert_eq!(list.count(), 1);
        assert_eq!(list.iter().next().unwrap().raw, 0x112233);
    }

    #[test]
    fn parse_dtcs_rejects_wrong_subfunction() {
        assert!(parse_dtcs(&[0x59, 0x04, 0xFF]).is_none());
        assert!(parse_dtcs(&[0x59, 0x02]).is_none());
        assert!(parse_dtcs(&[]).is_none());
    }

    #[test]
    fn parse_read_data_checks_did() {
        let data = [0x62, 0xF1, 0x90, b'A', b'B'];
        assert_eq!(parse_read_data(&data, 0xF190), Some(&b"AB"[..]));
        assert_eq!(parse_read_data(&data, 0xF191), None);
        assert_eq!(parse_read_data(&[0x62, 0xF1], 0xF190), None);
    }

    #[test]
    fn response_id_maps_physical_addressing() {
        assert_eq!(response_id(0x7E0), Some(0x7E8));
        assert_eq!(response_id(0x7E7), Some(0x7EF));
        // 功能寻址与已是响应 ID 的不映射
        assert_eq!(response_id(0x7DF), None);
        assert_eq!(response_id(0x7E8), None);
    }

    #[test]
    fn nrc_text_and_pending() {
        assert_eq!(nrc_text(0x31), "请求超出范围");
        assert_eq!(nrc_text(0x78), "响应挂起");
        assert_eq!(nrc_text(0xE0), "未知 NRC");
        assert!(is_pending(0x78));
        assert!(!is_pending(0x31));
    }

    #[test]
    fn service_names_cover_request_and_response_sids() {
        assert_eq!(sid_text(0x22), "读数据");
        assert_eq!(sid_text(0x62), "读数据");
        assert_eq!(sid_text(0x59), "读故障码");
        assert_eq!(sid_text(0x10), "会话控制");
        assert_eq!(sid_text(0xEE), "未知服务");
    }

    // ---------------- Tester（事务层） ----------------

    #[test]
    fn tester_matches_positive_response_and_clears_pending() {
        let mut t = Tester::new();
        assert!(!t.is_busy());
        let f = t
            .begin(&Request::ReadDtcByStatusMask { mask: 0xFF }, 100)
            .unwrap();
        assert_eq!(f.id, 0x7E0);
        assert!(t.is_busy());
        assert_eq!(t.pending_sid(), Some(0x19));
        assert_eq!(t.elapsed_ms(130), 30);
        assert_eq!(t.remaining_ms(130), 970);

        let out = t.on_isotp(0x7E8, &[0x59, 0x02, 0xFF], 150);
        assert_eq!(
            out,
            Some(Await::Answer(Answer::Positive {
                sid: 0x59,
                data: vec![0x02, 0xFF],
            }))
        );
        assert!(!t.is_busy());
        // 事务结束后再来报文不再匹配
        assert_eq!(t.on_isotp(0x7E8, &[0x59, 0x02, 0xFF], 160), None);
    }

    #[test]
    fn tester_matches_negative_response() {
        let mut t = Tester::new();
        t.begin(
            &Request::DiagnosticSession {
                session: session::DEFAULT,
            },
            0,
        )
        .unwrap();
        let out = t.on_isotp(0x7E8, &[0x7F, 0x10, 0x12], 10);
        assert_eq!(
            out,
            Some(Await::Answer(Answer::Negative { sid: 0x10, nrc: 0x12 }))
        );
        assert!(!t.is_busy());
    }

    #[test]
    fn response_pending_extends_deadline_and_keeps_waiting() {
        let mut t = Tester::new();
        t.begin(&Request::ReadDtcByStatusMask { mask: 0xFF }, 0)
            .unwrap();
        // 500 ms 时先回 0x78：不结束事务，并延长到 500 + 5000
        assert_eq!(
            t.on_isotp(0x7E8, &[0x7F, 0x19, 0x78], 500),
            Some(Await::Pending)
        );
        assert!(t.is_busy());
        assert_eq!(t.pending_count(), 1);
        assert_eq!(t.remaining_ms(500), Tester::PENDING_EXTEND_MS);
        // 超过原 1 s 也不超时
        assert!(!t.poll_timeout(1200));
        // 随后真正的应答到达
        let out = t.on_isotp(0x7E8, &[0x59, 0x02, 0xFF], 2200);
        assert!(matches!(out, Some(Await::Answer(Answer::Positive { sid: 0x59, .. }))));
        assert!(!t.is_busy());
    }

    #[test]
    fn timeout_fires_once() {
        let mut t = Tester::new();
        t.begin(&Request::TesterPresent, 1000).unwrap();
        assert!(!t.poll_timeout(1999));
        assert!(t.poll_timeout(2000));
        assert!(!t.poll_timeout(2500), "超时只报一次");
        assert!(!t.is_busy());
    }

    #[test]
    fn timeout_and_pending_extend_are_configurable() {
        let mut t = Tester::new();
        assert_eq!(t.timeout_ms(), Tester::DEFAULT_TIMEOUT_MS);
        assert_eq!(t.pending_extend_ms(), Tester::PENDING_EXTEND_MS);
        // 下限保护
        t.set_timeout_ms(0);
        assert_eq!(t.timeout_ms(), 10);
        t.set_pending_extend_ms(0);
        assert_eq!(t.pending_extend_ms(), 50);

        t.set_timeout_ms(300);
        t.set_pending_extend_ms(800);
        t.begin(&Request::ReadDtcByStatusMask { mask: 0xFF }, 0)
            .unwrap();
        assert!(!t.poll_timeout(299));
        // 0x78 按配置的 800 ms 延长
        assert_eq!(
            t.on_isotp(0x7E8, &[0x7F, 0x19, 0x78], 200),
            Some(Await::Pending)
        );
        assert_eq!(t.remaining_ms(200), 800);
        assert!(!t.poll_timeout(999));
        assert!(t.poll_timeout(1000));
    }

    #[test]
    fn unrelated_frames_are_ignored() {
        let mut t = Tester::new();
        t.begin(&Request::ReadDataById { did: 0xF190 }, 0).unwrap();
        // 别的响应 ID
        assert_eq!(t.on_isotp(0x7E9, &[0x62, 0xF1, 0x90], 1), None);
        // 同 ID 但 SID 对不上（别的请求的负响应 —— 如 0x19，不是当前等着的 0x22）
        assert_eq!(t.on_isotp(0x7E8, &[0x59, 0x02, 0xFF], 1), None);
        assert_eq!(t.on_isotp(0x7E8, &[0x7F, 0x19, 0x31], 1), None);
        assert!(t.is_busy(), "无关报文不能结束事务");
        // 畸形报文（不足 3 字节的负响应）
        assert_eq!(t.on_isotp(0x7E8, &[0x7F, 0x22], 1), None);
        assert!(t.is_busy());
    }

    #[test]
    fn tester_rejects_empty_and_too_long_request() {
        let mut t = Tester::new();
        assert!(t.begin(&Request::Raw { data: vec![] }, 0).is_none());
        assert!(t
            .begin(
                &Request::Raw {
                    data: vec![0u8; isotp::FF_MAX_LEN + 1],
                },
                0
            )
            .is_none());
        assert!(!t.is_busy());
    }

    // ---------------- Tester：发送侧多帧 ----------------

    #[test]
    fn tester_multiframe_ff_then_cf_after_cts() {
        let mut t = Tester::new();
        // 20 字节请求：FF 带 6 字节 + 2 帧 CF（7 + 7）
        let mut data = vec![0x2E, 0xAB];
        data.extend(0x10u8..0x10 + 18);
        assert_eq!(data.len(), 20);

        let f = t.begin(&Request::Raw { data: data.clone() }, 0).unwrap();
        assert_eq!(f.id, 0x7E0);
        assert_eq!(&f.data[..2], &[0x10, 0x14]); // FF，总长 20
        assert_eq!(&f.data[2..8], &data[..6]);
        assert!(t.is_busy());
        assert!(t.is_sending());
        assert!(t.waiting_flow());

        // 没收到 FC 之前不出续帧；错的 ID 忽略
        assert!(t.poll_tx(5).is_none());
        assert_eq!(
            t.on_flow_control(0x7E9, isotp::fs::CTS, 0, 0, 10),
            FlowOutcome::Ignored
        );
        assert!(t.poll_tx(10).is_none());

        // FC：CTS / BS=0 / STmin=0
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::CTS, 0, 0, 20),
            FlowOutcome::Continue
        );
        assert!(!t.waiting_flow());

        let cf1 = t.poll_tx(20).unwrap();
        assert_eq!(cf1.id, 0x7E0);
        assert_eq!(cf1.data[0], 0x21);
        assert_eq!(&cf1.data[1..8], &data[6..13]);

        let cf2 = t.poll_tx(20).unwrap();
        assert_eq!(cf2.data[0], 0x22);
        assert_eq!(&cf2.data[1..8], &data[13..20]);

        // 发完了：不再有续帧，进入等应答
        assert!(!t.is_sending());
        assert!(t.poll_tx(20).is_none());
        assert!(t.is_busy());

        // ECU 正响应（0x2E 的正响应是 0x6E）
        let out = t.on_isotp(0x7E8, &[0x6E, 0xF1, 0x90], 60);
        assert_eq!(
            out,
            Some(Await::Answer(Answer::Positive {
                sid: 0x6E,
                data: vec![0xF1, 0x90],
            }))
        );
        assert!(!t.is_busy());
    }

    #[test]
    fn tester_multiframe_respects_st_min() {
        let mut t = Tester::new();
        let data: Vec<u8> = (0u8..20).collect();
        t.begin(&Request::Raw { data }, 0).unwrap();
        // STmin = 20 ms
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::CTS, 0, 20, 100),
            FlowOutcome::Continue
        );
        // STmin 约束的是续帧之间：第一帧续帧立刻发
        assert!(t.poll_tx(100).is_some());
        assert!(t.poll_tx(110).is_none(), "STmin 没到不能发");
        assert!(t.poll_tx(120).is_some());
        assert!(!t.is_sending());
    }

    #[test]
    fn tester_multiframe_respects_block_size() {
        let mut t = Tester::new();
        // 25 字节：FF 6 + CF1 7 + CF2 7 + CF3 5 → 3 帧续帧
        let data: Vec<u8> = (0u8..25).collect();
        t.begin(&Request::Raw { data }, 0).unwrap();
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::CTS, 2, 0, 10),
            FlowOutcome::Continue
        );
        assert_eq!(t.poll_tx(10).unwrap().data[0], 0x21);
        assert_eq!(t.poll_tx(10).unwrap().data[0], 0x22);
        // 一个块（2 帧）发完，等下一个 FC
        assert!(t.poll_tx(10).is_none());
        assert!(t.waiting_flow());
        assert!(t.is_sending());
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::CTS, 2, 0, 20),
            FlowOutcome::Continue
        );
        assert_eq!(t.poll_tx(20).unwrap().data[0], 0x23);
        assert!(!t.is_sending());
        assert!(!t.waiting_flow());
    }

    #[test]
    fn tester_multiframe_overflow_aborts() {
        let mut t = Tester::new();
        let data: Vec<u8> = (0u8..20).collect();
        t.begin(&Request::Raw { data }, 0).unwrap();
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::OVERFLOW, 0, 0, 10),
            FlowOutcome::Overflow
        );
        assert!(!t.is_busy());
        assert!(!t.is_sending());
        assert!(t.poll_tx(10).is_none());
    }

    #[test]
    fn tester_multiframe_wait_extends_deadline() {
        let mut t = Tester::new();
        let data: Vec<u8> = (0u8..20).collect();
        t.begin(&Request::Raw { data }, 0).unwrap();
        // 900 ms 时 FC = WAIT：延长等待，不超时
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::WAIT, 0, 0, 900),
            FlowOutcome::Wait
        );
        assert!(t.waiting_flow());
        assert!(!t.poll_timeout(1200));
        assert!(t.poll_tx(1200).is_none());
        // 1500 ms 等到 CTS
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::CTS, 0, 0, 1500),
            FlowOutcome::Continue
        );
        assert!(t.poll_tx(1500).is_some());
    }

    #[test]
    fn tester_multiframe_waiting_fc_times_out() {
        let mut t = Tester::new();
        let data: Vec<u8> = (0u8..20).collect();
        t.begin(&Request::Raw { data }, 100).unwrap();
        assert!(!t.poll_timeout(1099));
        assert!(t.poll_timeout(1100));
        assert!(!t.is_busy());
        assert!(!t.is_sending());
        // 超时后 FC 再来也没用
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::CTS, 0, 0, 1200),
            FlowOutcome::Ignored
        );
    }

    #[test]
    fn custom_ids_and_cancel() {
        let mut t = Tester::with_ids(0x7E1, 0x7E9);
        assert_eq!(t.request_id(), 0x7E1);
        assert_eq!(t.response_id(), 0x7E9);
        let f = t.begin(&Request::TesterPresent, 0).unwrap();
        assert_eq!(f.id, 0x7E1);
        assert_eq!(t.on_isotp(0x7E8, &[0x7E, 0x00], 1), None);
        assert_eq!(
            t.on_isotp(0x7E9, &[0x7E, 0x00], 1),
            Some(Await::Answer(Answer::Positive {
                sid: 0x7E,
                data: vec![0x00],
            }))
        );
        // cancel 之后不再等
        t.begin(&Request::TesterPresent, 2).unwrap();
        t.cancel();
        assert!(!t.is_busy());
        assert_eq!(t.remaining_ms(2), 0);
        assert_eq!(t.elapsed_ms(2), 0);
    }

    #[test]
    fn answer_from_bytes_roundtrip() {
        assert_eq!(
            Answer::from_bytes(&[0x50, 0x03, 0x00, 0x32, 0x01, 0xF4]),
            Some(Answer::Positive {
                sid: 0x50,
                data: vec![0x03, 0x00, 0x32, 0x01, 0xF4],
            })
        );
        assert_eq!(
            Answer::from_bytes(&[0x7F, 0x19, 0x7F]),
            Some(Answer::Negative { sid: 0x19, nrc: 0x7F })
        );
        assert_eq!(Answer::from_bytes(&[]), None);
        assert!(Answer::from_bytes(&[0x50, 0x03]).unwrap().is_positive());
        assert!(!Answer::from_bytes(&[0x7F, 0x19, 0x7F]).unwrap().is_positive());
    }

    #[test]
    fn tester_fill_and_stmin_override() {
        let mut t = Tester::new();
        t.set_fill(0x00);
        assert_eq!(t.fill(), 0);
        let f = t.begin(&Request::TesterPresent, 0).unwrap();
        assert_eq!(&f.data[..2], &[0x02, 0x3E]);
        assert_eq!(&f.data[2..], &[0x00; 6]);
        // 其它值按 0xCC 处理
        t.set_fill(0x55);
        assert_eq!(t.fill(), isotp::PAD);

        // 多帧：ECU 给 STmin=0，但强制覆盖 30 ms
        t.set_stmin_override(Some(30));
        assert_eq!(t.stmin_override(), Some(30));
        let data: Vec<u8> = (0u8..20).collect();
        t.begin(&Request::Raw { data }, 0).unwrap();
        assert_eq!(
            t.on_flow_control(0x7E8, isotp::fs::CTS, 0, 0, 10),
            FlowOutcome::Continue
        );
        assert!(t.poll_tx(10).is_some());
        assert!(t.poll_tx(30).is_none(), "覆盖后的 STmin=30 ms");
        assert!(t.poll_tx(40).is_some());
    }

    #[test]
    fn tester_extended_addressing() {
        let mut t = Tester::with_ids(0x18DA_00F1, 0x18DA_F100);
        t.set_extended(true);
        assert!(t.is_extended());
        let f = t.begin(&Request::TesterPresent, 0).unwrap();
        assert!(f.extended);
        assert_eq!(f.id, 0x18DA_00F1);
        assert_eq!(
            t.on_isotp(0x18DA_F100, &[0x7E, 0x00], 5),
            Some(Await::Answer(Answer::Positive {
                sid: 0x7E,
                data: vec![0x00],
            }))
        );
    }

    #[test]
    fn tester_p2_timing_warnings() {
        let mut t = Tester::new();
        assert_eq!(t.p2(), (50, 5000));
        t.begin(&Request::TesterPresent, 100).unwrap();
        assert_eq!(t.poll_timing(149), None);
        assert_eq!(t.poll_timing(150), Some(TimingWarn::P2 { waited_ms: 50 }));
        // 同一事务只报一次
        assert_eq!(t.poll_timing(160), None);
        // 收到 0x78 后改看 P2*
        assert_eq!(
            t.on_isotp(0x7E8, &[0x7F, 0x3E, 0x78], 200),
            Some(Await::Pending)
        );
        assert_eq!(t.poll_timing(200 + 4999), None);
        assert_eq!(
            t.poll_timing(200 + 5000),
            Some(TimingWarn::P2Star { waited_ms: 5000 })
        );
        assert_eq!(t.poll_timing(6000), None);
        // 正常响应后不再告警
        t.cancel();
        t.begin(&Request::TesterPresent, 10000).unwrap();
        assert_eq!(
            t.poll_timing(10100),
            Some(TimingWarn::P2 { waited_ms: 100 })
        );
        assert!(t.on_isotp(0x7E8, &[0x7E, 0x00], 10150).is_some());
        assert_eq!(t.poll_timing(20000), None);
    }
}
