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
use embassy_sync::channel::{Channel, Receiver};
use embassy_time::{Duration, Instant, Timer};
use embedded_io_async::{Read, Write};
use vci_core::{can as cancore, j1939, kline, link, slip};

use crate::bus::{
    ADC_PERIOD_MS, BUS_CHAN, BusEvent, CAN1_CFG, CAN1_TX, CAN2_CFG, CAN2_TX, CanTxReq,
    CHANNEL_CAP, FrameTx, KLINE_BAUD_REQ, KLINE_TX, STATS, UART_TX_MAX,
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
/// K 线帧要 2 字节头 + 64 字节数据 = 66，是三种事件里最大的。
const PAYLOAD_MAX: usize = 2 + kline::CAPTURE_MAX;

/// 载荷缓冲区必须装得下三种事件里最大的那个。
///
/// `PAYLOAD_MAX` 是个手算的数，靠下面的编译期断言钉住：
/// 以后谁改了 `vci-core` 里的长度常量，这里会**编译失败**，
/// 而不是运行期 `payload[2..2 + n]` 切片越界 panic（HardFault）。
const _: () = assert!(
    PAYLOAD_MAX >= cancore::CanFrame::FN_HEADER_LEN + cancore::MAX_DATA,
    "CAN 帧载荷超过 PAYLOAD_MAX"
);
const _: () = assert!(
    PAYLOAD_MAX >= 2 + kline::CAPTURE_MAX,
    "K 线帧载荷超过 PAYLOAD_MAX"
);
const _: () = assert!(
    PAYLOAD_MAX >= vci_core::adc::CHANNEL_COUNT * 2,
    "ADC 快照载荷超过 PAYLOAD_MAX"
);
const _: () = assert!(
    PAYLOAD_MAX >= link::Ack::LEN,
    "命令应答载荷超过 PAYLOAD_MAX"
);

/// 心跳间隔（秒）。
const STATUS_PERIOD_S: u64 = 1;

/// 上行任务：把 [`BusEvent`] 打包成 SLIP 字节流发出去。
///
/// `status` 通道用来插队发 STATUS 帧（`PING` 命令）。
/// 三个等待源用 `select3` 合并，避免再起一个任务。
#[embassy_executor::task]
pub async fn uplink_task(
    mut tx: BufferedUartTx<'static>,
    rx: Receiver<'static, CriticalSectionRawMutex, BusEvent, CHANNEL_CAP>,
    status: Receiver<'static, CriticalSectionRawMutex, UplinkMsg, 4>,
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
        // V1.4 上 J1708 整条通路已取消（U4 收发器不贴装、PB10/PB11/PC4 悬空），
        // 协议里的 `SET_J1708_ENABLE` / `TX_J1708` 两个命令号也一并删除，
        // 旧号落到下面的兜底分支。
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

        // ---- 发送类命令 ----
        //
        // 这三条的共同点：**必须回应答**。配置命令改本板状态，
        // 不回也行（上位机可以读 STATUS 核对）；发送命令改的是总线，
        // 不回执的话上位机永远不知道帧到底出没出去。
        //
        // 成功应答由各总线任务在真正写完硬件后发出（那时才知道邮箱满没满），
        // 这里只回"参数不合法 / 通道满"这类当场就能判定的失败。

        link::cmd::TX_CAN_FRAME => {
            // 载荷布局与上行 CAN_FRAME 完全一致，直接复用 `decode`，
            // 好处是上下行同一份编解码，不会一边改了另一边忘了。
            match cancore::CanFrame::decode(args) {
                Some((bus, frame)) => {
                    let req = CanTxReq {
                        cmd,
                        // detail 回报实际 dlc：上位机可据此确认没被截断
                        detail: frame.dlc as u16,
                        frame,
                    };
                    match bus {
                        0 => {
                            if CAN1_TX.try_send(req).is_err() {
                                reply(link::Ack::new(cmd, link::ack::BUSY, 0));
                            }
                        }
                        1 => {
                            if CAN2_TX.try_send(req).is_err() {
                                reply(link::Ack::new(cmd, link::ack::BUSY, 0));
                            }
                        }
                        // bus_id 只有 0/1。写错就明确报错，
                        // 不要"反正也是发不出去"地静默丢掉。
                        _ => reply(link::Ack::new(cmd, link::ack::BAD_ARG, bus as u16)),
                    }
                }
                None => reply(link::Ack::new(cmd, link::ack::BAD_ARG, args.len() as u16)),
            }
        }
        link::cmd::TX_KLINE => {
            match parse_frame_tx(args) {
                Some(req) => {
                    if KLINE_TX.try_send(req).is_err() {
                        reply(link::Ack::new(cmd, link::ack::BUSY, 0));
                    }
                }
                None => reply(link::Ack::new(cmd, link::ack::BAD_ARG, args.len() as u16)),
            }
        }
        link::cmd::J1939_CLAIM_ADDRESS => {
            // 载荷：sa(1) | name(8, u64 小端)
            //
            // 为什么这里要自己拼一帧，而不是让上位机直接发 TX_CAN_FRAME：
            // 29 位 ID 里的 PGN 必须由 PF/PS 反推，上位机填错一个位
            // 整网就认不出这是地址声明。封装成命令，ID 由固件保证正确。
            if args.len() < 9 {
                reply(link::Ack::new(cmd, link::ack::BAD_ARG, args.len() as u16));
            } else {
                let sa = args[0];
                if sa > j1939::ADDRESS_MAX {
                    // 254/255 不是合法源地址：前者是"我不声明"，
                    // 后者是全局目标地址，拿它当 SA 发出去等于伪造广播源。
                    reply(link::Ack::new(cmd, link::ack::BAD_ARG, sa as u16));
                } else {
                    let mut name = [0u8; 8];
                    name.copy_from_slice(&args[1..9]);

                    let frame = cancore::CanFrame {
                        // PGN 60928 是 PDU1，PS 固定填 255（全局），
                        // 所以 ID 恒为 0x18EEFF00 | sa。
                        id: j1939::build_ext_id(
                            j1939::ADDRESS_CLAIM_PRIORITY,
                            j1939::PGN_ADDRESS_CLAIMED,
                            sa,
                            None,
                        ),
                        dlc: 8,
                        data: name,
                        extended: true,
                        rtr: false,
                    };

                    let req = CanTxReq {
                        cmd,
                        detail: sa as u16,
                        frame,
                    };
                    // 地址声明永远走 CAN1——那是 J1939 口。
                    if CAN1_TX.try_send(req).is_err() {
                        reply(link::Ack::new(cmd, link::ack::BUSY, sa as u16));
                    }
                }
            }
        }
        // 未知命令兜底。
        //
        // 配置段（0x01..0x10）的命令协议本来就没定义应答，静默忽略即可；
        // 但发送段（0x11..0x20）的命令**上位机在等回执**，不回它会一直挂起。
        // V1.4 删掉了 J1708 的两条命令，老上位机若还按旧号发（如 0x12），
        // 就靠这条明确回 `NOT_SUPPORTED`，让它当场知道这条路没了。
        other if (link::cmd::TX_CAN_FRAME..0x20).contains(&other) => {
            reply(link::Ack::new(other, link::ack::NOT_SUPPORTED, 0));
        }
        _ => {}
    }
}

/// 把一条命令的应答塞进上行通道。
///
/// 从 `cmd_task` 直接投，不经过各总线任务——因为这里回的都用不着硬件，
/// 是"当场就能判定失败"的情况。塞不进说明上行已经堵死，
/// 丢帧比阻塞好：阻塞会把命令接收一起卡住。
fn reply(ack: link::Ack) {
    if BUS_CHAN.try_send(BusEvent::CmdAck(ack)).is_err() {
        STATS.drop_one();
    }
}

/// 解析 `len(1) | bytes(len)` 形式的 UART 类载荷。
///
/// 返回 `None` 的两种情况都算参数错：
/// - `len == 0`：发一个空帧没有意义，多半是上位机拼包拼错了；
/// - `len` 比实际数据长：说明帧被截断，按声明长度发会把缓冲区里的 0 发上车。
fn parse_frame_tx(args: &[u8]) -> Option<FrameTx> {
    let n = *args.first()? as usize;
    if n == 0 || n > UART_TX_MAX || args.len() < 1 + n {
        return None;
    }
    let mut req = FrameTx {
        len: n as u8,
        data: [0u8; UART_TX_MAX],
    };
    req.data[..n].copy_from_slice(&args[1..1 + n]);
    Some(req)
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
        BusEvent::CmdAck(ack) => {
            // 命令应答。走同一条通道，所以它在流里的位置天然排在
            // "产生这次发送的那个采集事件"之后，上位机按序消费即可。
            let n = ack.encode(&mut payload)?;
            (link::msg::CMD_ACK, 0u8, n)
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