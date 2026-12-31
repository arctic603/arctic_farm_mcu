//! `vci-host`：把 Arctic603 固件的 SLIP 流解码成可读输出。
//!
//! ## 用法
//!
//! ```text
//! vci-host [选项] [文件]
//!
//!   -h, --help     显示帮助
//!   -c, --csv      输出 CSV（方便丢进 Excel / pandas）
//!   -r, --raw      只打印每帧的十六进制，不做协议解析
//!   -q, --quiet    不打印结尾统计
//! ```
//!
//! 不带文件参数时从标准输入读，所以两种接法都行：
//!
//! ```bash
//! # 直接从串口读（Linux / macOS）
//! stty -F /dev/ttyUSB0 921600 raw -echo && cat /dev/ttyUSB0 | vci-host
//!
//! # 或者先把抓到的字节存下来，反复回放
//! cat /dev/ttyUSB0 > capture.bin
//! vci-host capture.bin
//!
//! # 只要 CAN 帧，导出 CSV
//! vci-host -c capture.bin > can.csv
//! ```
//!
//! ## 为什么不用串口库
//!
//! 这个工具只负责"解码"，不负责"打开串口"。
//! 串口参数（921600 8N1）用系统的 `stty` / 设备管理器设好就行。
//! 少一个 `serialport` 依赖，就少一份跨平台编译的麻烦，
//! 也方便在 CI 里用录制的字节流做回归测试。

use std::fs::File;
use std::io::{self, Read, Write};
use std::time::Instant;

use vci_bridge::{pgn_db, signals, uds};
use vci_core::{adc, can, dm, isotp, j1939, kline, link, slip};

/// 命令行选项。
struct Options {
    csv: bool,
    raw: bool,
    quiet: bool,
    file: Option<String>,
}

fn main() {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("vci-host: {msg}");
            print_usage();
            std::process::exit(2);
        }
    };

    if let Err(e) = run(&opts) {
        eprintln!("vci-host: {e}");
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
用法: vci-host [选项] [文件]

  -h, --help     显示本帮助
  -c, --csv      输出 CSV（默认输出对齐表格）
  -r, --raw      只打印每帧的十六进制，不做协议解析
  -q, --quiet    不打印结尾统计

不带文件参数时从标准输入读取。"
    );
}

fn parse_args() -> Result<Options, String> {
    let mut o = Options {
        csv: false,
        raw: false,
        quiet: false,
        file: None,
    };

    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                std::process::exit(0);
            }
            "-c" | "--csv" => o.csv = true,
            "-r" | "--raw" => o.raw = true,
            "-q" | "--quiet" => o.quiet = true,
            other if other.starts_with('-') => {
                return Err(format!("未知选项 {other}"));
            }
            other => {
                if o.file.is_some() {
                    return Err(format!("只能指定一个输入文件，收到 {other}"));
                }
                o.file = Some(other.to_string());
            }
        }
    }

    Ok(o)
}

fn run(opts: &Options) -> io::Result<()> {
    let mut src: Box<dyn Read> = match &opts.file {
        Some(path) => Box::new(File::open(path)?),
        None => Box::new(io::stdin()),
    };

    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    if opts.csv && !opts.raw {
        writeln!(out, "t_ms,msg,bus,id,ext,rtr,dlc,data,flags,note")?;
    }

    let mut dec = slip::Decoder::new();
    let mut iso = isotp::Reassembler::new();
    let mut stats = Totals::default();
    let mut buf = [0u8; 4096];
    let t0 = Instant::now();

    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }

        for &b in &buf[..n] {
            if dec.push(b).is_none() {
                continue;
            }
            let t_ms = t0.elapsed().as_micros() as u64 / 1000;
            if handle_frame(dec.frame(), t_ms, opts, &mut iso, &mut out, &mut stats).is_err() {
                // 下游管道关了（比如 `| head`），直接退出
                return Ok(());
            }
        }
    }

    if !opts.quiet {
        eprintln!(
            "\n共 {} 帧：CAN {} / K线 {} / ADC {} / STATUS {}，SLIP 错误 {} 次",
            stats.frames, stats.can, stats.kline, stats.adc, stats.status, dec.errors
        );
    }

    Ok(())
}

/// 累计计数。
#[derive(Default)]
struct Totals {
    frames: u64,
    can: u64,
    kline: u64,
    adc: u64,
    status: u64,
}

/// 处理一帧（已经过 SLIP 解帧）。
fn handle_frame<W: Write>(
    frame: &[u8],
    t_ms: u64,
    opts: &Options,
    iso: &mut isotp::Reassembler,
    out: &mut W,
    stats: &mut Totals,
) -> io::Result<()> {
    stats.frames += 1;

    if opts.raw {
        writeln!(out, "{t_ms:>8}  {}", hex(frame))?;
        return Ok(());
    }

    let Some((hdr, payload)) = link::parse(frame) else {
        writeln!(out, "{t_ms:>8}  ?? 帧校验失败，长度 {}", frame.len())?;
        return Ok(());
    };

    match hdr.msg_type {
        link::msg::CAN_FRAME => {
            stats.can += 1;
            match can::CanFrame::decode(payload) {
                Some((bus, f)) => {
                    // J1939（DM1/DM2 故障码 + 仪表数值）与 UDS（ISO-TP 重组后解析）摘要
                    let note = describe_can(bus, &f, iso);
                    if opts.csv {
                        writeln!(
                            out,
                            "{t_ms},CAN,{bus},{:08X},{},{},{},{},{},{}",
                            f.id,
                            f.extended as u8,
                            f.rtr as u8,
                            f.dlc,
                            hex(&f.data[..f.dlc as usize]),
                            hdr.flags,
                            csv_escape(&note)
                        )?;
                    } else if note.is_empty() {
                        writeln!(
                            out,
                            "{t_ms:>8}ms  CAN{bus}  {:08X}{}  dlc={}  {}",
                            f.id,
                            if f.extended { "x" } else { " " },
                            f.dlc,
                            hex(&f.data[..f.dlc as usize])
                        )?;
                    } else {
                        writeln!(
                            out,
                            "{t_ms:>8}ms  CAN{bus}  {:08X}{}  dlc={}  {}  | {}",
                            f.id,
                            if f.extended { "x" } else { " " },
                            f.dlc,
                            hex(&f.data[..f.dlc as usize]),
                            note
                        )?;
                    }
                }
                None => writeln!(
                    out,
                    "{t_ms:>8}ms  CAN? 载荷长度不对（{} 字节）",
                    payload.len()
                )?,
            }
        }
        link::msg::KLINE_FRAME => {
            stats.kline += 1;
            if opts.csv {
                writeln!(out, "{t_ms},KLINE,,,,,,{},{},", hex(payload), hdr.flags)?;
            } else {
                writeln!(
                    out,
                    "{t_ms:>8}ms  K线    {}  {}",
                    describe_kline(payload),
                    hex(payload)
                )?;
            }
        }
        link::msg::ADC_SNAPSHOT => {
            stats.adc += 1;
            if opts.csv {
                let vals: Vec<String> = payload
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]).to_string())
                    .collect();
                writeln!(out, "{t_ms},ADC,,,,,,{},,", vals.join(";"))?;
            } else {
                writeln!(out, "{t_ms:>8}ms  ADC    {}", describe_adc(payload))?;
            }
        }
        link::msg::STATUS => {
            stats.status += 1;
            if let Some(s) = link::Status::decode(payload) {
                if opts.csv {
                    writeln!(
                        out,
                        "{t_ms},STATUS,,,,,,{},{},",
                        format!(
                            "up={}s can1={} can2={} kline={} drop={} slip_err={}",
                            s.uptime_s,
                            s.can1_rx,
                            s.can2_rx,
                            s.kline_rx,
                            s.tx_drop,
                            s.slip_errors
                        ),
                        s.flags
                    )?;
                } else {
                    writeln!(
                        out,
                        "{t_ms:>8}ms  STATUS up={}s can1={} can2={} kline={} drop={} slip_err={} flags=0x{:02X}",
                        s.uptime_s,
                        s.can1_rx,
                        s.can2_rx,
                        s.kline_rx,
                        s.tx_drop,
                        s.slip_errors,
                        s.flags
                    )?;
                }
            }
        }
        other => {
            writeln!(
                out,
                "{t_ms:>8}ms  ?? 未知消息类型 0x{other:02X}，载荷 {} 字节",
                payload.len()
            )?;
        }
    }

    Ok(())
}

/// CAN 帧的协议摘要：J1939（DM1/DM2 + 仪表数值）或 UDS（ISO-TP 重组后解析）。
///
/// 只处理 CAN1：11 位 OBD 范围（`0x7DF` / `0x7E0..=0x7EF`）与 29 位 `0x18DA..`。
fn describe_can(bus: u8, f: &can::CanFrame, iso: &mut isotp::Reassembler) -> String {
    if f.rtr || bus != 0 {
        return String::new();
    }
    let data = &f.data[..f.dlc as usize];
    if f.extended {
        if isotp::is_obd29_id(f.id) {
            return describe_isotp(f.id, data, iso);
        }
        return describe_j1939(f.id, data);
    }
    if isotp::is_obd_id(f.id) {
        return describe_isotp(f.id, data, iso);
    }
    String::new()
}

/// J1939：PGN 名 + DM1/DM2 故障码 + 已支持的仪表数值。
fn describe_j1939(raw_id: u32, data: &[u8]) -> String {
    let info = j1939::parse_ext_id(raw_id);
    let mut parts: Vec<String> = Vec::new();
    match pgn_db::name(info.pgn) {
        Some(name) => parts.push(name.to_string()),
        None => parts.push(format!("PGN {:#06X}", info.pgn)),
    }
    if info.pgn == 0x00_FECA || info.pgn == 0x00_FECB {
        if let Some(d) = dm::Dm::parse(data) {
            let dtcs: Vec<String> = d
                .dtcs()
                .map(|t| {
                    format!(
                        "SPN{} {} FMI{} OC{}",
                        t.spn,
                        dm::spn_name(t.spn).unwrap_or("?"),
                        t.fmi,
                        t.oc
                    )
                })
                .collect();
            let tag = if info.pgn == 0x00_FECA { "DM1" } else { "DM2" };
            if dtcs.is_empty() {
                parts.push(format!("{tag} 0 条"));
            } else {
                parts.push(format!("{tag} {} 条: {}", dtcs.len(), dtcs.join("; ")));
            }
        }
    }
    for r in signals::decode(info.pgn, data) {
        let (name, unit) = match r.key {
            signals::Key::Rpm => ("rpm", "r/min"),
            signals::Key::Coolant => ("coolant", "degC"),
            signals::Key::OilTemp => ("oilTemp", "degC"),
            signals::Key::Speed => ("speed", "km/h"),
            signals::Key::FuelRate => ("fuelRate", "L/h"),
            signals::Key::OilPressure => ("oilPress", "kPa"),
            signals::Key::EngineHours => ("hours", "h"),
        };
        parts.push(format!("{name}={:.2} {unit}", r.value));
    }
    parts.join(" | ")
}

/// UDS：ISO-TP 重组后的响应摘要（正响应 / 负响应 NRC / 读故障码条数）。
fn describe_isotp(id: u32, data: &[u8], iso: &mut isotp::Reassembler) -> String {
    match iso.on_frame(data) {
        isotp::Outcome::Complete => {
            let payload = iso.payload().to_vec();
            if let Some(resp) = uds::parse(&payload) {
                match resp {
                    uds::Response::Positive { sid, .. } => {
                        if sid == 0x59 {
                            let n = uds::parse_dtcs(&payload).map(|l| l.count()).unwrap_or(0);
                            format!("UDS 读故障码 {n} 条")
                        } else {
                            format!("UDS 正响应 {sid:#04X} {}", uds::sid_text(sid))
                        }
                    }
                    uds::Response::Negative { sid, nrc } => format!(
                        "UDS 负响应 {sid:#04X} {} NRC {nrc:#04X} {}",
                        uds::sid_text(sid),
                        uds::nrc_text(nrc)
                    ),
                }
            } else {
                format!("ISO-TP {id:#X} {} 字节", payload.len())
            }
        }
        isotp::Outcome::Started { len } => format!("ISO-TP 首帧 总长 {len}"),
        isotp::Outcome::Progress { received, expected } => {
            format!("ISO-TP 进度 {received}/{expected}")
        }
        isotp::Outcome::FlowControl { .. } => "ISO-TP 流控".to_string(),
        isotp::Outcome::Ignored => String::new(),
    }
}

/// CSV 字段转义（含逗号 / 引号 / 换行时加双引号，内部引号加倍）。
fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// K 线帧的可读摘要：目标/源地址、数据长度、校验。
fn describe_kline(payload: &[u8]) -> String {
    if payload.len() < 2 {
        return "载荷太短".to_string();
    }
    let flags = payload[0];
    let len = payload[1] as usize;
    let body = if payload.len() >= 2 + len {
        &payload[2..2 + len]
    } else {
        &payload[2..]
    };

    let mut s = String::new();
    match kline::Header::parse(body) {
        Some(h) => {
            s.push_str(&format!(
                "目标={:02X} 源={:02X} 数据={}字节",
                h.target, h.source, h.data_len
            ));
        }
        None => s.push_str("帧头不完整"),
    }
    s.push_str(if flags & link::bus_flags::CHECKSUM_BAD != 0 {
        "  校验错"
    } else if flags & link::bus_flags::CHECKSUM_OK != 0 {
        "  校验OK"
    } else {
        ""
    });
    if flags & link::bus_flags::TRUNCATED != 0 {
        s.push_str("  截断");
    }
    s
}

/// ADC 快照的可读输出：每路通道名 + 电压。
fn describe_adc(payload: &[u8]) -> String {
    let mut s = String::new();
    for (i, def) in adc::CHANNELS.iter().enumerate() {
        let off = i * 2;
        if off + 2 > payload.len() {
            break;
        }
        let mv = u16::from_le_bytes([payload[off], payload[off + 1]]) as u32;
        if i > 0 {
            s.push(' ');
        }
        // 去掉 ADC_ 前缀，省得每行都重复一遍
        let name = def.name.strip_prefix("ADC_").unwrap_or(def.name);
        s.push_str(&format!("{name}={:.2}V", mv as f64 / 1000.0));
        if adc::is_over_range(mv, def) {
            s.push_str("(超量程!)");
        }
    }
    s
}

/// 字节切片转十六进制字符串，每字节两位，空格分隔。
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