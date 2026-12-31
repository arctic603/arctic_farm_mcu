//! ArcticFarmer —— Arctic603 农机诊断 PC 端（Tauri 2 后端）。
//!
//! 职责很薄：把 [`vci_bridge`] 的 [`Session`]（协议状态机）和
//! [`transport`] 的三种字节通道包成几个 `#[tauri::command]`，
//! 前端（`web/`）是纯静态 HTML/CSS/JS，通过 `invoke` 调过来。
//!
//! 事件流：前端每 20 ms 调一次 [`poll`]，后端把收到的字节喂给 Session，
//! 再把 `Vec<Event>` 压成「表格行」（[`Row`]）返回。前端只负责画表格。
//!
//! ## 为什么表格行不是 Event
//!
//! `Event` 是协议的中间表示（J1939 / ISO-TP / ACK / ADC……），
//! 直接序列化给前端会让 JS 里也写一遍协议解析。这里在 Rust 侧就
//! 折算成「一行一帧」的列（时间 / 通道 / ID / 类型 / 方向 /
//! 长度 / 数据 / 解析），前端只做渲染和内联过滤。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dbc;
mod transport;
mod vci;

use std::io::Write;
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;
use tauri::{Manager, State};

use vci_bridge::uds::{self, Answer, Await, Tester};
use vci_bridge::{signals, AckOutcome, Bps, Bus, Command, Event, KlineBps, LinkStats, Sa, Session};
use vci_core::adc;
use vci_core::can::CanFrame;
use vci_core::dm;
use vci_core::j1939;

use transport::Transport;

/// 一条表格行（前端直接渲染）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Row {
    /// 连接后的毫秒数。
    t: u64,
    /// 行类别：`can` / `j1939` / `isotp` / `kline` / `ack` / `err` / `warn`。
    kind: &'static str,
    /// 通道名：`CAN1` / `CAN2` / `K线` / 空。
    ch: &'static str,
    /// 帧 ID（已格式化）。
    id: String,
    /// 帧类型：`STD` / `EXT` / `J1939` / `ISO-TP` / `KLINE` / `ACK` / `ERR` / `WARN` / `INFO`。
    ftype: &'static str,
    /// 方向：`Rx` / `Tx` / 空。
    dir: &'static str,
    /// 数据长度。
    len: u8,
    /// 数据（大写十六进制，空格分隔）。
    data: String,
    /// 解析备注（PGN 名 / DM1 摘要 / ACK 结果 / 错误原因）。
    note: String,
}

impl Row {
    fn text(t: u64, kind: &'static str, note: String) -> Self {
        Self {
            t,
            kind,
            ch: "",
            id: String::new(),
            ftype: match kind {
                "err" => "ERR",
                "warn" => "WARN",
                _ => "INFO",
            },
            dir: "",
            len: 0,
            data: String::new(),
            note,
        }
    }
}

/// 故障码视图里的一条 DTC（由 `0x19 02` 响应解析而来）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DtcOut {
    /// 3 字节 DTC，显示成 `0x112233`。
    code: String,
    /// 原始数值。
    raw: u32,
    /// 状态字节。
    status: u8,
    /// 状态位的中文说明。
    status_text: String,
}

/// DTC 状态字节 → 人话（只列常见位，其余留十六进制）。
fn dtc_status_text(status: u8) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if status & uds::dtc_status::TEST_FAILED != 0 {
        parts.push("当前故障");
    }
    if status & uds::dtc_status::PENDING_DTC != 0 {
        parts.push("待定");
    }
    if status & uds::dtc_status::CONFIRMED_DTC != 0 {
        parts.push("已确认");
    }
    if status & uds::dtc_status::WARNING_INDICATOR_REQUESTED != 0 {
        parts.push("告警灯");
    }
    if parts.is_empty() {
        format!("0x{status:02X}")
    } else {
        parts.join(" · ")
    }
}

/// 仪表盘快照（J1939 数值 + DM1 灯 + DTC 计数）。
///
/// `None` 表示这一类报文还没收到过（前端显示 `—`）。
#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct DashOut {
    /// 发动机转速 r/min（EEC1 0xF004）。
    rpm: Option<f64>,
    /// 冷却液温度 °C（ET1 0xFEEE）。
    coolant: Option<f64>,
    /// 机油温度 °C（ET1 0xFEEE）。
    oil_temp: Option<f64>,
    /// 车速 km/h（CCVS1 0xFEF1）。
    speed: Option<f64>,
    /// 燃油消耗率 L/h（LFE1 0xFEF2）。
    fuel_rate: Option<f64>,
    /// 机油压力 kPa（EFL/P1 0xFEEF）。
    oil_press: Option<f64>,
    /// 发动机小时 h（EH 0xFEE5）。
    hours: Option<f64>,
    /// DM1 四个灯是否点亮：[MIL, 红, 黄, 保护]（`None` = 还没收到 DM1）。
    lamps: Option<[bool; 4]>,
    /// DM1 最近一帧里的故障码条数。
    faults: u16,
    /// 最近一次数值刷新时刻（ms，0 = 还没收到）。
    at: u64,
    /// 【K 线预留】最近一帧 K 线数据的十六进制（最多前 16 字节）。
    kline_last: Option<String>,
    /// 【K 线预留】累计收到的 K 线帧数。
    kline_count: u32,
    /// 【K 线预留】最近一帧 K 线时刻（ms，0 = 还没收到）。
    kline_at: u64,
}

/// 一键诊断的单个步骤。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct CheckStep {
    /// 步骤名（扩展会话 / 读故障码 / 读 VIN / 回默认会话）。
    name: &'static str,
    /// `wait`（未开始）/ `ok` / `fail`。
    status: &'static str,
    /// 结果说明（DTC 条数 / VIN / NRC / 超时原因）。
    detail: String,
}

/// 一键诊断（「基础诊断」）的状态快照。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct CheckOut {
    /// 是否还在执行。
    running: bool,
    /// 当前进行到第几步（0 起）。
    step: usize,
    /// 总步数。
    total: usize,
    /// 各步骤状态。
    steps: Vec<CheckStep>,
    /// 结论：`""` 未跑完 / `ok` 无故障码 / `warn` 有故障码 / `fail` 流程失败。
    verdict: &'static str,
    /// 读到的 VIN（没有则空串）。
    vin: String,
}

/// 一键诊断步骤（显示名, UDS 请求 kind）。
const CHECK_KINDS: [(&str, &str); 4] = [
    ("扩展会话", "session_extended"),
    ("读故障码", "read_dtc"),
    ("读 VIN", "read_vin"),
    ("回默认会话", "session_default"),
];

/// 周期发送条目的前端视图。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PeriodicOut {
    /// 序号（1 起）。
    id: u32,
    /// 0 = CAN1，1 = CAN2。
    bus: u8,
    /// 帧 ID（`0x…` 串）。
    can_id: String,
    /// 扩展帧？
    ext: bool,
    /// 数据（hex，空格分隔）。
    data: String,
    /// 周期（ms）。
    interval_ms: u32,
    /// 剩余次数；`None` = 一直发。
    remaining: Option<u32>,
    /// 已发次数。
    sent: u32,
    /// 是否启用。
    enabled: bool,
    /// 发送失败时是否继续重试（`false` = 失败即停用）。
    continue_on_fail: bool,
}

/// 周期发送的运行时条目。
struct PeriodicItem {
    id: u32,
    bus: u8,
    frame: CanFrame,
    interval_ms: u32,
    /// 下一次到期时刻（ms）。
    next_due_ms: u64,
    /// 剩余次数（`None` = 无限）。
    remaining: Option<u32>,
    sent: u32,
    enabled: bool,
    /// 发送失败时是否继续重试（`false` = 失败即停用）。
    continue_on_fail: bool,
}

/// DID 数据流监控条目的前端视图。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DidOut {
    /// 数据标识符（如 `0xF190`）。
    did: u16,
    /// 常见 DID 名称（未知为空串）。
    name: &'static str,
    /// 轮询周期（ms）。
    interval_ms: u32,
    /// 是否启用。
    enabled: bool,
    /// 最近一次读到的数据（hex，空格分隔，不含 DID 两字节）。
    value: Option<String>,
    /// 同上的可打印 ASCII 形式（不像文本时为空串）。
    ascii: String,
    /// 最近一次读到（或出错）的时刻（ms，0 = 还没读过）。
    at: u64,
    /// 最近一次错误（NRC / 超时）；正常为 `None`。
    error: Option<String>,
    /// 成功读取次数。
    count: u32,
    /// 值发生变化的次数。
    changes: u32,
    /// 最近一次值变化时刻（ms，0 = 没变过）。
    changed_at: u64,
}

/// DID 数据流监控的运行时条目。
struct DidItem {
    did: u16,
    interval_ms: u32,
    /// 下一次到期时刻（ms）。
    next_due_ms: u64,
    enabled: bool,
    value: Option<Vec<u8>>,
    at: u64,
    error: Option<String>,
    count: u32,
    changes: u32,
    changed_at: u64,
}

/// 读版本信息要扫的标准 DID 列表（顺序即读取顺序，全部是 ISO 14229 附录 C 通用项）。
const VERSION_DIDS: [u16; 9] = [
    0xF187, // 备件号
    0xF188, // ECU 软件号
    0xF189, // 软件版本
    0xF18A, // 系统供应商标识
    0xF18B, // 生产日期
    0xF190, // VIN
    0xF191, // 硬件版本
    0xF195, // 供应商软件版本
    0xF199, // 编程日期
];

/// 版本信息扫描的运行时条目。
struct VerItem {
    did: u16,
    value: Option<Vec<u8>>,
    error: Option<String>,
    at: u64,
}

/// 版本信息扫描条目的前端视图。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct VerOut {
    /// 数据标识符（如 `0xF190`）。
    did: u16,
    /// 常见 DID 名称（未知为空串）。
    name: &'static str,
    /// 读到的数据（hex，空格分隔，不含 DID 两字节）；没读到为 `None`。
    value: Option<String>,
    /// 可打印 ASCII 形式（不像文本时为空串）。
    ascii: String,
    /// 错误（NRC / 超时 / 未支持）；正常为 `None`。
    error: Option<String>,
    /// 最近一次读到（或失败）的时刻（ms，0 = 还没读过）。
    at: u64,
}

/// 等待 J1939 清码的 ACK（59392）。
struct DmClearWait {
    /// 目标 ECU 的 SA。
    sa: u8,
    /// 请求清码的 PGN：DM11（0xFED3，清当前）或 DM3（0xFECC，清历史）。
    pgn: u32,
    /// 请求发出时刻（ms）。
    at: u64,
}

/// J1939 请求 PGN 59904 的数据域：被请求的 PGN 小端 3 字节。
fn j1939_req_payload(pgn: u32) -> [u8; 3] {
    [
        (pgn & 0xFF) as u8,
        ((pgn >> 8) & 0xFF) as u8,
        ((pgn >> 16) & 0xFF) as u8,
    ]
}

/// 常见 DID 名称（ISO 14229 附录 C 的通用项；未知返回空串，不猜厂商私有）。
fn did_name(did: u16) -> &'static str {
    match did {
        0xF187 => "备件号",
        0xF188 => "ECU 软件号",
        0xF189 => "软件版本",
        0xF18A => "系统供应商标识",
        0xF18B => "生产日期",
        0xF190 => "VIN",
        0xF191 => "硬件版本",
        0xF195 => "供应商软件版本",
        0xF199 => "编程日期",
        _ => "",
    }
}

/// 数据里像文本的部分（可打印 ASCII，遇到 `0x00` / `0xFF` 截断；不足 2 字符返回空串）。
fn ascii_of(bytes: &[u8]) -> String {
    let text: String = bytes
        .iter()
        .take_while(|&&b| b != 0x00 && b != 0xFF)
        .filter(|&&b| (0x20..=0x7E).contains(&b))
        .map(|&b| b as char)
        .collect();
    if text.len() >= 2 {
        text
    } else {
        String::new()
    }
}

/// 实时保存的 CSV 表头（与 [`csv_row`] 的列一致）。
const CSV_HEADER: &str = "时间(s),类型,通道,帧ID,帧类型,方向,长度,数据,解析\r\n";

/// 实时保存（录制）状态：后台线程独立写盘（不阻塞 poll）。
///
/// `tx` 把行文本送给写盘线程；`lines` 是已成功交给线程的行数；
/// `handle.join()` 返回 `(实际写入行数, 出错信息)`。
struct Recorder {
    tx: std::sync::mpsc::Sender<String>,
    path: String,
    lines: u64,
    handle: Option<std::thread::JoinHandle<(u64, Option<String>)>>,
}

/// 原始 SLIP 字节流录制（给「文件回放」用；只录串口 / TCP 的读入字节）。
struct RawRecorder {
    w: std::io::BufWriter<std::fs::File>,
    path: String,
    bytes: u64,
}

/// 一条已连接的数据源。
///
/// 每个设备自带 `Session`（SLIP 解码状态机不能和其它字节流共用）和链路统计。
struct Device {
    id: u32,
    desc: String,
    transport: Transport,
    session: Session,
    link: LinkStats,
    replay: bool,
}

/// 前端设备列表项。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DevOut {
    id: u32,
    desc: String,
    active: bool,
    replay: bool,
    vci: bool,
}

/// J1939 DM1 / DM2 故障汇总项（也是前端「故障汇总」视图的行）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct FaultOut {
    /// 发送方源地址。
    sa: u8,
    /// `0xFECA`（DM1 当前故障）/ `0xFECB`（DM2 历史故障）。
    pgn: u32,
    spn: u32,
    name: &'static str,
    fmi: u8,
    fmi_text: &'static str,
    oc: u8,
    cm: bool,
    /// 出现次数。
    count: u32,
    /// 首次出现时刻（ms）。
    first_at: u64,
    /// 最近一次出现时刻（ms）。
    last_at: u64,
}

/// CSV 字段转义：含逗号 / 引号 / 换行时加双引号，内部引号加倍。
fn csv_esc(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// 一条行 → 一行 CSV（CRLF 结尾，与 [`CSV_HEADER`] 对应）。
fn csv_row(r: &Row) -> String {
    format!(
        "{:.3},{},{},{},{},{},{},{},{}\r\n",
        r.t as f64 / 1000.0,
        csv_esc(r.kind),
        csv_esc(r.ch),
        csv_esc(&r.id),
        csv_esc(r.ftype),
        csv_esc(r.dir),
        r.len,
        csv_esc(&r.data),
        csv_esc(&r.note)
    )
}

/// [`poll`] 的返回值。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PollOut {
    /// 本次新产生的行。
    rows: Vec<Row>,
    /// 收到的总线帧数（CAN / J1939 / ISO-TP / K 线）。
    rx: u64,
    /// 发出的命令数。
    tx: u64,
    /// 解码错误数。
    err: u64,
    /// 链路 CRC 错。
    crc_err: u64,
    /// 链路 SLIP 错。
    slip_err: u64,
    /// 是否已连接。
    connected: bool,
    /// 是否回放模式（不能发命令）。
    replay: bool,
    /// 连接描述（状态栏显示）。
    conn: String,
    /// 最近一次 ADC 快照（mV）。
    adc: Option<[u16; adc::CHANNEL_COUNT]>,
    /// 最近一次 UDS `0x19` 读到的故障码列表。
    dtc: Vec<DtcOut>,
    /// 读到该列表的时间（ms；0 = 还没读过）。
    dtc_at: u64,
    /// DTC 可用状态掩码（availability）。
    dtc_availability: u8,
    /// 仪表盘快照。
    dash: DashOut,
    /// UDS 是否有请求在等应答。
    uds_busy: bool,
    /// UDS 是否还在发多帧请求（首帧已出、续帧未发完）。
    uds_sending: bool,
    /// 已等待时长（ms）。
    uds_wait_ms: u64,
    /// 当前 UDS 等待超时（ms）。
    uds_timeout_ms: u64,
    /// 当前 `0x78` 延长等待（ms）。
    uds_pending_ms: u64,
    /// 一键诊断状态（`None` = 还没跑过）。
    check: Option<CheckOut>,
    /// 当前 K 线波特率（上位机设过的值，默认 9600）。
    kline_baud: u32,
    /// 周期发送列表。
    periodic: Vec<PeriodicOut>,
    /// DID 数据流监控列表。
    dids: Vec<DidOut>,
    /// 版本信息扫描结果（固定 9 项，按 [`VERSION_DIDS`] 顺序）。
    versions: Vec<VerOut>,
    /// 版本信息扫描进行到第几项（`None` = 没在扫）。
    ver_scan: Option<usize>,
    /// 最近一次 UDS 应答摘要（给「诊断功能」页显示结果）。
    uds_last: String,
    /// 本次 poll 的时刻（ms，与行时间、at/changedAt 同源）。
    now_ms: u64,
    /// 正在实时保存的 CSV 路径（空串 = 没在保存）。
    recording: String,
    /// 实时保存已写入的行数。
    rec_lines: u64,
    /// 所有已连接设备（多设备支持）。
    devs: Vec<DevOut>,
    /// 当前活动设备 id（0 = 无）。
    active_dev: u32,
    /// 原始 SLIP 字节流录制路径（空串 = 没在录）。
    raw_recording: String,
    /// 原始流已录字节数。
    raw_bytes: u64,
    /// UDS 保活周期（ms；0 = 关）。
    keepalive_ms: u32,
    /// J1939 DM1 / DM2 故障汇总。
    faults: Vec<FaultOut>,
    /// 已加载 DBC 的摘要（空串 = 没加载）。
    dbc_info: String,
    /// ISO-TP 发送侧选项：29 位寻址 / STmin 覆盖 / 填充字节。
    isotp_extended: bool,
    isotp_stmin: Option<u8>,
    isotp_fill: u8,
    /// P2 / P2* 时序阈值（ms）。
    uds_p2_ms: u64,
    uds_p2_star_ms: u64,
}

struct Inner {
    /// 所有已连接设备（多设备支持）。
    devs: Vec<Device>,
    /// 当前活动设备 id（0 = 无）。
    active_dev: u32,
    /// 下一个设备 id（自增）。
    next_dev_id: u32,
    t0: Instant,
    rx: u64,
    tx: u64,
    err: u64,
    adc: Option<[u16; adc::CHANNEL_COUNT]>,
    /// 最近一次 UDS `0x19` 读到的故障码。
    dtc: Vec<DtcOut>,
    /// 读到故障码的时间（ms）。
    dtc_at: u64,
    /// DTC 可用状态掩码。
    dtc_availability: u8,
    /// 仪表盘状态。
    dash: DashOut,
    /// UDS 事务器（超时 / 0x78 延长 / 时序告警 / 应答匹配）。
    tester: Tester,
    /// 正在等待的请求名（提示用）。
    pending_name: Option<&'static str>,
    /// 一键诊断状态。
    check: Option<CheckOut>,
    /// 读到的 VIN（`0x22 F190`）。
    vin: String,
    /// 在命令里产生的行，下次 [`poll`] 一并带给前端。
    buf_rows: Vec<Row>,
    /// 当前 K 线波特率（上位机设过的值，默认 9600，与固件 `board::KLINE_BAUD` 一致）。
    kline_baud: u32,
    /// 周期发送列表。
    periodic: Vec<PeriodicItem>,
    /// 下一条周期发送的序号。
    next_periodic_id: u32,
    /// DID 数据流监控列表。
    dids: Vec<DidItem>,
    /// 当前正在轮询的 DID（`None` = 没在轮询）。用于把超时 / 负响应记到对应条目上。
    did_poll: Option<u16>,
    /// 版本信息扫描：每项的值 / 错误（按 [`VERSION_DIDS`] 顺序）。
    versions: Vec<VerItem>,
    /// 版本信息扫描进行到第几项（`None` = 没在扫）。
    ver_scan: Option<usize>,
    /// 等待 J1939 清码的 ACK（59392）；`None` = 没在等。
    dm_clear: Option<DmClearWait>,
    /// 最近一次 UDS 应答摘要（给「诊断功能」页显示结果）。
    uds_last: String,
    /// 实时保存（CSV，后台线程写盘）。
    rec: Option<Recorder>,
    /// 原始 SLIP 字节流录制（给文件回放用）。
    raw_rec: Option<RawRecorder>,
    /// UDS 保活周期（ms；0 = 关）与下一次到期时刻。
    keepalive_ms: u32,
    keepalive_next_ms: u64,
    /// J1939 DM1 / DM2 故障汇总。
    faults: Vec<FaultOut>,
    /// 可选加载的 DBC 信号库。
    dbc: Option<dbc::Dbc>,
    /// DBC 摘要（文件名 + 信号数；空串 = 没加载）。
    dbc_info: String,
}

impl Inner {
    fn new() -> Self {
        Self {
            devs: Vec::new(),
            active_dev: 0,
            next_dev_id: 1,
            t0: Instant::now(),
            rx: 0,
            tx: 0,
            err: 0,
            adc: None,
            dtc: Vec::new(),
            dtc_at: 0,
            dtc_availability: 0,
            dash: DashOut::default(),
            tester: Tester::new(),
            pending_name: None,
            check: None,
            vin: String::new(),
            buf_rows: Vec::new(),
            kline_baud: 9_600,
            periodic: Vec::new(),
            next_periodic_id: 1,
            dids: Vec::new(),
            did_poll: None,
            versions: VERSION_DIDS
                .iter()
                .map(|&did| VerItem {
                    did,
                    value: None,
                    error: None,
                    at: 0,
                })
                .collect(),
            ver_scan: None,
            dm_clear: None,
            uds_last: String::new(),
            rec: None,
            raw_rec: None,
            keepalive_ms: 0,
            keepalive_next_ms: 0,
            faults: Vec::new(),
            dbc: None,
            dbc_info: String::new(),
        }
    }

    fn now_ms(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    /// 活动设备在 `devs` 里的下标。
    fn active_idx(&self) -> Option<usize> {
        self.devs.iter().position(|d| d.id == self.active_dev)
    }

    /// 活动设备是不是回放（或没有设备）。
    fn active_replay(&self) -> bool {
        self.active_idx()
            .map(|i| self.devs[i].replay)
            .unwrap_or(true)
    }

    /// 设备列表的前端视图。
    fn devs_out(&self) -> Vec<DevOut> {
        self.devs
            .iter()
            .map(|d| DevOut {
                id: d.id,
                desc: d.desc.clone(),
                active: d.id == self.active_dev,
                replay: d.replay,
                vci: d.transport.is_vci(),
            })
            .collect()
    }

    /// 找下一条到期的 DID 轮询条目。
    fn next_did_due(&self, t: u64) -> Option<u16> {
        self.dids
            .iter()
            .find(|d| d.enabled && d.next_due_ms <= t)
            .map(|d| d.did)
    }

    /// DID 数据流监控的前端视图。
    fn dids_out(&self) -> Vec<DidOut> {
        self.dids
            .iter()
            .map(|d| DidOut {
                did: d.did,
                name: did_name(d.did),
                interval_ms: d.interval_ms,
                enabled: d.enabled,
                value: d.value.as_ref().map(|v| hex(v)),
                ascii: d.value.as_ref().map(|v| ascii_of(v)).unwrap_or_default(),
                at: d.at,
                error: d.error.clone(),
                count: d.count,
                changes: d.changes,
                changed_at: d.changed_at,
            })
            .collect()
    }

    /// 版本信息扫描的前端视图。
    fn versions_out(&self) -> Vec<VerOut> {
        self.versions
            .iter()
            .map(|v| VerOut {
                did: v.did,
                name: did_name(v.did),
                value: v.value.as_ref().map(|b| hex(b)),
                ascii: v.value.as_ref().map(|b| ascii_of(b)).unwrap_or_default(),
                error: v.error.clone(),
                at: v.at,
            })
            .collect()
    }

    /// 周期发送列表的前端视图。
    fn periodic_out(&self) -> Vec<PeriodicOut> {
        self.periodic
            .iter()
            .map(|p| PeriodicOut {
                id: p.id,
                bus: p.bus,
                can_id: format!("0x{:X}", p.frame.id),
                ext: p.frame.extended,
                data: hex(&p.frame.data[..p.frame.dlc as usize]),
                interval_ms: p.interval_ms,
                remaining: p.remaining,
                sent: p.sent,
                enabled: p.enabled,
                continue_on_fail: p.continue_on_fail,
            })
            .collect()
    }

    /// 发一条 UDS 请求：登记等待 + 写一帧到总线。
    ///
    /// 任何一步失败都回滚 [`Tester`] 的等待状态（不留半截事务）。
    fn send_uds_request(
        &mut self,
        req: &uds::Request,
        name: &'static str,
        now: u64,
    ) -> Result<(), String> {
        if self.devs.is_empty() {
            return Err("未连接".to_string());
        }
        if self.active_replay() {
            return Err("回放模式不能发送命令".to_string());
        }
        let frame = self
            .tester
            .begin(req, now)
            .ok_or_else(|| "请求为空或超过 ISO-TP 4095 字节上限".to_string())?;
        let cmd = Command::SendCan {
            bus: Bus::Can1,
            frame,
        };
        if let Err(e) = self.send_command(&cmd) {
            self.tester.cancel();
            return Err(e);
        }
        self.pending_name = Some(name);
        Ok(())
    }

    /// 发一条命令（按活动设备的类型分流）。
    ///
    /// - 普通数据源（串口 / TCP）：编成 SLIP+link 帧写给固件；
    /// - VCI 兼容卡：没有 link 协议层，直接映射成驱动库调用；
    /// - 回放：一律拒绝。
    fn send_command(&mut self, cmd: &Command) -> Result<(), String> {
        let idx = self.active_idx().ok_or_else(|| "未连接".to_string())?;
        if self.devs[idx].replay {
            return Err("回放模式不能发送命令".to_string());
        }
        if self.devs[idx].transport.is_vci() {
            return self.send_vci_command(idx, cmd);
        }
        let dev = &mut self.devs[idx];
        let bytes = dev
            .session
            .build_command(cmd)
            .map_err(|e| format!("命令构造失败：{e:?}"))?;
        dev.transport
            .write(&bytes)
            .map_err(|e| format!("发送失败：{e}"))?;
        self.tx += 1;
        Ok(())
    }

    /// VCI 兼容卡下的命令映射（只支持 CAN 相关的；K 线 / 复位 明确拒绝）。
    fn send_vci_command(&mut self, idx: usize, cmd: &Command) -> Result<(), String> {
        match cmd {
            Command::SendCan { bus, frame } => {
                let b = bus.id();
                self.devs[idx]
                    .transport
                    .vci_send(b, frame)
                    .map_err(|e| format!("发送失败：{e}"))?;
                self.tx += 1;
                Ok(())
            }
            Command::SetCan1Bitrate(bps) => self.vci_set_bitrate(idx, 0, bps.to_bps()),
            Command::SetCan2Bitrate(bps) => self.vci_set_bitrate(idx, 1, bps.to_bps()),
            Command::ClaimAddress { sa, name } => {
                // 与固件 uplink.rs 的 J1939_CLAIM_ADDRESS 等价：
                // PGN 60928 是 PDU1（PS 固定 255），ID = 0x18EEFF00 | sa，
                // 数据 8 字节 NAME 小端；永远走 CAN1（J1939 口）。
                let frame = CanFrame {
                    id: j1939::build_ext_id(
                        j1939::ADDRESS_CLAIM_PRIORITY,
                        j1939::PGN_ADDRESS_CLAIMED,
                        sa.get(),
                        None,
                    ),
                    dlc: 8,
                    data: name.to_le_bytes(),
                    extended: true,
                    rtr: false,
                };
                self.devs[idx]
                    .transport
                    .vci_send(0, &frame)
                    .map_err(|e| format!("发送地址声明失败：{e}"))?;
                self.tx += 1;
                Ok(())
            }
            // VCI 兼容卡没有 STATS 心跳：PING 明确拒绝，避免"点了没反应"的误解
            Command::Ping => Err("VCI 兼容卡没有 PING 命令（直接看报文即可）".to_string()),
            Command::Reset => Err("VCI 兼容卡数据源不支持软件复位".to_string()),
            Command::SendKline { .. } | Command::SetKlineBaud(_) => {
                Err("VCI 兼容卡没有 K 线通道".to_string())
            }
        }
    }

    fn vci_set_bitrate(&mut self, idx: usize, bus: u8, bps: u32) -> Result<(), String> {
        self.devs[idx]
            .transport
            .vci_set_bitrate(bus, bps)
            .map_err(|e| format!("设置波特率失败：{e}"))
    }
}

struct AppState {
    inner: Mutex<Inner>,
}

// ---------------------------------------------------------------------------
// 命令（前端 invoke 这些）
// ---------------------------------------------------------------------------

/// 列出本机串口。
#[tauri::command]
fn list_ports() -> Vec<String> {
    transport::list_ports()
}

/// 建立连接。`kind` = `serial` / `tcp` / `file` / `vci`（VCI 兼容 CAN 卡）。
#[tauri::command]
fn connect(
    state: State<AppState>,
    kind: String,
    target: String,
    baud: u32,
) -> Result<String, String> {
    let mut inner = state.inner.lock().unwrap();
    let replay = kind == "file";
    let (t, desc) = match kind.as_str() {
        "file" => (
            Transport::file(&target).map_err(|e| format!("打开文件失败：{e}"))?,
            format!("回放 {}", target),
        ),
        "tcp" => (
            Transport::tcp(&target).map_err(|e| format!("连接 TCP 失败：{e}"))?,
            format!("TCP {}", target),
        ),
        "serial" => {
            let b = if baud == 0 { 921_600 } else { baud };
            (
                Transport::serial(&target, b).map_err(|e| format!("打开串口失败：{e}"))?,
                format!("串口 {} · {} bps", target, b),
            )
        }
        "vci" => {
            // VCI 兼容卡（双通道）：先按 J1939 默认 250k 起，
            // 之后 UI 里的「CAN 通道波特率」会走 vci_set_bitrate 重开生效。
            let t = Transport::vci([250_000, 250_000])
                .map_err(|e| format!("打开 VCI 兼容卡失败：{e}"))?;
            let desc = t.vci_info().unwrap_or("VCI 兼容卡").to_string();
            (t, desc)
        }
        _ => return Err(format!("未知数据源类型：{kind}")),
    };
    let id = inner.next_dev_id;
    inner.next_dev_id += 1;
    inner.devs.push(Device {
        id,
        desc: desc.clone(),
        transport: t,
        session: Session::new(),
        link: LinkStats::default(),
        replay,
    });
    inner.active_dev = id;
    // 换了活动设备：取消上一条未完成的 UDS 等待，避免应答错配
    inner.tester.cancel();
    inner.pending_name = None;
    inner.did_poll = None;
    inner.ver_scan = None;
    inner.dm_clear = None;
    Ok(desc)
}

/// 断开连接。
///
/// `dev_id` 缺省 = 断开当前活动设备；断开后活动设备落到剩下的最后一台。
#[tauri::command]
fn disconnect(state: State<AppState>, dev_id: Option<u32>) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let id = dev_id.unwrap_or(inner.active_dev);
    inner.devs.retain(|d| d.id != id);
    if inner.active_dev == id {
        inner.active_dev = inner.devs.last().map(|d| d.id).unwrap_or(0);
        inner.tester.cancel();
        inner.pending_name = None;
        inner.ver_scan = None;
        inner.dm_clear = None;
    }
    Ok(())
}

/// 轮询：逐台设备读一批字节 → 喂各自 Session → 压成表格行返回。
#[tauri::command]
fn poll(state: State<AppState>) -> PollOut {
    let mut inner = state.inner.lock().unwrap();
    let t = inner.now_ms();
    let mut rows: Vec<Row> = std::mem::take(&mut inner.buf_rows);

    // 设备表整体拿出来处理（推送事件时还要改 inner 的其它字段）
    let mut devs = std::mem::take(&mut inner.devs);
    let mut lost: Vec<u32> = Vec::new();
    for dev in devs.iter_mut() {
        let mut cur_lost = false;
        // VCI 兼容卡直接吐 CAN 帧（没有 SLIP/link 层），走 feed_can 分支
        if dev.transport.is_vci() {
            for (bus, frame) in dev.transport.vci_poll() {
                let evs = dev.session.feed_can(bus, frame);
                for ev in evs {
                    push_event(&mut inner, ev, t, &mut rows);
                }
            }
        } else {
            let mut buf = [0u8; 4096];
            loop {
                match dev.transport.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        // 原始字节流录制（只录实时源；回放本身不再录）
                        if !dev.replay {
                            let mut raw_err: Option<String> = None;
                            if let Some(raw) = inner.raw_rec.as_mut() {
                                match raw.w.write_all(&buf[..n]) {
                                    Ok(()) => raw.bytes += n as u64,
                                    Err(e) => raw_err = Some(e.to_string()),
                                }
                            }
                            if let Some(msg) = raw_err {
                                let path = inner
                                    .raw_rec
                                    .take()
                                    .map(|r| r.path)
                                    .unwrap_or_default();
                                rows.push(Row::text(
                                    t,
                                    "err",
                                    format!("原始流录制写入失败（已停止）：{path}：{msg}"),
                                ));
                            }
                        }
                        let evs = dev.session.feed(&buf[..n]);
                        for ev in evs {
                            // Link 统计属于各自设备，不统一记到一处
                            match ev {
                                Event::Link(s) => dev.link = s,
                                other => push_event(&mut inner, other, t, &mut rows),
                            }
                        }
                    }
                    Err(e) => {
                        rows.push(Row::text(t, "err", format!("读取失败：{e}")));
                        cur_lost = true;
                        break;
                    }
                }
            }
        }

        // 协议栈自动产生的帧（ISO-TP 流控）：实时连接才发出去。
        let auto = dev.session.take_auto_tx();
        if !auto.is_empty() && !dev.replay {
            for f in auto {
                if dev.transport.is_vci() {
                    match dev.transport.vci_send(0, &f) {
                        Ok(()) => inner.tx += 1,
                        Err(e) => rows.push(Row::text(t, "err", format!("发送流控帧失败：{e}"))),
                    }
                    continue;
                }
                let cmd = Command::SendCan {
                    bus: Bus::Can1,
                    frame: f,
                };
                if let Ok(bytes) = dev.session.build_command(&cmd) {
                    let _ = dev.transport.write(&bytes);
                    inner.tx += 1;
                }
            }
        }
        if cur_lost {
            lost.push(dev.id);
        }
    }
    // 掉线的设备移除；活动设备被移除时回落到剩下的最后一台
    if !lost.is_empty() {
        devs.retain(|d| !lost.contains(&d.id));
        if lost.contains(&inner.active_dev) {
            inner.active_dev = devs.last().map(|d| d.id).unwrap_or(0);
            inner.tester.cancel();
            inner.pending_name = None;
            inner.ver_scan = None;
            inner.dm_clear = None;
        }
    }
    inner.devs = devs;

    // 周期发送（发送视图的「定时发送」列表）：到期的帧在这里发。
    drive_periodic(&mut inner, t, &mut rows);

    // UDS 事务维护：超时判定 + 一键诊断的下一步（在 transport 放回之后）。
    drive_check(&mut inner, t, &mut rows);

    // 实时保存（CSV）：把本次产生的行交给写盘线程（不在这里阻塞写盘）。
    let mut rec_fail: Option<String> = None;
    if let Some(rec) = inner.rec.as_mut() {
        for row in &rows {
            if rec.tx.send(csv_row(row)).is_err() {
                rec_fail = Some("写盘线程已退出".to_string());
                break;
            }
            rec.lines += 1;
        }
    }
    if let Some(e0) = rec_fail {
        if let Some(rec) = inner.rec.take() {
            let (n, err) = rec
                .handle
                .map(|h| h.join().unwrap_or((0, Some("写盘线程崩溃".to_string()))))
                .unwrap_or((0, None));
            let why = err.unwrap_or(e0);
            rows.push(Row::text(
                t,
                "err",
                format!(
                    "实时保存写入失败（已停止）：{}：{why}（已写 {n} 行）",
                    rec.path
                ),
            ));
        }
    }

    let connected = inner.active_idx().is_some();
    let replay = inner
        .active_idx()
        .map(|i| inner.devs[i].replay)
        .unwrap_or(false);
    let conn = inner
        .active_idx()
        .map(|i| inner.devs[i].desc.clone())
        .unwrap_or_default();
    let crc_err = inner
        .active_idx()
        .map(|i| inner.devs[i].link.crc_errors)
        .unwrap_or(0);
    let slip_err = inner
        .active_idx()
        .map(|i| inner.devs[i].link.slip_errors)
        .unwrap_or(0);

    PollOut {
        rows,
        rx: inner.rx,
        tx: inner.tx,
        err: inner.err,
        crc_err,
        slip_err,
        connected,
        replay,
        conn,
        adc: inner.adc,
        dtc: inner.dtc.clone(),
        dtc_at: inner.dtc_at,
        dtc_availability: inner.dtc_availability,
        dash: inner.dash.clone(),
        uds_busy: inner.tester.is_busy(),
        uds_sending: inner.tester.is_sending(),
        uds_wait_ms: inner.tester.elapsed_ms(t),
        uds_timeout_ms: inner.tester.timeout_ms(),
        uds_pending_ms: inner.tester.pending_extend_ms(),
        check: inner.check.clone(),
        kline_baud: inner.kline_baud,
        periodic: inner.periodic_out(),
        dids: inner.dids_out(),
        versions: inner.versions_out(),
        ver_scan: inner.ver_scan,
        uds_last: inner.uds_last.clone(),
        now_ms: t,
        recording: inner
            .rec
            .as_ref()
            .map(|r| r.path.clone())
            .unwrap_or_default(),
        rec_lines: inner.rec.as_ref().map(|r| r.lines).unwrap_or(0),
        devs: inner.devs_out(),
        active_dev: inner.active_dev,
        raw_recording: inner
            .raw_rec
            .as_ref()
            .map(|r| r.path.clone())
            .unwrap_or_default(),
        raw_bytes: inner.raw_rec.as_ref().map(|r| r.bytes).unwrap_or(0),
        keepalive_ms: inner.keepalive_ms,
        faults: inner.faults.clone(),
        dbc_info: inner.dbc_info.clone(),
        isotp_extended: inner.tester.is_extended(),
        isotp_stmin: inner.tester.stmin_override(),
        isotp_fill: inner.tester.fill(),
        uds_p2_ms: inner.tester.p2().0,
        uds_p2_star_ms: inner.tester.p2().1,
    }
}

/// 心跳探测。
#[tauri::command]
fn ping(state: State<AppState>) -> Result<(), String> {
    send(&state, Command::Ping)
}

/// 设置 CAN 通道波特率。`bus` = 0（CAN1）/ 1（CAN2）。
#[tauri::command]
fn set_can_bitrate(state: State<AppState>, bus: u8, bps: u32) -> Result<(), String> {
    let b = Bps::from_bps(bps).ok_or_else(|| format!("不支持的波特率：{bps}"))?;
    let cmd = if bus == 0 {
        Command::SetCan1Bitrate(b)
    } else {
        Command::SetCan2Bitrate(b)
    };
    send(&state, cmd)
}

/// 设置 K 线波特率（白名单，与固件 `SET_KLINE_BAUD` 对应）。
///
/// 固件侧热切换；V1.4 上 U5（L9637D）是 DNP，焊上收发器后才有物理通路。
#[tauri::command]
fn set_kline_baud(state: State<AppState>, bps: u32) -> Result<(), String> {
    let kb = KlineBps::from_bps(bps).ok_or_else(|| format!("不支持的 K 线波特率：{bps}"))?;
    send(&state, Command::SetKlineBaud(kb))?;
    state.inner.lock().unwrap().kline_baud = bps;
    Ok(())
}

/// 发一帧 K 线 / KW1281。`data` 是十六进制串（可带空格）。
///
/// 同一时刻只能发一帧：固件的 `TX_KLINE` 走 64 字节缓冲，超长在前面拦下。
/// V1.4 上 U5 为 DNP，发送会进固件队列但物理上无波形。
#[tauri::command]
fn send_kline(state: State<AppState>, data: String) -> Result<(), String> {
    let bytes = parse_hex(&data)?;
    if bytes.is_empty() {
        return Err("K 线数据不能为空".to_string());
    }
    if bytes.len() > vci_bridge::command::KLINE_MAX {
        return Err(format!(
            "K 线单帧最多 {} 字节，当前 {} 字节",
            vci_bridge::command::KLINE_MAX,
            bytes.len()
        ));
    }
    send(&state, Command::SendKline { bytes })
}

/// 发一帧 CAN。`data` 是十六进制串（可带空格）。
#[tauri::command]
fn send_can(
    state: State<AppState>,
    bus: u8,
    id: u32,
    ext: bool,
    data: String,
) -> Result<(), String> {
    let bytes = parse_hex(&data)?;
    if bytes.len() > 8 {
        return Err("CAN 数据最多 8 字节".to_string());
    }
    // CanFrame::new 会把超范围 ID 静默掩码，先拦下来给用户明确提示。
    let max = if ext { 0x1FFF_FFFF } else { 0x07FF };
    if id > max {
        return Err(format!(
            "CAN ID 超出{}帧范围：最大 {max:#X}",
            if ext { "扩展" } else { "标准" }
        ));
    }
    let frame = CanFrame::new(id, &bytes, ext);
    let bus = if bus == 0 { Bus::Can1 } else { Bus::Can2 };
    send(&state, Command::SendCan { bus, frame })
}

/// 发 J1939 地址声明。
///
/// `name` 是 16 位十六进制字符串——u64 超过 JS 的安全整数（2^53），
/// 不能走 Number 传过来，必须在 Rust 侧解析。
#[tauri::command]
fn claim_address(state: State<AppState>, sa: u8, name: String) -> Result<(), String> {
    let sa = Sa::new(sa).ok_or_else(|| "SA 不能是 254（不声明）或 255（全局地址）".to_string())?;
    let t = name.trim().trim_start_matches("0x").trim_start_matches("0X");
    let name = u64::from_str_radix(t, 16)
        .map_err(|_| "NAME 必须是 16 位十六进制（如 0102030405060708）".to_string())?;
    send(&state, Command::ClaimAddress { sa, name })
}

/// 软件复位（链路会断几秒）。
#[tauri::command]
fn reset(state: State<AppState>) -> Result<(), String> {
    send(&state, Command::Reset)
}

/// 发一条 UDS 请求（11 位物理寻址 0x7E0，CAN1）。
///
/// `kind`：
/// - `session_default` / `session_extended` — 0x10 01 / 03
/// - `read_dtc` — 0x19 02 FF（读故障码）
/// - `clear_dtc` — 0x14 FF FF FF（清故障码）
/// - `read_did` — 0x22 <arg>（按 DID 读数据）
/// - `read_vin` — 0x22 F190
/// - `tester_present` — 0x3E 00
///
/// 请求发出后进入 [`Tester`] 的等待状态：1 s 内无应答由 [`drive_check`]
/// 判超时；中途收到 `7F xx 78` 自动延长等待；应答到达时与之匹配。
#[tauri::command]
fn uds_request(state: State<AppState>, kind: String, arg: u32) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.check.as_ref().is_some_and(|c| c.running) {
        return Err("一键诊断进行中，请等它跑完".to_string());
    }
    if inner.tester.is_busy() {
        let what = inner.pending_name.unwrap_or("上一条 UDS 请求");
        return Err(format!("「{what}」还在等待应答"));
    }
    let (req, name) = uds_request_from(&kind, arg)?;
    let now = inner.now_ms();
    inner.send_uds_request(&req, name, now)
}

/// 发一条任意 UDS 报文（十六进制，如 `22 F1 90` / `2E F1 90 01 02`）。
///
/// 走 CAN1 `0x7E0`，与 [`uds_request`] 共用等待 / 超时 / `0x78` 延长 / 应答匹配。
/// ≤ 7 字节走 ISO-TP 单帧；超过 7 字节自动按 ISO-TP 多帧发送
/// （首帧 FF → 等 ECU 流控 FC → 续帧 CF，最大 4095 字节）。
#[tauri::command]
fn uds_raw(state: State<AppState>, data: String) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.check.as_ref().is_some_and(|c| c.running) {
        return Err("一键诊断进行中，请等它跑完".to_string());
    }
    if inner.tester.is_busy() {
        let what = inner.pending_name.unwrap_or("上一条 UDS 请求");
        return Err(format!("「{what}」还在等待应答"));
    }
    let bytes = parse_hex(&data)?;
    if bytes.is_empty() {
        return Err("UDS 报文不能为空（例如 22 F1 90）".to_string());
    }
    let req = uds::Request::Raw { data: bytes };
    let now = inner.now_ms();
    inner.send_uds_request(&req, "原始请求", now)
}

/// 发一条指定的 UDS 请求（先查一键诊断 / 上一条事务是否占用，再登记等待）。
fn send_uds_named(
    state: &State<AppState>,
    req: &uds::Request,
    name: &'static str,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.check.as_ref().is_some_and(|c| c.running) {
        return Err("一键诊断进行中，请等它跑完".to_string());
    }
    if inner.tester.is_busy() {
        let what = inner.pending_name.unwrap_or("上一条 UDS 请求");
        return Err(format!("「{what}」还在等待应答"));
    }
    let now = inner.now_ms();
    inner.send_uds_request(req, name, now)
}

/// 读版本信息：按 [`VERSION_DIDS`] 依次发 `0x22` 读 DID，结果在 `poll` 的 `versions`。
///
/// 与 DID 轮询 / 一键诊断互斥（同一时刻只有一条 UDS 事务在等应答）；
/// 不支持的项（负响应 / 超时）记录后自动跳过，继续读下一项。
#[tauri::command]
fn read_versions(state: State<AppState>) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.check.as_ref().is_some_and(|c| c.running) {
        return Err("一键诊断进行中，请等它跑完".to_string());
    }
    if inner.tester.is_busy() {
        let what = inner.pending_name.unwrap_or("上一条 UDS 请求");
        return Err(format!("「{what}」还在等待应答"));
    }
    if inner.devs.is_empty() {
        return Err("未连接".to_string());
    }
    if inner.active_replay() {
        return Err("回放模式不能发送命令".to_string());
    }
    for v in inner.versions.iter_mut() {
        v.value = None;
        v.error = None;
        v.at = 0;
    }
    inner.ver_scan = Some(0);
    Ok(())
}

/// 动作测试：`0x2F` 按 DID 控制输入输出。
///
/// `option` 见 [`uds::io_control`]：`0` 交还 ECU / `1` 恢复默认 / `2` 冻结当前 /
/// `3` 短期调整（`data` 填目标值字节，必填）。`data` 为十六进制串（可带空格）。
#[tauri::command]
fn io_control(state: State<AppState>, did: u16, option: u8, data: String) -> Result<(), String> {
    if option > uds::io_control::SHORT_TERM_ADJUSTMENT {
        return Err(format!(
            "控制参数只能是 00~03（当前 {option:#04X}）：00 交还控制 / 01 恢复默认 / 02 冻结当前 / 03 短期调整"
        ));
    }
    let bytes = parse_hex(&data)?;
    if option == uds::io_control::SHORT_TERM_ADJUSTMENT && bytes.is_empty() {
        return Err("短期调整（03）必须在「控制状态」里填目标值字节".to_string());
    }
    if bytes.len() > 4_000 {
        return Err("控制状态过长（ISO-TP 单次最多 4095 字节）".to_string());
    }
    let req = uds::Request::IoControl {
        did,
        option,
        state: bytes,
    };
    send_uds_named(&state, &req, "动作测试")
}

/// 特殊功能：`0x31` 例程控制（启动 / 停止 / 查询结果）。
///
/// `sub` 见 [`uds::routine`]：`1` 启动 / `2` 停止 / `3` 查结果；
/// `rid` 是例程标识；`data` 为例程输入数据（十六进制，可空，内容由 ECU 规格定义）。
#[tauri::command]
fn routine_control(state: State<AppState>, sub: u8, rid: u16, data: String) -> Result<(), String> {
    if sub != uds::routine::START
        && sub != uds::routine::STOP
        && sub != uds::routine::REQUEST_RESULTS
    {
        return Err(format!(
            "例程子功能只能是 01 启动 / 02 停止 / 03 查结果（当前 {sub:#04X}）"
        ));
    }
    let bytes = parse_hex(&data)?;
    if bytes.len() > 4_000 {
        return Err("例程数据过长（ISO-TP 单次最多 4095 字节）".to_string());
    }
    let req = uds::Request::RoutineControl {
        kind: sub,
        rid,
        data: bytes,
    };
    send_uds_named(&state, &req, "特殊功能")
}

/// J1939 清故障码：发 PGN 59904（请求）让目标 ECU 执行 DM11（清当前）/ DM3（清历史）。
///
/// J1939 清码不是直接发 DM11 帧，而是发「请求」PGN 59904，数据域 3 字节小端
/// 填 65235（DM11）或 65228（DM3）；ECU 执行完回 PGN 59392 ACK / NACK。
/// `sa` 填具体 ECU 地址才会收到 ACK（失败时才有 NACK）；`sa = 255` 是全局请求。
/// `own_sa` 是本机源地址，缺省 249（0xF9，诊断工具常用地址）。
#[tauri::command]
fn j1939_clear(
    state: State<AppState>,
    sa: u8,
    historical: bool,
    own_sa: Option<u8>,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.devs.is_empty() {
        return Err("未连接".to_string());
    }
    if inner.active_replay() {
        return Err("回放模式不能发送命令".to_string());
    }
    if sa == 0 || sa == 254 {
        return Err("目标 SA 不能是 0（空地址）或 254（不声明地址）".to_string());
    }
    let me = own_sa.unwrap_or(0xF9);
    if me == 0 || me >= 254 {
        return Err("本机源地址 SA 需在 1~253 之间（默认 249 / 0xF9）".to_string());
    }
    if sa == me {
        return Err("目标 SA 与本机源地址相同，换个源地址".to_string());
    }
    let target_pgn: u32 = if historical { 0x00_FECC } else { 0x00_FED3 };
    let p = j1939_req_payload(target_pgn);
    let id = j1939::build_ext_id(6, j1939::PGN_REQUEST, me, Some(sa));
    let frame = CanFrame {
        id,
        dlc: 3,
        data: [p[0], p[1], p[2], 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
        extended: true,
        rtr: false,
    };
    let cmd = Command::SendCan {
        bus: Bus::Can1,
        frame,
    };
    inner.send_command(&cmd)?;
    let now = inner.now_ms();
    if sa == 255 {
        inner.dm_clear = None;
        inner.uds_last =
            format!("J1939 清码请求已广播（PGN {target_pgn:#08X}）—— 全局请求不保证 ACK");
    } else {
        inner.dm_clear = Some(DmClearWait {
            sa,
            pgn: target_pgn,
            at: now,
        });
    }
    Ok(())
}

/// 添加一条周期发送。`count < 0` 表示一直发；最小周期 20 ms（轮询粒度）。
///
/// `fail_continue`：发送失败时是否继续重试（缺省 `false` = 失败即停用该条）。
#[tauri::command]
fn periodic_add(
    state: State<AppState>,
    bus: u8,
    id: u32,
    ext: bool,
    data: String,
    interval_ms: u32,
    count: i64,
    fail_continue: Option<bool>,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if bus > 1 {
        return Err(format!("总线只能是 0（CAN1）或 1（CAN2）：{bus}"));
    }
    let max = if ext { 0x1FFF_FFFF } else { 0x07FF };
    if id > max {
        return Err(format!(
            "CAN ID 超出{}帧范围：最大 {max:#X}",
            if ext { "扩展" } else { "标准" }
        ));
    }
    let bytes = parse_hex(&data)?;
    if bytes.is_empty() {
        return Err("数据不能为空".to_string());
    }
    if bytes.len() > 8 {
        return Err("CAN 数据最多 8 字节".to_string());
    }
    if interval_ms < 20 {
        return Err("周期至少 20 ms（前端轮询粒度是 20 ms）".to_string());
    }
    if count == 0 || count < -1 {
        return Err("次数填 -1 表示一直发，或填正整数".to_string());
    }
    let frame = CanFrame::new(id, &bytes, ext);
    let pid = inner.next_periodic_id;
    inner.next_periodic_id += 1;
    let remaining = if count < 0 { None } else { Some(count as u32) };
    let now = inner.now_ms();
    inner.periodic.push(PeriodicItem {
        id: pid,
        bus,
        frame,
        interval_ms,
        next_due_ms: now, // 下一个 poll 立即发第一帧
        remaining,
        sent: 0,
        enabled: true,
        continue_on_fail: fail_continue.unwrap_or(false),
    });
    Ok(())
}

/// 启用 / 停用某条周期发送。
#[tauri::command]
fn periodic_toggle(state: State<AppState>, id: u32, enabled: bool) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let now = inner.now_ms();
    let Some(p) = inner.periodic.iter_mut().find(|p| p.id == id) else {
        return Err("没有这条定时发送".to_string());
    };
    p.enabled = enabled;
    if enabled {
        p.next_due_ms = now;
    }
    Ok(())
}

/// 删除一条周期发送。
#[tauri::command]
fn periodic_remove(state: State<AppState>, id: u32) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.periodic.retain(|p| p.id != id);
    Ok(())
}

/// 清空所有周期发送。
#[tauri::command]
fn periodic_clear(state: State<AppState>) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.periodic.clear();
    Ok(())
}

/// 添加 / 更新一条 DID 数据流轮询。
///
/// `did` 是 16 位 DID（如 `F190` = VIN）；`interval_ms` 最小 20 ms（轮询粒度）。
/// 已存在的 DID 只更新周期并重新启用，不重复添加。
#[tauri::command]
fn did_add(state: State<AppState>, did: u16, interval_ms: u32) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if interval_ms < 20 {
        return Err("轮询周期至少 20 ms（前端轮询粒度是 20 ms）".to_string());
    }
    let now = inner.now_ms();
    if let Some(item) = inner.dids.iter_mut().find(|d| d.did == did) {
        item.interval_ms = interval_ms;
        item.enabled = true;
        item.next_due_ms = now;
        return Ok(());
    }
    inner.dids.push(DidItem {
        did,
        interval_ms,
        next_due_ms: now,
        enabled: true,
        value: None,
        at: 0,
        error: None,
        count: 0,
        changes: 0,
        changed_at: 0,
    });
    Ok(())
}

/// 启用 / 停用某条 DID 轮询。
#[tauri::command]
fn did_toggle(state: State<AppState>, did: u16, enabled: bool) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let now = inner.now_ms();
    let Some(item) = inner.dids.iter_mut().find(|d| d.did == did) else {
        return Err(format!("没有 {did:#06X} 这条 DID 监控"));
    };
    item.enabled = enabled;
    if enabled {
        item.next_due_ms = now;
    }
    Ok(())
}

/// 删除一条 DID 轮询。
#[tauri::command]
fn did_remove(state: State<AppState>, did: u16) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.dids.retain(|d| d.did != did);
    Ok(())
}

/// 清空所有 DID 轮询。
#[tauri::command]
fn did_clear(state: State<AppState>) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.dids.clear();
    Ok(())
}

/// 设置 UDS 事务超时：`timeout_ms`（默认 1000）与 `pending_ms`（收到 `0x78` 后的延长，默认 5000）。
#[tauri::command]
fn set_uds_timeout(state: State<AppState>, timeout_ms: u64, pending_ms: u64) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.tester.set_timeout_ms(timeout_ms);
    inner.tester.set_pending_extend_ms(pending_ms);
    Ok(())
}

/// 开始实时保存：之后 [`poll`] 产生的每一行追加写入 `path`（CSV，UTF-8 BOM，CRLF）。
///
/// 写在后台线程里（不阻塞 poll）。同名文件会被覆盖；路径为空或无法创建返回错误。
#[tauri::command]
fn record_start(state: State<AppState>, path: String) -> Result<String, String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.rec.is_some() {
        return Err("已经在实时保存中".to_string());
    }
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("请填写保存路径（如 capture.csv）".to_string());
    }
    let mut f = std::fs::File::create(&path).map_err(|e| format!("创建文件失败：{path}：{e}"))?;
    // BOM：Excel 打开中文不乱码
    f.write_all(b"\xEF\xBB\xBF")
        .and_then(|_| f.write_all(CSV_HEADER.as_bytes()))
        .map_err(|e| format!("写文件失败：{e}"))?;

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let handle = std::thread::spawn(move || {
        let mut w = std::io::BufWriter::new(f);
        let mut n: u64 = 0;
        let mut err: Option<String> = None;
        for line in rx {
            if let Err(e) = w.write_all(line.as_bytes()) {
                err = Some(e.to_string());
                break;
            }
            n += 1;
        }
        if err.is_none() {
            if let Err(e) = w.flush() {
                err = Some(e.to_string());
            }
        }
        (n, err)
    });
    inner.rec = Some(Recorder {
        tx,
        path: path.clone(),
        lines: 0,
        handle: Some(handle),
    });
    Ok(path)
}

/// 停止实时保存，返回已写入的行数。
#[tauri::command]
fn record_stop(state: State<AppState>) -> Result<u64, String> {
    let mut inner = state.inner.lock().unwrap();
    let Some(rec) = inner.rec.take() else {
        return Err("当前没有在实时保存".to_string());
    };
    let Recorder {
        tx,
        path,
        lines,
        handle,
    } = rec;
    // 关掉通道 → 写盘线程把剩余行写完并退出
    drop(tx);
    let (n, err) = handle
        .map(|h| h.join().unwrap_or((0, Some("写盘线程崩溃".to_string()))))
        .unwrap_or((0, None));
    if let Some(e) = err {
        return Err(format!("写盘出错：{path}：{e}（已写 {n} 行）"));
    }
    Ok(n.max(lines))
}

/// 开始录制原始 SLIP 字节流（给「文件回放」闭环用）。
///
/// 只记录串口 / TCP 这类实时字节流的**原始读入字节**（回放文件本身不再录）；
/// VCI 兼容卡没有 SLIP 流，不录。同名文件会被覆盖。
#[tauri::command]
fn raw_start(state: State<AppState>, path: String) -> Result<String, String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.raw_rec.is_some() {
        return Err("已经在录制原始流中".to_string());
    }
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("请填写保存路径（如 raw.bin）".to_string());
    }
    let f = std::fs::File::create(&path).map_err(|e| format!("创建文件失败：{path}：{e}"))?;
    inner.raw_rec = Some(RawRecorder {
        w: std::io::BufWriter::new(f),
        path: path.clone(),
        bytes: 0,
    });
    Ok(path)
}

/// 停止原始流录制，返回已写入字节数。
#[tauri::command]
fn raw_stop(state: State<AppState>) -> Result<u64, String> {
    let mut inner = state.inner.lock().unwrap();
    let Some(mut r) = inner.raw_rec.take() else {
        return Err("当前没有在录制原始流".to_string());
    };
    let _ = r.w.flush();
    Ok(r.bytes)
}

/// 切换活动设备（多设备时选择之后命令发给谁）。
#[tauri::command]
fn select_device(state: State<AppState>, dev_id: u32) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if !inner.devs.iter().any(|d| d.id == dev_id) {
        return Err(format!("没有 id={dev_id} 的设备"));
    }
    inner.active_dev = dev_id;
    inner.tester.cancel();
    inner.pending_name = None;
    inner.did_poll = None;
    inner.ver_scan = None;
    inner.dm_clear = None;
    Ok(())
}

/// 设置 ISO-TP 发送侧选项：29 位寻址、STmin 覆盖（`None` = 跟随 ECU）、帧尾填充字节。
#[tauri::command]
fn set_isotp_opts(
    state: State<AppState>,
    extended: bool,
    stmin: Option<u8>,
    fill: u8,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.tester.set_extended(extended);
    inner.tester.set_stmin_override(stmin);
    inner.tester.set_fill(fill);
    Ok(())
}

/// 设置 ISO 14229 时序阈值：P2（默认 50 ms）与 P2*（默认 5000 ms）。
#[tauri::command]
fn set_uds_p2(state: State<AppState>, p2_ms: u64, p2_star_ms: u64) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.tester.set_p2(p2_ms, p2_star_ms);
    Ok(())
}

/// 设置 UDS 保活周期（ms；0 = 关）：空闲时按周期自动发 `3E 00`。
#[tauri::command]
fn set_keepalive(state: State<AppState>, interval_ms: u32) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.keepalive_ms = interval_ms;
    let now = inner.now_ms();
    inner.keepalive_next_ms = now + interval_ms as u64;
    Ok(())
}

/// 清空 J1939 DM1 / DM2 故障汇总。
#[tauri::command]
fn faults_clear(state: State<AppState>) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.faults.clear();
    Ok(())
}

/// 加载 DBC 文件（用户自选；给 J1939 视图「解析」列追加信号解码）。返回摘要文本。
#[tauri::command]
fn load_dbc(state: State<AppState>, path: String) -> Result<String, String> {
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("请填写 DBC 文件路径".to_string());
    }
    let text =
        std::fs::read_to_string(&path).map_err(|e| format!("读取 DBC 失败：{path}：{e}"))?;
    let d = dbc::Dbc::parse(&text)?;
    let name = std::path::Path::new(&path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.clone());
    let info = format!(
        "{name}（{} 报文 / {} 信号）",
        d.message_count(),
        d.signal_count()
    );
    let mut inner = state.inner.lock().unwrap();
    inner.dbc = Some(d);
    inner.dbc_info = info.clone();
    Ok(info)
}

/// 卸载 DBC。
#[tauri::command]
fn unload_dbc(state: State<AppState>) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.dbc = None;
    inner.dbc_info.clear();
    Ok(())
}

/// 推进周期发送：把到期的条目发出去。
///
/// 每个条目一次 poll 最多发一帧（掉拍时直接对齐到下一个周期，不补发风暴）。
/// 发送成功后往报文表推一条 `Tx` 行；失败时按条目的失败策略处理
/// （`continue_on_fail = false` 停用该条，`true` 保留并在下个周期重试）。
fn drive_periodic(inner: &mut Inner, t: u64, rows: &mut Vec<Row>) {
    if inner.devs.is_empty() {
        return;
    }
    // 1) 挑出本拍到期的（先只改自己的计数 / 时刻，不动 inner 其它字段）
    let mut due: Vec<(u32, u8, CanFrame)> = Vec::new();
    for p in inner.periodic.iter_mut() {
        if !p.enabled || t < p.next_due_ms {
            continue;
        }
        if p.remaining == Some(0) {
            p.enabled = false;
            continue;
        }
        p.sent = p.sent.saturating_add(1);
        p.next_due_ms = t + p.interval_ms as u64;
        if let Some(r) = p.remaining.as_mut() {
            *r -= 1;
            if *r == 0 {
                p.enabled = false; // 最后一帧发完就停
            }
        }
        due.push((p.id, p.bus, p.frame));
    }
    // 2) 逐帧发
    for (pid, bus, frame) in due {
        let b = if bus == 0 { Bus::Can1 } else { Bus::Can2 };
        let cmd = Command::SendCan { bus: b, frame };
        match inner.send_command(&cmd) {
            Ok(()) => {
                let d = &frame.data[..frame.dlc as usize];
                rows.push(Row {
                    t,
                    kind: "can",
                    ch: if bus == 0 { "CAN1" } else { "CAN2" },
                    id: format!("0x{:X}", frame.id),
                    ftype: if frame.extended { "EXT" } else { "STD" },
                    dir: "Tx",
                    len: frame.dlc,
                    data: hex(d),
                    note: "定时".to_string(),
                });
            }
            Err(e) => {
                let keep = inner
                    .periodic
                    .iter()
                    .find(|p| p.id == pid)
                    .map(|p| p.continue_on_fail)
                    .unwrap_or(false);
                rows.push(Row::text(
                    t,
                    "err",
                    format!(
                        "定时发送失败：{e}{}",
                        if keep { "（继续重试）" } else { "（已停用）" }
                    ),
                ));
                if !keep {
                    if let Some(p) = inner.periodic.iter_mut().find(|p| p.id == pid) {
                        p.enabled = false;
                    }
                }
            }
        }
    }
}

/// 一键诊断：扩展会话 → 读故障码 → 读 VIN → 回默认会话。
///
/// 结果通过 [`poll`] 的 `check` 字段给前端；过程中产生的错误行进 `buf_rows`。
#[tauri::command]
fn checkup_start(state: State<AppState>) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    if inner.devs.is_empty() {
        return Err("未连接".to_string());
    }
    if inner.active_replay() {
        return Err("回放模式不能发送命令".to_string());
    }
    if inner.tester.is_busy() {
        return Err("上一条 UDS 请求还在等待应答".to_string());
    }
    let steps = CHECK_KINDS
        .iter()
        .map(|&(name, _)| CheckStep {
            name,
            status: "wait",
            detail: String::new(),
        })
        .collect();
    // 一键诊断独占 UDS 事务：中止未扫完的版本信息扫描（已读到的项保留）
    inner.ver_scan = None;
    inner.check = Some(CheckOut {
        running: true,
        step: 0,
        total: CHECK_KINDS.len(),
        steps,
        verdict: "",
        vin: String::new(),
    });
    let now = inner.now_ms();
    let mut rows = Vec::new();
    drive_check(&mut inner, now, &mut rows);
    inner.buf_rows.extend(rows);
    Ok(())
}

/// `kind` + `arg` → UDS 请求与显示名。
fn uds_request_from(kind: &str, arg: u32) -> Result<(uds::Request, &'static str), String> {
    Ok(match kind {
        "session_default" => (
            uds::Request::DiagnosticSession {
                session: uds::session::DEFAULT,
            },
            "默认会话",
        ),
        "session_extended" => (
            uds::Request::DiagnosticSession {
                session: uds::session::EXTENDED,
            },
            "扩展会话",
        ),
        "read_dtc" => (
            uds::Request::ReadDtcByStatusMask { mask: 0xFF },
            "读故障码",
        ),
        "clear_dtc" => (
            uds::Request::ClearDtc { group: 0xFF_FFFF },
            "清故障码",
        ),
        "read_did" => {
            if arg > 0xFFFF {
                return Err(format!("DID 必须是 16 位：{arg:#X}"));
            }
            (
                uds::Request::ReadDataById { did: arg as u16 },
                "读 DID",
            )
        }
        "read_vin" => (
            uds::Request::ReadDataById { did: 0xF190 },
            "读 VIN",
        ),
        "tester_present" => (uds::Request::TesterPresent, "在线保持"),
        "session_programming" => (
            uds::Request::DiagnosticSession {
                session: uds::session::PROGRAMMING,
            },
            "编程会话",
        ),
        "reset_hard" => (
            uds::Request::EcuReset {
                kind: uds::reset::HARD,
            },
            "ECU 硬复位",
        ),
        "reset_keyoff" => (
            uds::Request::EcuReset {
                kind: uds::reset::KEY_OFF_ON,
            },
            "ECU 点火复位",
        ),
        "reset_soft" => (
            uds::Request::EcuReset {
                kind: uds::reset::SOFT,
            },
            "ECU 软复位",
        ),
        "security_seed" => (
            uds::Request::SecuritySeed { level: 0x01 },
            "安全访问-请求种子",
        ),
        _ => return Err(format!("未知 UDS 请求：{kind}")),
    })
}

/// 推进 UDS 事务：超时判定、发送侧多帧续帧、DID 轮询、一键诊断下一步。
fn drive_check(inner: &mut Inner, t: u64, rows: &mut Vec<Row>) {
    // 1) 等待超时（等流控 / 等应答同一套超时；提示区分开）
    let was_sending = inner.tester.is_sending();
    let timeout_ms = inner.tester.timeout_ms();
    if inner.tester.poll_timeout(t) {
        let what = inner.pending_name.take().unwrap_or("UDS 请求");
        let why = if was_sending {
            "等 ECU 流控超时".to_string()
        } else {
            format!("{timeout_ms} ms 内无应答")
        };
        rows.push(Row::text(
            t,
            "err",
            format!("UDS 请求超时：{what}（{why}）"),
        ));
        if let Some(c) = inner.check.as_mut() {
            if c.running {
                mark_step(
                    c,
                    "fail",
                    if was_sending {
                        "ECU 未回流量控制（超时）"
                    } else {
                        "ECU 无响应（超时）"
                    },
                );
                c.running = false;
                c.verdict = "fail";
            }
        }
        // 正被轮询的 DID 记为超时（否则它的 next_due 不会推进，会反复重发）
        if let Some(did) = inner.did_poll.take() {
            if let Some(item) = inner.dids.iter_mut().find(|d| d.did == did) {
                item.error = Some("超时".to_string());
                item.at = t;
                item.next_due_ms = t + item.interval_ms as u64;
            }
        }
        // 版本信息扫描：当前项记超时，推进到下一项
        if what == "读版本信息" {
            if let Some(idx) = inner.ver_scan {
                if let Some(item) = inner.versions.get_mut(idx) {
                    item.error = Some(why.clone());
                    item.at = t;
                }
                inner.ver_scan = if idx + 1 < VERSION_DIDS.len() {
                    Some(idx + 1)
                } else {
                    None
                };
            }
        }
        inner.uds_last = format!("{what}：超时（{why}）");
    }

    // 1.05) J1939 清码 ACK 等待超时：1.5 s 内没收到 59392 就提示
    if let Some((sa, at)) = inner.dm_clear.as_ref().map(|w| (w.sa, w.at)) {
        if t.saturating_sub(at) > 1_500 {
            inner.dm_clear = None;
            rows.push(Row::text(
                t,
                "warn",
                format!("J1939 清码未收到 ACK（SA 0x{sa:02X}）—— 目标地址不对或该 ECU 不支持清码"),
            ));
        }
    }

    // 1.1) 时序告警（P2 / P2*）：只提示，不终止等待
    if let Some(w) = inner.tester.poll_timing(t) {
        let what = inner.pending_name.unwrap_or("UDS 请求");
        let msg = match w {
            uds::TimingWarn::P2 { waited_ms } => {
                format!("UDS 时序告警：{what} 已等 {waited_ms} ms 仍无响应（超过 P2）")
            }
            uds::TimingWarn::P2Star { waited_ms } => {
                format!("UDS 时序告警：{what} 收到 0x78 后已等 {waited_ms} ms 仍无最终响应（超过 P2*）")
            }
        };
        rows.push(Row::text(t, "warn", msg));
    }

    // 1.5) 发送侧多帧：ECU 的 FC 到了以后，按 BS / STmin 陆续把续帧发出去。
    //      单帧请求此循环立即退出（poll_tx 只看多帧发送状态）。
    while let Some(frame) = inner.tester.poll_tx(t) {
        let cmd = Command::SendCan {
            bus: Bus::Can1,
            frame,
        };
        match inner.send_command(&cmd) {
            Ok(()) => rows.push(Row {
                t,
                kind: "isotp",
                ch: "CAN1",
                id: format!("0x{:X}", frame.id),
                ftype: "ISO-TP",
                dir: "Tx",
                len: frame.dlc,
                data: hex(&frame.data[..frame.dlc as usize]),
                note: "ISO-TP 续帧".to_string(),
            }),
            Err(e) => {
                inner.tester.cancel();
                rows.push(Row::text(t, "err", format!("发送 ISO-TP 续帧失败：{e}")));
                break;
            }
        }
    }

    // 1.7) UDS 保活：到点且空闲就发 3E 00（扩展会话保活用）
    let check_running = inner.check.as_ref().is_some_and(|c| c.running);
    if inner.keepalive_ms > 0
        && t >= inner.keepalive_next_ms
        && !check_running
        && !inner.tester.is_busy()
        && inner.did_poll.is_none()
        && inner.ver_scan.is_none()
        && !inner.devs.is_empty()
        && !inner.active_replay()
    {
        let req = uds::Request::TesterPresent;
        // 无论成败都推到下一个周期（失败不刷屏）
        inner.keepalive_next_ms = t + inner.keepalive_ms as u64;
        if let Err(e) = inner.send_uds_request(&req, "在线保持", t) {
            rows.push(Row::text(t, "err", format!("UDS 保活发送失败：{e}")));
        }
    }

    // 1.8) DID 数据流轮询：空闲、连着线、没在跑一键诊断 / 版本扫描时，到期就读一条。
    if !check_running
        && !inner.tester.is_busy()
        && inner.did_poll.is_none()
        && inner.ver_scan.is_none()
        && !inner.devs.is_empty()
        && !inner.active_replay()
    {
        if let Some(did) = inner.next_did_due(t) {
            let req = uds::Request::ReadDataById { did };
            match inner.send_uds_request(&req, "DID 轮询", t) {
                Ok(()) => inner.did_poll = Some(did),
                Err(e) => {
                    if let Some(item) = inner.dids.iter_mut().find(|d| d.did == did) {
                        item.error = Some(e.clone());
                        item.next_due_ms = t + item.interval_ms as u64;
                    }
                    rows.push(Row::text(t, "err", format!("DID 轮询发送失败：{e}")));
                }
            }
        }
    }

    // 1.9) 版本信息扫描：按 VERSION_DIDS 依次读，空闲时发下一项（与 DID 轮询互斥）。
    if !check_running
        && !inner.tester.is_busy()
        && inner.did_poll.is_none()
        && inner.ver_scan.is_some()
        && !inner.devs.is_empty()
        && !inner.active_replay()
    {
        if let Some(idx) = inner.ver_scan {
            match VERSION_DIDS.get(idx).copied() {
                Some(did) => {
                    let req = uds::Request::ReadDataById { did };
                    if let Err(e) = inner.send_uds_request(&req, "读版本信息", t) {
                        if let Some(item) = inner.versions.get_mut(idx) {
                            item.error = Some(e.clone());
                            item.at = t;
                        }
                        rows.push(Row::text(t, "err", format!("读版本信息发送失败：{e}")));
                        inner.ver_scan = if idx + 1 < VERSION_DIDS.len() {
                            Some(idx + 1)
                        } else {
                            None
                        };
                    }
                }
                None => inner.ver_scan = None,
            }
        }
    }

    // 2) 一键诊断：没有等待中的请求就发下一步
    let next = match inner.check.as_ref() {
        Some(c) if c.running && !inner.tester.is_busy() => Some(c.step),
        _ => None,
    };
    let Some(step) = next else { return };
    let Some(&(_, kind)) = CHECK_KINDS.get(step) else {
        return;
    };
    let Ok((req, name)) = uds_request_from(kind, 0) else {
        return;
    };
    if let Err(e) = inner.send_uds_request(&req, name, t) {
        rows.push(Row::text(t, "err", format!("一键诊断中止：{e}")));
        if let Some(c) = inner.check.as_mut() {
            mark_step(c, "fail", &e);
            c.running = false;
            c.verdict = "fail";
        }
    }
}

/// 把一键诊断的当前步骤标成给定状态。
fn mark_step(c: &mut CheckOut, status: &'static str, detail: &str) {
    let idx = c.step.min(c.steps.len().saturating_sub(1));
    if let Some(s) = c.steps.get_mut(idx) {
        s.status = status;
        s.detail = detail.to_string();
    }
}

/// 把一条 UDS 应答记到 DID 数据流监控表上。
///
/// - 正响应 `0x62`：按应答里的 DID 找条目更新值（值变了 `changes += 1`、
///   `changed_at = t`），并推进该条目的 `next_due_ms`；
/// - 其余（负响应 / 怪应答）：若本次应答对应正在轮询的 `polled` 条目，
///   记下错误并推进 `next_due_ms`（避免同一条目反复重发）。
fn note_did_answer(inner: &mut Inner, ans: &Answer, polled: Option<u16>, t: u64) {
    let mut updated: Option<u16> = None;
    if let Answer::Positive { sid, data: body } = ans {
        if *sid == 0x62 && body.len() >= 2 {
            let did = u16::from_be_bytes([body[0], body[1]]);
            let val = &body[2..];
            if let Some(item) = inner.dids.iter_mut().find(|d| d.did == did) {
                if item.value.as_deref() != Some(val) {
                    item.changes = item.changes.saturating_add(1);
                    item.changed_at = t;
                }
                item.value = Some(val.to_vec());
                item.at = t;
                item.error = None;
                item.count = item.count.saturating_add(1);
                item.next_due_ms = t + item.interval_ms as u64;
                updated = Some(did);
            }
        }
    }
    if let Some(pdid) = polled {
        if updated != Some(pdid) {
            if let Some(item) = inner.dids.iter_mut().find(|d| d.did == pdid) {
                item.at = t;
                item.next_due_ms = t + item.interval_ms as u64;
                item.error = Some(match ans {
                    Answer::Negative { nrc, .. } => {
                        format!("NRC {nrc:#04X} {}", uds::nrc_text(*nrc))
                    }
                    _ => "应答 DID 不匹配".to_string(),
                });
            }
        }
    }
}

/// 把一帧 DM1 / DM2 里的 DTC 记进故障汇总。
///
/// 去重键：SA + PGN + SPN + FMI + OC + CM；重复出现只累加次数与最近出现时间。
fn note_dm_faults(inner: &mut Inner, pgn: u32, sa: u8, data: &[u8], t: u64) {
    let Some(d) = dm::Dm::parse(data) else {
        return;
    };
    let codes: Vec<dm::Dtc> = d.dtcs().collect();
    for dtc in codes {
        let hit = inner.faults.iter().position(|f| {
            f.sa == sa
                && f.pgn == pgn
                && f.spn == dtc.spn
                && f.fmi == dtc.fmi
                && f.oc == dtc.oc
                && f.cm == dtc.cm
        });
        match hit {
            Some(idx) => {
                let f = &mut inner.faults[idx];
                f.count = f.count.saturating_add(1);
                f.last_at = t;
            }
            None => inner.faults.push(FaultOut {
                sa,
                pgn,
                spn: dtc.spn,
                name: dm::spn_name(dtc.spn).unwrap_or("未知参数"),
                fmi: dtc.fmi,
                fmi_text: dm::fmi_text(dtc.fmi),
                oc: dtc.oc,
                cm: dtc.cm,
                count: 1,
                first_at: t,
                last_at: t,
            }),
        }
    }
}

/// 从 `0x22 F190` 的数据里提取 VIN（可打印 ASCII，去掉补位）。
fn decode_vin(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes.iter().take(20) {
        if b == 0x00 || b == 0xFF {
            continue;
        }
        if (0x20..=0x7E).contains(&b) {
            s.push(b as char);
        } else {
            break;
        }
    }
    s.trim().to_string()
}

/// 发一条命令：按数据源分流组帧并写出（见 [`Inner::send_command`]）。
fn send(state: &State<AppState>, cmd: Command) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    inner.send_command(&cmd)
}

// ---------------------------------------------------------------------------
// Event → Row
// ---------------------------------------------------------------------------

/// 把一条上行事件折算成表格行（或只更新统计）。
fn push_event(inner: &mut Inner, ev: Event, t: u64, rows: &mut Vec<Row>) {
    match ev {
        // 链路统计由 poll 写回各自 Device（不同设备不能共用一份统计）
        Event::Link(_) => {}
        Event::Status(_) => {}
        Event::Adc(a) => inner.adc = Some(a),
        Event::CanFrame { bus, frame } => {
            // CAN1 的扩展数据帧由随后的 J1939 事件代表，这里不重复出行。
            if bus == 0 && frame.extended && !frame.rtr {
                return;
            }
            inner.rx += 1;
            let d = &frame.data[..frame.dlc as usize];
            rows.push(Row {
                t,
                kind: "can",
                ch: if bus == 0 { "CAN1" } else { "CAN2" },
                id: format!("0x{:X}", frame.id),
                ftype: if frame.extended { "EXT" } else { "STD" },
                dir: "Rx",
                len: frame.dlc,
                data: hex(d),
                note: String::new(),
            });
        }
        Event::J1939 {
            id,
            pgn_name,
            data,
        } => {
            inner.rx += 1;
            let raw_id = j1939::build_ext_id(id.priority, id.pgn, id.sa, id.da);
            let mut note = pgn_name.unwrap_or("J1939").to_string();
            // J1939 清码应答：目标 ECU 回的 ACK（59392）。
            // 数据布局：字节1 控制字节（0=ACK / 1=NACK / 2=拒绝访问 / 3=无法响应），
            // 字节2..4 被应答的 PGN（小端 24 位），字节5 被应答的源地址。
            if id.pgn == 0x00_E800 && data.len() >= 4 {
                let acked_pgn =
                    (data[1] as u32) | ((data[2] as u32) << 8) | ((data[3] as u32) << 16);
                let waiting = inner
                    .dm_clear
                    .as_ref()
                    .map(|w| (w.sa, w.pgn))
                    .filter(|&(sa, pgn)| id.sa == sa && pgn == acked_pgn);
                if waiting.is_some() {
                    let ctrl = data[0];
                    let msg: (&'static str, String) = match ctrl {
                        0 => ("ok", format!("J1939 清码成功（SA 0x{:02X} ACK）", id.sa)),
                        1 => (
                            "err",
                            format!("J1939 清码被拒绝（SA 0x{:02X} NACK）", id.sa),
                        ),
                        2 => (
                            "err",
                            format!("J1939 清码被拒绝：ECU 拒绝访问（SA 0x{:02X}）", id.sa),
                        ),
                        _ => (
                            "warn",
                            format!(
                                "J1939 清码应答异常：控制字节 0x{ctrl:02X}（SA 0x{:02X}）",
                                id.sa
                            ),
                        ),
                    };
                    inner.dm_clear = None;
                    inner.uds_last = msg.1.clone();
                    rows.push(Row::text(t, msg.0, msg.1));
                }
            }
            if id.pgn == 0x00_FECA || id.pgn == 0x00_FECB {
                if let Some(sum) = dm_summary(&data) {
                    note = sum;
                }
                // 故障汇总（DM1 当前 / DM2 历史）
                note_dm_faults(inner, id.pgn, id.sa, &data, t);
                // DM1（0xFECA）同时更新仪表盘的灯与故障条数
                if id.pgn == 0x00_FECA {
                    if let Some(d) = dm::Dm::parse(&data) {
                        let on = |l: dm::Lamp| l == dm::Lamp::On;
                        inner.dash.lamps = Some([
                            on(d.lamps.mil),
                            on(d.lamps.red),
                            on(d.lamps.amber),
                            on(d.lamps.protect),
                        ]);
                        inner.dash.faults = d.count().min(u16::MAX as usize) as u16;
                    }
                }
            }
            // 数值类 PGN（转速 / 水温 / 车速 / 油耗 / 油压 / 小时计）
            for r in signals::decode(id.pgn, &data) {
                match r.key {
                    signals::Key::Rpm => inner.dash.rpm = Some(r.value),
                    signals::Key::Coolant => inner.dash.coolant = Some(r.value),
                    signals::Key::OilTemp => inner.dash.oil_temp = Some(r.value),
                    signals::Key::Speed => inner.dash.speed = Some(r.value),
                    signals::Key::FuelRate => inner.dash.fuel_rate = Some(r.value),
                    signals::Key::OilPressure => inner.dash.oil_press = Some(r.value),
                    signals::Key::EngineHours => inner.dash.hours = Some(r.value),
                }
                inner.dash.at = t;
            }
            // 可选加载的 DBC：把解码出的信号追加在解析列后面
            if let Some(dbc) = inner.dbc.as_ref() {
                let sig = dbc.decode(raw_id, &data);
                if !sig.is_empty() {
                    if !note.is_empty() {
                        note.push_str(" | ");
                    }
                    note.push_str(&sig);
                }
            }
            rows.push(Row {
                t,
                kind: "j1939",
                ch: "CAN1",
                id: format!("0x{raw_id:08X}"),
                ftype: "J1939",
                dir: "Rx",
                len: data.len() as u8,
                data: hex(&data),
                note,
            });
        }
        Event::J1939TpProgress {
            pgn,
            received,
            expected,
            ..
        } => {
            // 进度本身不刷表；只把「被中止」显示出来（expected == 0）。
            if expected == 0 {
                rows.push(Row {
                    t,
                    kind: "err",
                    ch: "CAN1",
                    id: format!("0x{pgn:X}"),
                    ftype: "TP",
                    dir: "",
                    len: received as u8,
                    data: String::new(),
                    note: format!("J1939 TP 中止 PGN={pgn:#X}"),
                });
            }
        }
        Event::IsoTp { id, data } => {
            inner.rx += 1;
            let mut note = format!("UDS 报文 {} 字节", data.len());
            if let Some(resp) = uds::parse(&data) {
                match resp {
                    uds::Response::Positive { sid, data: body } => {
                        if sid == 0x59 {
                            // 0x19 02 读到的故障码列表
                            if let Some(list) = uds::parse_dtcs(&data) {
                                inner.dtc = list
                                    .iter()
                                    .map(|d| DtcOut {
                                        code: format!("0x{:06X}", d.raw),
                                        raw: d.raw,
                                        status: d.status,
                                        status_text: dtc_status_text(d.status),
                                    })
                                    .collect();
                                inner.dtc_at = t;
                                inner.dtc_availability = list.availability;
                                note = format!("读故障码 {} 条", inner.dtc.len());
                            }
                        } else if sid == 0x62 && body.len() >= 2 {
                            let did = u16::from_be_bytes([body[0], body[1]]);
                            if did == 0xF190 {
                                // VIN：ASCII，去掉补位
                                inner.vin = decode_vin(&body[2..]);
                                note = format!("VIN: {}", inner.vin);
                            } else {
                                note = format!("DID {did:#06X}: {}", hex(&body[2..]));
                            }
                        } else if sid == 0x6F && body.len() >= 3 {
                            // 0x2F 动作测试正响应：DID(2) + 控制参数(1) + 状态（可选）
                            let did = u16::from_be_bytes([body[0], body[1]]);
                            let opt = body[2];
                            let rest = &body[3..];
                            note = if rest.is_empty() {
                                format!("动作测试正响应 DID {did:#06X} · 控制参数 {opt:#04X}")
                            } else {
                                format!(
                                    "动作测试正响应 DID {did:#06X} · 控制参数 {opt:#04X} · 状态 {}",
                                    hex(rest)
                                )
                            };
                        } else if sid == 0x71 && body.len() >= 3 {
                            // 0x31 例程控制正响应：子功能(1) + RID(2) + 例程状态/数据（可选）
                            let sub = body[0];
                            let rid = u16::from_be_bytes([body[1], body[2]]);
                            let rest = &body[3..];
                            note = if rest.is_empty() {
                                format!("例程正响应 RID {rid:#06X} · 子功能 {sub:#04X}")
                            } else {
                                format!(
                                    "例程正响应 RID {rid:#06X} · 子功能 {sub:#04X} · 数据 {}",
                                    hex(rest)
                                )
                            };
                        } else {
                            note = format!(
                                "UDS 正响应 {sid:#04X} {}（{} 字节）",
                                uds::sid_text(sid),
                                body.len()
                            );
                        }
                    }
                    uds::Response::Negative { sid, nrc } => {
                        note = format!(
                            "UDS 负响应 {sid:#04X} {} · NRC {nrc:#04X} {}",
                            uds::sid_text(sid),
                            uds::nrc_text(nrc)
                        );
                    }
                }
            }

            // UDS 事务匹配：应答到达则结束当前等待；`7F xx 78` 延长等待。
            match inner.tester.on_isotp(id, &data, t) {
                Some(Await::Pending) => {
                    note = format!("{note} · ECU 响应挂起 0x78，继续等待");
                }
                Some(Await::Answer(ans)) => {
                    let what = inner.pending_name.unwrap_or("UDS 请求");
                    let was_ver = what == "读版本信息";
                    inner.pending_name = None;
                    let detail = match &ans {
                        Answer::Positive { sid, data: body } => {
                            if *sid == 0x59 {
                                uds::parse_dtcs(body)
                                    .map(|l| format!("{} 条", l.count()))
                                    .unwrap_or_else(|| "已读".to_string())
                            } else if *sid == 0x62 && body.len() >= 2 {
                                let did = u16::from_be_bytes([body[0], body[1]]);
                                if did == 0xF190 {
                                    format!("VIN {}", inner.vin)
                                } else {
                                    format!("DID {did:#06X}")
                                }
                            } else if *sid == 0x6F && body.len() >= 3 {
                                format!(
                                    "动作测试 DID {:#06X} 已接受",
                                    u16::from_be_bytes([body[0], body[1]])
                                )
                            } else if *sid == 0x71 && body.len() >= 3 {
                                format!(
                                    "例程 {:#06X} 已响应",
                                    u16::from_be_bytes([body[1], body[2]])
                                )
                            } else {
                                format!("{} 正响应", uds::sid_text(*sid))
                            }
                        }
                        Answer::Negative { nrc, .. } => {
                            format!("NRC {nrc:#04X} {}", uds::nrc_text(*nrc))
                        }
                    };
                    let dtc_count = inner.dtc.len();
                    let vin = inner.vin.clone();
                    if let Some(c) = inner.check.as_mut() {
                        if c.running {
                            let st = if ans.is_positive() { "ok" } else { "fail" };
                            mark_step(c, st, &detail);
                            c.step += 1;
                            if c.step >= c.total {
                                c.running = false;
                                c.verdict = if c.steps.iter().any(|s| s.status == "fail") {
                                    "fail"
                                } else if dtc_count == 0 {
                                    "ok"
                                } else {
                                    "warn"
                                };
                                c.vin = vin;
                            }
                        }
                    }
                    inner.uds_last = format!("{what}：{detail}");
                    // 版本信息扫描记账：0x62 取值，负响应记 NRC，然后推进到下一项
                    if was_ver {
                        if let Some(idx) = inner.ver_scan {
                            if let Some(item) = inner.versions.get_mut(idx) {
                                match &ans {
                                    Answer::Positive { sid, data: body }
                                        if *sid == 0x62 && body.len() >= 2 =>
                                    {
                                        let did = u16::from_be_bytes([body[0], body[1]]);
                                        if did == item.did {
                                            item.value = Some(body[2..].to_vec());
                                            item.error = None;
                                        } else {
                                            item.error =
                                                Some(format!("应答 DID {did:#06X} 不匹配"));
                                        }
                                    }
                                    Answer::Negative { nrc, .. } => {
                                        item.error =
                                            Some(format!("NRC {nrc:#04X} {}", uds::nrc_text(*nrc)));
                                    }
                                    _ => item.error = Some("应答异常".to_string()),
                                }
                                item.at = t;
                            }
                            inner.ver_scan = if idx + 1 < VERSION_DIDS.len() {
                                Some(idx + 1)
                            } else {
                                None
                            };
                        }
                    }
                    // DID 数据流监控记账（轮询来的；手动读同一个 DID 也会更新）
                    let polled = inner.did_poll.take();
                    note_did_answer(inner, &ans, polled, t);
                }
                None => {}
            }

            rows.push(Row {
                t,
                kind: "isotp",
                ch: "CAN1",
                id: format!("0x{id:X}"),
                ftype: "ISO-TP",
                dir: "Rx",
                len: data.len() as u8,
                data: hex(&data),
                note,
            });
        }
        Event::IsoTpProgress { .. } => {}
        Event::IsoTpFlow {
            id,
            flow,
            block,
            st_min,
        } => {
            // 发送侧多帧依赖 ECU 的流控帧：喂给事务器。续帧不能在这里立刻发
            // （poll 期间 transport 被临时取走了），由同一轮后面的 drive_check 发。
            inner.tester.on_flow_control(id, flow, block, st_min, t);
        }
        Event::Kline { flags, bytes } => {
            inner.rx += 1;
            // 仪表「K 线 ECU」预留区：记下最近一帧（前 16 字节）与计数
            inner.dash.kline_count = inner.dash.kline_count.saturating_add(1);
            inner.dash.kline_at = t;
            inner.dash.kline_last = Some(hex(&bytes[..bytes.len().min(16)]));
            rows.push(Row {
                t,
                kind: "kline",
                ch: "K线",
                id: String::new(),
                ftype: "KLINE",
                dir: "Rx",
                len: bytes.len() as u8,
                data: hex(&bytes),
                note: format!("flags={flags:#04X}"),
            });
        }
        Event::Ack {
            cmd,
            outcome,
            detail,
        } => {
            let ok = matches!(outcome, AckOutcome::Ok);
            let what = match outcome {
                AckOutcome::Ok => "OK".to_string(),
                AckOutcome::Busy { retry_after_ms } => format!("BUSY 稍后重试 {retry_after_ms}ms"),
                AckOutcome::BadArg => "BAD_ARG 参数非法".to_string(),
                AckOutcome::NotSupported => "NOT_SUPPORTED 不支持".to_string(),
                AckOutcome::BusOff => "BUS_OFF 总线关闭".to_string(),
            };
            let mut note = format!("cmd {cmd:#04X} {what}");
            if detail != 0 {
                note.push_str(&format!(" detail={detail}"));
            }
            rows.push(Row {
                t,
                kind: if ok { "ack" } else { "err" },
                ch: "",
                id: String::new(),
                ftype: "ACK",
                dir: "",
                len: 0,
                data: String::new(),
                note,
            });
        }
        Event::DecodeErr(d) => {
            inner.err += 1;
            rows.push(Row::text(t, "err", format!("链路解码错误：{d:?}")));
        }
    }
}

/// DM1 / DM2 载荷 → 一行可读摘要。
///
/// 例如：`DM1 2条 · SPN100 机油压力 FMI1 数值低于下限 · SPN110 冷却液温度 FMI3 电压高`。
fn dm_summary(data: &[u8]) -> Option<String> {
    let dm = dm::Dm::parse(data)?;
    let n = dm.count();
    if n == 0 {
        return Some("DM1 无故障码".to_string());
    }
    let mut s = format!("DM1 {n}条");
    for (i, d) in dm.dtcs().enumerate() {
        if i >= 3 {
            s.push_str(" …");
            break;
        }
        let name = dm::spn_name(d.spn).unwrap_or("未知参数");
        s.push_str(&format!(
            " · SPN{} {} FMI{} {}",
            d.spn,
            name,
            d.fmi,
            dm::fmi_text(d.fmi)
        ));
        if d.oc != 0 {
            s.push_str(&format!(" OC{}", d.oc));
        }
    }
    Some(s)
}

/// 字节 → 大写十六进制（空格分隔）。
fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&format!("{b:02X}"));
    }
    s
}

/// 解析十六进制串（允许空格 / 逗号 / 横线分隔）。
fn parse_hex(s: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = s
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',' && *c != '-')
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    // 允许 "0x" 前缀（写了也只取一次）
    let cleaned = cleaned
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .to_string();
    if cleaned.len() % 2 != 0 {
        return Err("数据必须是偶数个十六进制字符（如 11 22 33 44）".to_string());
    }
    let b = cleaned.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 2);
    let mut i = 0;
    while i < b.len() {
        let hi = hex_val(b[i]).ok_or_else(|| format!("非法十六进制字符：{}", b[i] as char))?;
        let lo =
            hex_val(b[i + 1]).ok_or_else(|| format!("非法十六进制字符：{}", b[i + 1] as char))?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// 窗口尺寸记忆文件名（存在 `%LOCALAPPDATA%\ArcticFarmer\` 或临时目录）。
fn window_state_path() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("ArcticFarmer").join("window.txt")
}

/// 读出上次保存的窗口宽高（物理像素）；不存在或非法返回 `None`。
fn load_window_size() -> Option<(u32, u32)> {
    let s = std::fs::read_to_string(window_state_path()).ok()?;
    let mut it = s.trim().split(',');
    let w: u32 = it.next()?.trim().parse().ok()?;
    let h: u32 = it.next()?.trim().parse().ok()?;
    if (800..=10000).contains(&w) && (500..=10000).contains(&h) {
        Some((w, h))
    } else {
        None
    }
}

/// 保存窗口尺寸。
fn save_window_size(w: u32, h: u32) {
    let p = window_state_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, format!("{w},{h}"));
}

fn main() {
    let saved = load_window_size();
    tauri::Builder::default()
        .manage(AppState {
            inner: Mutex::new(Inner::new()),
        })
        .setup(move |app| {
            // 恢复上次窗口尺寸（按逻辑像素设置，高 DPI 也合理）
            if let Some((w, h)) = saved {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(
                        w as f64, h as f64,
                    )));
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::Resized(size) = event {
                    if (800..=10000).contains(&size.width) && (500..=10000).contains(&size.height) {
                        save_window_size(size.width, size.height);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_ports,
            connect,
            disconnect,
            poll,
            ping,
            set_can_bitrate,
            set_kline_baud,
            send_kline,
            send_can,
            claim_address,
            reset,
            uds_request,
            uds_raw,
            read_versions,
            io_control,
            routine_control,
            j1939_clear,
            checkup_start,
            periodic_add,
            periodic_toggle,
            periodic_remove,
            periodic_clear,
            did_add,
            did_toggle,
            did_remove,
            did_clear,
            set_uds_timeout,
            record_start,
            record_stop,
            raw_start,
            raw_stop,
            select_device,
            set_isotp_opts,
            set_uds_p2,
            set_keepalive,
            faults_clear,
            load_dbc,
            unload_dbc
        ])
        .run(tauri::generate_context!())
        .expect("ArcticFarmer 启动失败");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_accepts_spaces_and_commas() {
        assert_eq!(parse_hex("11 22 33").unwrap(), vec![0x11, 0x22, 0x33]);
        assert_eq!(parse_hex("11,22,33").unwrap(), vec![0x11, 0x22, 0x33]);
        assert_eq!(parse_hex("aabb").unwrap(), vec![0xAA, 0xBB]);
        assert_eq!(parse_hex("").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn parse_hex_rejects_odd_length() {
        assert!(parse_hex("112").is_err());
        assert!(parse_hex("zz").is_err());
    }

    #[test]
    fn hex_formats_uppercase_with_spaces() {
        assert_eq!(hex(&[0x11, 0xAB, 0x00]), "11 AB 00");
        assert_eq!(hex(&[]), "");
    }

    #[test]
    fn decode_vin_strips_padding_and_non_printable() {
        let mut b = b"LFV2A21K8D3123456".to_vec();
        b.extend_from_slice(&[0x00, 0x00, 0xFF]);
        assert_eq!(decode_vin(&b), "LFV2A21K8D3123456");
        assert_eq!(decode_vin(&[]), "");
        assert_eq!(decode_vin(&[0xFF, 0x00]), "");
        assert_eq!(decode_vin(b"ABC\x01DEF"), "ABC");
    }

    #[test]
    fn uds_request_kinds_map_to_requests() {
        assert_eq!(
            uds_request_from("read_dtc", 0).unwrap().0.encode(),
            vec![0x19, 0x02, 0xFF]
        );
        assert_eq!(
            uds_request_from("read_vin", 0).unwrap().0.encode(),
            vec![0x22, 0xF1, 0x90]
        );
        assert_eq!(
            uds_request_from("session_extended", 0).unwrap().0.encode(),
            vec![0x10, 0x03]
        );
        assert_eq!(
            uds_request_from("read_did", 0xF190).unwrap().0.encode(),
            vec![0x22, 0xF1, 0x90]
        );
        assert!(uds_request_from("nope", 0).is_err());
        assert!(uds_request_from("read_did", 0x1_0000).is_err());
    }

    #[test]
    fn did_helpers_pick_ascii_and_names() {
        assert_eq!(ascii_of(b"LFV2A21K8D"), "LFV2A21K8D");
        assert_eq!(ascii_of(&[0x01, 0x02]), "");
        assert_eq!(ascii_of(b"AB\x00CD"), "AB");
        assert_eq!(did_name(0xF190), "VIN");
        assert_eq!(did_name(0x1234), "");
    }

    #[test]
    fn csv_row_escapes_and_formats() {
        assert_eq!(csv_esc("abc"), "abc");
        assert_eq!(csv_esc("a,b"), "\"a,b\"");
        assert_eq!(csv_esc("a\"b"), "\"a\"\"b\"");
        let r = Row {
            t: 1234,
            kind: "can",
            ch: "CAN1",
            id: "0x7DF".to_string(),
            ftype: "STD",
            dir: "Rx",
            len: 8,
            data: "02 01 00".to_string(),
            note: "含,逗号".to_string(),
        };
        assert_eq!(
            csv_row(&r),
            "1.234,can,CAN1,0x7DF,STD,Rx,8,02 01 00,\"含,逗号\"\r\n"
        );
    }

    #[test]
    fn dm_faults_are_aggregated() {
        let mut inner = Inner::new();
        // DM1：灯 0/0 + 1 条 DTC（SPN 100 FMI 1 OC 5 CM 0）
        // DTC 4 字节布局：b0=SPN低8位（0x64） b1=SPN 15..8（0x00）
        //                b2=SPN 18..16<<5 | FMI（0x01） b3=CM<<7 | OC（0x05）
        let dm1 = [0x00, 0x00, 0x64, 0x00, 0x01, 0x05, 0x00, 0x00];
        note_dm_faults(&mut inner, 0x00_FECA, 0x00, &dm1, 100);
        note_dm_faults(&mut inner, 0x00_FECA, 0x00, &dm1, 200);
        assert_eq!(inner.faults.len(), 1);
        let f = &inner.faults[0];
        assert_eq!(f.spn, 100);
        assert_eq!(f.fmi, 1);
        assert_eq!(f.oc, 5);
        assert_eq!(f.count, 2);
        assert_eq!(f.first_at, 100);
        assert_eq!(f.last_at, 200);
        // DM2 同一条码算另一项（PGN 不同）
        note_dm_faults(&mut inner, 0x00_FECB, 0x00, &dm1, 300);
        assert_eq!(inner.faults.len(), 2);
    }

    #[test]
    fn unknown_kinds_map_to_new_uds_requests() {
        assert_eq!(
            uds_request_from("session_programming", 0).unwrap().0.encode(),
            vec![0x10, 0x02]
        );
        assert_eq!(
            uds_request_from("reset_soft", 0).unwrap().0.encode(),
            vec![0x11, 0x03]
        );
        assert_eq!(
            uds_request_from("security_seed", 0).unwrap().0.encode(),
            vec![0x27, 0x01]
        );
    }

    #[test]
    fn version_dids_are_all_standard_and_named() {
        assert_eq!(VERSION_DIDS.len(), 9);
        for did in VERSION_DIDS {
            assert!(!did_name(did).is_empty(), "DID {did:#06X} 缺名称");
        }
        // 初始 9 项全空：没读过的 DID 不会显示成「读到 0 字节」
        let inner = Inner::new();
        assert_eq!(inner.versions.len(), VERSION_DIDS.len());
        assert!(inner.versions.iter().all(|v| v.value.is_none()));
        assert!(inner.ver_scan.is_none());
    }

    #[test]
    fn j1939_clear_request_payload_and_id() {
        // PGN 59904 请求的数据域：被请求 PGN 小端 3 字节
        assert_eq!(j1939_req_payload(0x00_FED3), [0xD3, 0xFE, 0x00]);
        assert_eq!(j1939_req_payload(0x00_FECC), [0xCC, 0xFE, 0x00]);
        // ID 形状 0x18EA<DA><SA>
        let id = j1939::build_ext_id(6, j1939::PGN_REQUEST, 0xF9, Some(0x00));
        assert_eq!(id, 0x18EA_00F9);
        let global = j1939::build_ext_id(6, j1939::PGN_REQUEST, 0xF9, Some(0xFF));
        assert_eq!(global, 0x18EA_FFF9);
    }

    #[test]
    fn j1939_clear_ack_is_matched_and_reported() {
        let mut inner = Inner::new();
        inner.dm_clear = Some(DmClearWait {
            sa: 0x00,
            pgn: 0x00_FED3,
            at: 100,
        });
        let mut rows = Vec::new();
        // ACK：控制字节 0 + 被应答 PGN 65235（小端 D3 FE 00）+ 源地址 F9
        let ev = Event::J1939 {
            id: j1939::IdInfo {
                priority: 6,
                pgn: 0x00_E800,
                sa: 0x00,
                da: Some(0xF9),
                pdu_format: 0xE8,
                ps: 0xF9,
            },
            pgn_name: Some("ACK 应答"),
            data: vec![0x00, 0xD3, 0xFE, 0x00, 0xF9, 0xFF, 0xFF, 0xFF],
        };
        push_event(&mut inner, ev, 200, &mut rows);
        assert!(inner.dm_clear.is_none());
        assert!(inner.uds_last.contains("清码成功"));
        assert!(rows.iter().any(|r| r.kind == "ok"));
    }
}
