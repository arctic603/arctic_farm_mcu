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

use vci_core::{adc, can, j1708, kline, link, slip};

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
        writeln!(out, "t_ms,msg,bus,id,ext,rtr,dlc,data,flags")?;
    }

    let mut dec = slip::Decoder::new();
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
            if handle_frame(dec.frame(), t_ms, opts, &mut out, &mut stats).is_err() {
                // 下游管道关了（比如 `| head`），直接退出
                return Ok(());
            }
        }
    }

    if !opts.quiet {
        eprintln!(
            "\n共 {} 帧：CAN {} / J1708 {} / K线 {} / ADC {} / STATUS {}，SLIP 错误 {} 次",
            stats.frames, stats.can, stats.j1708, stats.kline, stats.adc, stats.status, dec.errors
        );
    }

    Ok(())
}

/// 累计计数。
#[derive(Default)]
struct Totals {
    frames: u64,
    can: u64,
    j1708: u64,
    kline: u64,
    adc: u64,
    status: u64,
}

/// 处理一帧（已经过 SLIP 解帧）。
fn handle_frame<W: Write>(
    frame: &[u8],
    t_ms: u64,
    opts: &Options,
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
                    if opts.csv {
                        writeln!(
                            out,
                            "{t_ms},CAN{bus},{:08X},{},{},{},{},{}",
                            f.id,
                            f.extended as u8,
                            f.rtr as u8,
                            f.dlc,
                            hex(&f.data[..f.dlc as usize]),
                            hdr.flags
                        )?;
                    } else {
                        writeln!(
                            out,
                            "{t_ms:>8}ms  CAN{bus}  {:08X}{}  dlc={}  {}",
                            f.id,
                            if f.extended { "x" } else { " " },
                            f.dlc,
                            hex(&f.data[..f.dlc as usize])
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
        link::msg::J1708_FRAME => {
            stats.j1708 += 1;
            if opts.csv {
                writeln!(out, "{t_ms},J1708,,,,,,{},{}", hex(payload), hdr.flags)?;
            } else {
                writeln!(
                    out,
                    "{t_ms:>8}ms  J1708  {}  {}",
                    describe_j1708(payload),
                    hex(payload)
                )?;
            }
        }
        link::msg::KLINE_FRAME => {
            stats.kline += 1;
            if opts.csv {
                writeln!(out, "{t_ms},KLINE,,,,,,{},{}", hex(payload), hdr.flags)?;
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
                writeln!(out, "{t_ms},ADC,,,,,,{},", vals.join(";"))?;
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
                        "{t_ms},STATUS,,,,,,{},{}",
                        format!(
                            "up={}s can1={} can2={} j1708={} kline={} drop={} slip_err={}",
                            s.uptime_s,
                            s.can1_rx,
                            s.can2_rx,
                            s.j1708_rx,
                            s.kline_rx,
                            s.tx_drop,
                            s.slip_errors
                        ),
                        s.flags
                    )?;
                } else {
                    writeln!(
                        out,
                        "{t_ms:>8}ms  STATUS up={}s can1={} can2={} j1708={} kline={} drop={} slip_err={} flags=0x{:02X}",
                        s.uptime_s,
                        s.can1_rx,
                        s.can2_rx,
                        s.j1708_rx,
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

/// J1708 帧的可读摘要：MID / PID / 校验。
fn describe_j1708(payload: &[u8]) -> String {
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
    match j1708::Header::parse(body) {
        Some(h) => {
            s.push_str(&format!("MID={:02X} PID={:04X}", h.mid, h.pid));
            if h.pid19 {
                s.push_str(" (PID19)");
            }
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