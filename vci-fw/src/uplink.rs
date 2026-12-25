//! 上行链路：[`BusEvent`] → [`link`] 帧 → SLIP → USART2 → ESP32-C3。
//!
//! 同时负责反方向：USART2 ← SLIP ← [`link::msg::COMMAND`] ← ESP32 ← 上位机。
//!
//! ## 为什么拆两个任务
//!
//! USART2 被 `split()` 成发送半边和接收半边，两个半边是独立的对象，
//! 正好各归一个任务：
//!
//! - [`uplink_task`] 只做"取事件、打包、发出去"，唯一的等待点是
//!   上行通道和硬件发送缓冲，永不阻塞采集；
//! - [`cmd_task`] 只做"收字节、解帧、派发命令"，命令本身不在这里执行，
//!   而是写进原子变量或另一个通道，由各总线任务自己取——
//!   这样改波特率不会卡住接收，也不会跟采集任务抢外设。
//!
//! ## 缓冲区为什么是 `static mut`
//!
//! 帧缓冲（522 字节）和 SLIP 线缓冲（1046 字节）都不小。
//! embassy 的任务跑在主栈上，两个缓冲放栈上一共 1.5 KB，
//! 加上中断栈和别的任务调用深度，很容易把 8 KB 栈吃光。
//! 所以放 `static`，由各自唯一的任务持有，用 `unsafe` 取可变引用。
//!
//! 这里的 `unsafe` 是**可控的**：`FRAME_BUF` 只被 `uplink_task` 访问，
//! `CMD_DEC` 只被 `cmd_task` 访问，两者不共享、不跨任务传递。

use core::sync::atomic::Ordering;

use embassy_futures::select::{select3, Either3};
use embassy_stm32::usart::{BufferedUartRx, BufferedUartTx};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::{Duration, Instant, Timer};
use embedded_io_async::{Read, Write};
use vci_core::{can as cancore, kline, link, slip};

use crate::bus::{
    BusEvent, CHANNEL_CAP, J1708_ENABLED, KLINE_BAUD_REQ, ADC_PERIOD_MS, CAN1_CFG, CAN2_CFG, STATS,
};

/// 上行通道的"控制消息"。
///
/// 只有"上位机想要一份状态"这一种。之所以不走 [`BusEvent`]，
/// 是因为 STATUS 帧不是总线数据，混在采集流里会让上位机的排序逻辑变复杂。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UplinkMsg {
    /// 立刻发一帧 STATUS。
    Status,
}

/// STATUS 请求通道（`PING` 命令和 1 秒心跳都往这里塞）。
pub static STATUS_REQ: Channel<CriticalSectionRawMutex, UplinkMsg, 4> = Channel::new();

/// 上行帧缓冲。只被 [`uplink_task`] 访问。
static mut FRAME_BUF: [u8; link::MAX_FRAME] = [0u8; link::MAX_FRAME];
/// SLIP 编码后的线缓冲。最坏情况是 2 倍帧长 + 2。
static mut WIRE_BUF: [u8; slip::encoded_max(link::MAX_FRAME)] =
    [0u8; slip::encoded_max(link::MAX_FRAME)];

/// 下行解码器。只被 [`cmd_task`] 访问。
///
/// `Decoder` 自带 1024 字节的帧缓冲，所以必须是 `static`。
static mut CMD_DEC: slip::Decoder = slip::Decoder::new();

/// 一条 [`link`] 帧里载荷的最大长度。
///
/// K 线帧要 2 字节头 + 64 字节数据 = 66，是四种事件里最大的。
const PAYLOAD_MAX: usize = 2 + kline::CAPTURE_MAX;

/// 心跳间隔（秒）。
const STATUS_PERIOD_S: u64 = 1;

/// 上行任务：把 [`BusEvent`] 打包成 SLIP 字节流发出去。
///
/// `status` 通道用来插队发 STATUS 帧（`PING` 命令）。
/// 三个等待源用 `select3` 合并，避免再起一个任务。
#[embassy_executor::task]
pub async fn uplink_task(
    mut tx: BufferedUartTx<'static>,
    mut rx: Receiver<'static, CriticalSectionRawMutex, BusEvent, CHANNEL_CAP>,
    mut status: Receiver<'static, CriticalSectionRawMutex, UplinkMsg, 4>,
) {
    let mut seq: u16 = 0;
    let mut last_status = Instant::now();

    loop {
        // 用绝对时刻而不是 `after_secs`：`select3` 每次循环都会重建定时器，
        // 如果用相对延时，只要事件来得比 1 秒快，心跳就永远不会触发。
        let deadline = last_status + Duration::from_secs(STATUS_PERIOD_S);
        let ev = select3(rx.receive(), status.receive(), Timer::at(deadline)).await;

        let built = match ev {
            Either3::First(ev) => {
                let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME_BUF) };
                build_event_frame(&ev, &mut seq, frame)
            }
            Either3::Second(_) => {
                let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME_BUF) };
                build_status_frame(&mut seq, frame)
            }
            Either3::Third(_) => {
                last_status = Instant::now();
                let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME_BUF) };
                build_status_frame(&mut seq, frame)
            }
        };

        let Some(n) = built else {
            continue;
        };

        // 两个缓冲区是两个不同的 static，同时取可变引用是合法的。
        // SAFETY: `FRAME_BUF` 和 `WIRE_BUF` 都只被本任务访问。
        let (frame, wire) = unsafe {
            (
                &mut *core::ptr::addr_of_mut!(FRAME_BUF),
                &mut *core::ptr::addr_of_mut!(WIRE_BUF),
            )
        };

        let m = match slip::encode(&frame[..n], wire) {
            Some(m) => m,
            None => continue,
        };

        if tx.write_all(&wire[..m]).await.is_err() {
            // 发送失败通常是 USART 配置被改坏了，不值得复位，计数交给 STATUS
            STATS.drop_one();
        }
    }
}

/// 下行任务：解 SLIP + [`link`] 帧，派发命令。
///
/// 只拿接收半边。发送半边归 [`uplink_task`]，两者不共享。
#[embassy_executor::task]
pub async fn cmd_task(mut rx: BufferedUartRx<'static>) {
    let mut buf = [0u8; 64];

    loop {
        let n = match rx.read(&mut buf).await {
            Ok(n) => n,
            Err(_) => continue,
        };

        for &b in &buf[..n] {
            // SAFETY: `CMD_DEC` 只被本任务访问。
            let dec = unsafe { &mut *core::ptr::addr_of_mut!(CMD_DEC) };
            if dec.push(b).is_none() {
                continue;
            }

            // `frame()` 借用 `dec`，内容在下次 `push` 之前有效——
            // 这里在同一个循环体里用完，安全。
            match link::parse(dec.frame()) {
                Some((hdr, payload)) => {
                    if hdr.msg_type == link::msg::COMMAND {
                        handle_cmd(payload);
                    }
                }
                None => {
                    STATS.slip_errors.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }
}

/// 执行一条下行命令。
///
/// 命令本身不在这里"执行"，只写请求：
/// - 改波特率 → 写通道，由各总线任务在自己的循环里取；
/// - 改周期 / 使能 → 写原子变量，采集任务每次循环自己读；
/// - 复位 → 直接触发。
///
/// 这样命令处理永远不会阻塞接收，也不会跟采集任务抢外设。
fn handle_cmd(payload: &[u8]) {
    let Some(&cmd) = payload.first() else {
        return;
    };
    let args = &payload[1..];

    match cmd {
        link::cmd::PING => {
            let _ = STATUS_REQ.try_send(UplinkMsg::Status);
        }
        link::cmd::SET_CAN1_BITRATE => {
            if let Some(v) = read_u32(args) {
                let _ = CAN1_CFG.try_send(v);
            }
        }
        link::cmd::SET_CAN2_BITRATE => {
            if let Some(v) = read_u32(args) {
                let _ = CAN2_CFG.try_send(v);
            }
        }
        link::cmd::SET_KLINE_BAUD => {
            if let Some(v) = read_u32(args) {
                // 0 表示"不改"，所以这里不做范围检查，交给 K 线任务
                KLINE_BAUD_REQ.store(v, Ordering::Relaxed);
            }
        }
        link::cmd::SET_J1708_ENABLE => {
            if let Some(&v) = args.first() {
                J1708_ENABLED.store(v != 0, Ordering::Relaxed);
            }
        }
        link::cmd::SET_ADC_PERIOD_MS => {
            if args.len() >= 2 {
                let ms = u16::from_le_bytes([args[0], args[1]]);
                // 下限 10 ms：再快 ADC 也采不过来，还会把上行通道灌满
                ADC_PERIOD_MS.store(ms.max(10), Ordering::Relaxed);
            }
        }
        link::cmd::RESET => {
            cortex_m::peripheral::SCB::sys_reset();
        }
        link::cmd::ESP32_PASSTHROUGH => {
            // v1 不实现透传：ESP32 侧自己就能直接访问外网，
            // 让 MCU 转发只会多一次 921600 的搬运。
        }
        _ => {}
    }
}

/// 把一条采集事件编码成 [`link`] 帧，返回整帧长度。
///
/// 缓冲区不够返回 `None`（调用方直接跳过这一帧）。
fn build_event_frame(
    ev: &BusEvent,
    seq: &mut u16,
    out: &mut [u8],
) -> Option<usize> {
    let mut payload = [0u8; PAYLOAD_MAX];

    let (msg_type, flags, n) = match ev {
        BusEvent::Can { bus, frame } => {
            let n = frame.encode(*bus, &mut payload)?;
            (link::msg::CAN_FRAME, 0u8, n)
        }
        BusEvent::J1708(f) => {
            let bytes = f.as_bytes();
            let n = bytes.len().min(u8::MAX as usize);
            let flags = if f.checksum_ok() {
                link::bus_flags::CHECKSUM_OK
            } else {
                link::bus_flags::CHECKSUM_BAD
            };
            payload[0] = flags;
            payload[1] = n as u8;
            payload[2..2 + n].copy_from_slice(&bytes[..n]);
            (link::msg::J1708_FRAME, flags, 2 + n)
        }
        BusEvent::KLine(f) => {
            let n = (f.len as usize).min(kline::CAPTURE_MAX);
            payload[0] = f.flags;
            payload[1] = f.len;
            payload[2..2 + n].copy_from_slice(&f.data[..n]);
            (link::msg::KLINE_FRAME, f.flags, 2 + n)
        }
        BusEvent::Adc(mv) => {
            for (i, v) in mv.iter().enumerate() {
                let s = (*v).min(u16::MAX as u32) as u16;
                payload[i * 2..i * 2 + 2].copy_from_slice(&s.to_le_bytes());
            }
            (link::msg::ADC_SNAPSHOT, 0u8, mv.len() * 2)
        }
    };

    let s = *seq;
    *seq = seq.wrapping_add(1);
    link::build(msg_type, flags, s, &payload[..n], out)
}

/// 把当前状态编码成 STATUS 帧。
fn build_status_frame(seq: &mut u16, out: &mut [u8]) -> Option<usize> {
    let uptime_s = (Instant::now().as_micros() / 1_000_000).min(u32::MAX as u64) as u32;
    let st = STATS.snapshot(uptime_s);

    let mut payload = [0u8; link::Status::LEN];
    st.encode(&mut payload)?;

    let s = *seq;
    *seq = seq.wrapping_add(1);
    link::build(link::msg::STATUS, 0, s, &payload, out)
}

/// 从参数里读一个小端 u32。
fn read_u32(b: &[u8]) -> Option<u32> {
    if b.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// 顺手确认一下 [`cancore::CanFrame`] 的编码长度上限没变。
///
/// 编译期断言，防止以后有人改了 `CanFrame` 的布局却忘了这里。
const _: () = assert!(cancore::MAX_DATA == 8);