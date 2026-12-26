//! 总线采集：CAN1 / CAN2 / J1708 / K 线 → [`BusEvent`] → 上行通道。
//!
//! ## 为什么每个总线一个任务
//!
//! 四条总线的"帧边界"来源完全不同：
//!
//! | 总线 | 边界依据 | 实现方式 |
//! |------|----------|----------|
//! | CAN1/CAN2 | 硬件邮箱 | bxCAN 中断 + FIFO，`read().await` |
//! | J1708 | **字节间空闲 ≥ 2 字节时间** | 量两次 `read()` 之间的间隔 |
//! | K 线 | 帧头里的长度字段 | 状态机按 `format` 字节算长度 |
//! | ADC | 定时 | 固定周期轮询 |
//!
//! 硬塞进一个 `select` 里，四套逻辑会互相干扰；分开写，每个任务只关心自己的
//! 边界条件，出了问题也好定位。
//!
//! ## 背压策略
//!
//! 所有任务都用 `try_send` 往上行通道塞。通道满就丢帧并累加 [`Stats::tx_drop`]，
//! **绝不 `await` 阻塞**——CAN 的接收 FIFO 只有 3 个邮箱，任务一阻塞就会丢帧，
//! 而且丢的还是"已经收到但没上报"的帧，比丢新帧更糟。
//!
//! ## 帧间隔的测量精度
//!
//! J1708 的 `eager_reads = Some(1)` 让 USART 每收一个字节就唤醒一次任务，
//! 所以正常情况下 `read()` 一次只返回 1 字节，两次 `read()` 的间隔 ≈ 字节间隔。
//! 任务被别的事情耽误时，一次 `read()` 会返回多字节，这时只有**块首字节**带
//! 真实间隔，块内字节填 0 —— 这是 [`j1708::Assembler`] 设计时就想好的用法。

use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};

use embassy_futures::select::{select, Either};
use embassy_stm32::can::{Can, Frame};
use embassy_stm32::gpio::Output;
use embassy_stm32::usart::{BufferedUartRx, BufferedUartTx};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::{Instant, Timer};
use embedded_can::Id;
use embedded_io_async::Read;
use vci_core::adc::CHANNEL_COUNT;
use vci_core::{can as cancore, j1708, kline, link};

use crate::adc::Adc1;

/// 上行通道容量。
///
/// 64 帧 × 约 72 字节 ≈ 4.6 KB。CAN 在 250 kbps 下理论峰值约 8000 帧/秒，
/// 但上行链路（921600）每秒只能送走约 3400 帧，所以通道 inherently 会满；
/// 满了就丢，靠 [`Stats::tx_drop`] 让上位机知道丢了多少。
pub const CHANNEL_CAP: usize = 64;

/// K 线单帧捕获上限（沿用协议库的定义，见 [`vci_core::kline::CAPTURE_MAX`]）。
pub const KLINE_CAPTURE_MAX: usize = kline::CAPTURE_MAX;

/// J1708 组帧缓冲。比协议上限多 3 字节，超长帧能被发现而不是一头撞墙。
pub const J1708_BUF: usize = 32;

/// 下行命令通道容量（命令很少，2 帧足够）。
pub const CFG_CAP: usize = 4;

/// ADC 采样周期（毫秒），可由 `SET_ADC_PERIOD_MS` 改写。
pub static ADC_PERIOD_MS: AtomicU16 = AtomicU16::new(200);

/// K 线波特率请求值（0 = 不改），由 `SET_KLINE_BAUD` 写入，K 线任务自己取。
pub static KLINE_BAUD_REQ: AtomicU32 = AtomicU32::new(0);

/// J1708 接收使能，由 `SET_J1708_ENABLE` 改写。
pub static J1708_ENABLED: AtomicBool = AtomicBool::new(true);

/// 上行通道。所有采集任务往这里塞，`uplink` 任务从这里取。
pub static BUS_CHAN: Channel<CriticalSectionRawMutex, BusEvent, CHANNEL_CAP> = Channel::new();

/// CAN1 波特率请求（`SET_CAN1_BITRATE`）。
pub static CAN1_CFG: Channel<CriticalSectionRawMutex, u32, CFG_CAP> = Channel::new();

/// CAN2 波特率请求（`SET_CAN2_BITRATE`）。
pub static CAN2_CFG: Channel<CriticalSectionRawMutex, u32, CFG_CAP> = Channel::new();

/// 一帧 K 线报文（协议库的类型，这里换个短名字）。
pub use vci_core::kline::Frame as KLineFrame;
/// K 线组帧器（协议库的类型，这里换个短名字）。
pub use vci_core::kline::Assembler as KLineAssembler;

/// 采集到的总线事件。
///
/// 这个枚举是整个固件的"总线数据总线"：所有采集任务生产它，
/// `uplink` 任务消费它。变体按"最省空间"排，`Can` 最常见所以放第一个。
#[derive(Clone, Debug)]
pub enum BusEvent {
    /// 一帧 CAN。`bus` = 0 表示 CAN1，1 表示 CAN2。
    Can { bus: u8, frame: cancore::CanFrame },
    /// 一帧 J1708 / J1587。
    J1708(j1708::Frame),
    /// 一帧 K 线 / KW1281。
    KLine(KLineFrame),
    /// 10 路模拟量快照，单位毫伏。
    Adc([u32; CHANNEL_COUNT]),
}

/// 全局计数器。
///
/// 上位机靠 [`link::Status`] 判断链路和各总线是否活着，
/// 所以这里全部用原子类型，任何任务都能读、任何任务都能加。
pub struct Stats {
    pub can1_rx: AtomicU32,
    pub can2_rx: AtomicU32,
    pub j1708_rx: AtomicU32,
    pub kline_rx: AtomicU32,
    /// 上行通道满导致的丢帧数。
    pub tx_drop: AtomicU16,
    /// SLIP 解码错误（由 cmd 任务累加）。
    pub slip_errors: AtomicU16,
    /// 上行被按键暂停。
    pub paused: AtomicBool,
}

impl Stats {
    /// 建一个全零计数器。
    pub const fn new() -> Self {
        Self {
            can1_rx: AtomicU32::new(0),
            can2_rx: AtomicU32::new(0),
            j1708_rx: AtomicU32::new(0),
            kline_rx: AtomicU32::new(0),
            tx_drop: AtomicU16::new(0),
            slip_errors: AtomicU16::new(0),
            paused: AtomicBool::new(false),
        }
    }

    /// 丢一帧（通道满）。
    pub fn drop_one(&self) {
        self.tx_drop.fetch_add(1, Ordering::Relaxed);
    }

    /// 按总线累加接收计数。
    pub fn bump(&self, bus: u8) {
        match bus {
            0 => {
                self.can1_rx.fetch_add(1, Ordering::Relaxed);
            }
            1 => {
                self.can2_rx.fetch_add(1, Ordering::Relaxed);
            }
            2 => {
                self.j1708_rx.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                self.kline_rx.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// 当前上行暂停标志。
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// 打包成 [`link::Status`] 载荷。
    pub fn snapshot(&self, uptime_s: u32) -> link::Status {
        let mut flags = 0u8;
        if self.is_paused() {
            flags |= link::status_flags::PAUSED;
        }
        link::Status {
            uptime_s,
            can1_rx: self.can1_rx.load(Ordering::Relaxed),
            can2_rx: self.can2_rx.load(Ordering::Relaxed),
            j1708_rx: self.j1708_rx.load(Ordering::Relaxed),
            kline_rx: self.kline_rx.load(Ordering::Relaxed),
            flags,
            slip_errors: self.slip_errors.load(Ordering::Relaxed),
            tx_drop: self.tx_drop.load(Ordering::Relaxed),
        }
    }
}

/// 全局计数器实例。
pub static STATS: Stats = Stats::new();

// ===================================================================
// CAN
// ===================================================================

/// CAN1 采集任务（J1939 / ISO 15765-4，PB8/PB9）。
#[embassy_executor::task]
pub async fn can1_task(
    can: Can<'static>,
    cfg: Receiver<'static, CriticalSectionRawMutex, u32, CFG_CAP>,
) {
    can_loop(0, can, cfg).await
}

/// CAN2 采集任务（CANEX，PB12/PB13）。
#[embassy_executor::task]
pub async fn can2_task(
    can: Can<'static>,
    cfg: Receiver<'static, CriticalSectionRawMutex, u32, CFG_CAP>,
) {
    can_loop(1, can, cfg).await
}

/// CAN 波特率白名单（bps）。
///
/// ⚠️ 为什么必须有这张表：embassy-stm32 的 `set_bitrate()` 内部是
/// `calc_can_timings(bitrates, clock).unwrap()`。bxCAN 的 BTR 只有
/// BRP(1..1024) × TSEG1(1..16) × TSEG2(1..8) 三档可调，
/// 在 36 MHz 的 CAN 时钟下**不是任何数值都能凑出来**——
/// 比如上位机随手填个 33333，`calc_can_timings` 返回 `None`，
/// 然后 `.unwrap()` 直接 panic，整块板子 HardFault。
///
/// 这张表里的 9 个值都已在 36 MHz 下逐个算过，全部有解：
/// 10k(BRP225,TSEG13,TSEG2 2)、20k(120,12,2)、50k(45,13,2)、
/// 100k(24,12,2)、125k(18,13,2)、250k(9,13,2)、500k(6,9,2)、
/// 800k(3,12,2)、1M(4,7,1)。
///
/// 要加非标准速率，先把 BRP/TSEG 算出来填进注释，别直接放行。
const CAN_BITRATES: [u32; 9] = [
    10_000, 20_000, 50_000, 100_000, 125_000, 250_000, 500_000, 800_000, 1_000_000,
];

/// 这个波特率在白名单里吗？
fn is_std_bitrate(b: u32) -> bool {
    CAN_BITRATES.contains(&b)
}

/// CAN 采集主循环。
///
/// 用 `select` 同时等两件事：
/// 1. `can.read()` —— 总线来帧（中断驱动，零延迟）；
/// 2. `cfg.receive()` —— 上位机要求改波特率。
///
/// 每轮再把 FIFO 里剩下的帧一次读完。bxCAN 的接收 FIFO 只有 3 个邮箱，
/// 只读一帧就回去 await 的话，突发报文会溢出。
async fn can_loop(
    bus: u8,
    mut can: Can<'static>,
    mut cfg: Receiver<'static, CriticalSectionRawMutex, u32, CFG_CAP>,
) {
    let tx = BUS_CHAN.sender();
    let mut bitrate = 250_000u32;

    loop {
        let ev = select(can.read(), cfg.receive()).await;

        match ev {
            Either::First(Ok(env)) => {
                emit_can(bus, &env.frame, &tx);
            }
            Either::First(Err(_e)) => {
                // 总线错误（总线关闭 / 过载）。帧本身丢了，计数交给 STATUS 帧，
                // 这里不做恢复——bxCAN 的自动恢复由硬件完成。
            }
            Either::Second(b) => {
                // 只放行标准波特率，理由见 [`CAN_BITRATES`]。
                // 不在白名单里的请求**静默忽略**——不回错误帧，
                // 因为命令通道没有应答机制，回也回不去。
                if b != bitrate && is_std_bitrate(b) {
                    can.modify_config().set_bitrate(b);
                    bitrate = b;
                    // 换速率会丢帧，把残留的读干净，别把旧速率下的帧混进来
                    while can.try_read().is_ok() {}
                }
            }
        }

        while let Ok(env) = can.try_read() {
            emit_can(bus, &env.frame, &tx);
        }
    }
}

/// 把一帧 embassy CAN 帧转成 [`BusEvent`] 塞进上行通道。
fn emit_can(bus: u8, frame: &Frame, tx: &Sender<'static, CriticalSectionRawMutex, BusEvent, CHANNEL_CAP>) {
    let id = match frame.id() {
        Id::Standard(s) => s.as_raw() as u32,
        Id::Extended(e) => e.as_raw(),
    };
    let extended = matches!(frame.id(), Id::Extended(_));
    let dlc = frame.header().len().min(cancore::MAX_DATA as u8);

    let mut data = [0u8; cancore::MAX_DATA];
    let src = frame.data();
    let n = (dlc as usize).min(src.len());
    data[..n].copy_from_slice(&src[..n]);

    let cf = cancore::CanFrame {
        id,
        dlc,
        data,
        extended,
        rtr: frame.header().rtr(),
    };

    STATS.bump(bus);
    if tx.try_send(BusEvent::Can { bus, frame: cf }).is_err() {
        STATS.drop_one();
    }
}

// ===================================================================
// J1708
// ===================================================================

/// J1708 采集任务。
///
/// `_tx` 是 USART3 的发送半边，v1 只收不发，但**必须留着**：
/// `BufferedUartTx` 一旦被 drop 会 deinit 掉发送缓冲，
/// 而 `BufferedUartRx::drop` 只有在 `tx_buf` 为空时才会关中断，
/// 两个半边必须同时活着。
#[embassy_executor::task]
pub async fn j1708_task(
    mut rx: BufferedUartRx<'static>,
    _tx: BufferedUartTx<'static>,
    _de: Output<'static>,
) {
    let tx = BUS_CHAN.sender();
    let mut asm = j1708::Assembler::new();
    let mut buf = [0u8; J1708_BUF];
    let mut last = Instant::now();

    loop {
        // 空闲超时用来收尾：帧间空闲本身会触发组帧，但"最后一帧发完就没人再发"
        // 的情况下没有下一个字节来触发，只能靠超时 flush。
        let ev = select(rx.read(&mut buf), Timer::after_millis(J1708_IDLE_MS)).await;

        match ev {
            Either::First(Ok(n)) if n > 0 => {
                let now = Instant::now();
                let gap = now.duration_since(last).as_micros().min(u32::MAX as u64) as u32;
                last = now;

                if !J1708_ENABLED.load(Ordering::Relaxed) {
                    asm.reset();
                    continue;
                }

                for (i, &b) in buf[..n].iter().enumerate() {
                    // 只有块首字节带真实间隔，块内字节紧挨着
                    let gap_us = if i == 0 { gap } else { 0 };
                    if let Some(f) = asm.push(b, gap_us) {
                        emit_j1708(f, &tx);
                    }
                }
            }
            Either::First(Ok(_)) => {}
            Either::First(Err(_)) => {
                // UART 错误（噪声 / 帧错误 / 溢出）。半截帧不可信，整段丢。
                asm.reset();
            }
            Either::Second(_) => {
                if let Some(f) = asm.flush() {
                    emit_j1708(f, &tx);
                }
            }
        }
    }
}

/// J1708 空闲判定时间（毫秒）。
///
/// 9600bps 下 2 个字节时间 ≈ 2.1 ms，取 10 ms 留足余量，
/// 又不会让"帧已收完但没上报"的状态持续太久。
const J1708_IDLE_MS: u64 = 10;

/// 上报一帧 J1708。
fn emit_j1708(f: j1708::Frame, tx: &Sender<'static, CriticalSectionRawMutex, BusEvent, CHANNEL_CAP>) {
    STATS.bump(2);
    if tx.try_send(BusEvent::J1708(f)).is_err() {
        STATS.drop_one();
    }
}

// ===================================================================
// K 线
// ===================================================================

/// K 线采集任务（KW1281 / KWP2000，UART4）。
///
/// 跟 J1708 不同，K 线的帧长写在帧头里，不需要量字节间隔。
/// 但仍然要超时收尾：对端发了一半就断线时，状态机会一直等剩下的字节。
#[embassy_executor::task]
pub async fn kline_task(mut rx: BufferedUartRx<'static>, _tx: BufferedUartTx<'static>) {
    let tx = BUS_CHAN.sender();
    let mut asm = KLineAssembler::new();
    let mut buf = [0u8; 32];

    loop {
        let ev = select(rx.read(&mut buf), Timer::after_millis(KLINE_IDLE_MS)).await;

        match ev {
            Either::First(Ok(n)) if n > 0 => {
                for &b in &buf[..n] {
                    if let Some(f) = asm.push(b) {
                        emit_kline(f, &tx);
                    }
                }
            }
            Either::First(Ok(_)) => {}
            Either::First(Err(_)) => asm.reset(),
            Either::Second(_) => {
                if let Some(f) = asm.flush() {
                    emit_kline(f, &tx);
                }
            }
        }

        // 波特率热切换。放在循环尾部，每次唤醒都会检查一次。
        let req = KLINE_BAUD_REQ.swap(0, Ordering::Relaxed);
        if req != 0 {
            let _ = rx.set_baudrate(req);
        }
    }
}

/// K 线空闲判定时间（毫秒）。
const KLINE_IDLE_MS: u64 = 20;

/// 上报一帧 K 线。
fn emit_kline(f: KLineFrame, tx: &Sender<'static, CriticalSectionRawMutex, BusEvent, CHANNEL_CAP>) {
    STATS.bump(3);
    if tx.try_send(BusEvent::KLine(f)).is_err() {
        STATS.drop_one();
    }
}

// ===================================================================
// ADC
// ===================================================================

/// ADC 采集任务。
///
/// 10 通道 × 每通道 2 次转换 × 约 20 µs ≈ 0.4 ms，
/// 所以采样本身是"卡一下"，默认 200 ms 周期下占比 0.2%，可以忽略。
#[embassy_executor::task]
pub async fn adc_task(mut adc: Adc1) {
    let tx = BUS_CHAN.sender();

    loop {
        let mv = adc.sample_all_mv();
        if tx.try_send(BusEvent::Adc(mv)).is_err() {
            STATS.drop_one();
        }
        Timer::after_millis(ADC_PERIOD_MS.load(Ordering::Relaxed) as u64).await;
    }
}