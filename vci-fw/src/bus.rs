//! 总线采集：CAN1 / CAN2 / K 线 → [`BusEvent`] → 上行通道。
//!
//! ## 为什么每个总线一个任务
//!
//! 各总线的"帧边界"来源完全不同：
//!
//! | 总线 | 边界依据 | 实现方式 |
//! |------|----------|----------|
//! | CAN1/CAN2 | 硬件邮箱 | bxCAN 中断 + FIFO，`read().await` |
//! | K 线 | 帧头里的长度字段 | 状态机按 `format` 字节算长度 |
//! | ADC | 定时 | 固定周期轮询 |
//!
//! 硬塞进一个 `select` 里，几套逻辑会互相干扰；分开写，每个任务只关心自己的
//! 边界条件，出了问题也好定位。
//!
//! ## 背压策略
//!
//! 所有任务都用 `try_send` 往上行通道塞。通道满就丢帧并累加 [`Stats::tx_drop`]，
//! **绝不 `await` 阻塞**——CAN 的接收 FIFO 只有 3 个邮箱，任务一阻塞就会丢帧，
//! 而且丢的还是"已经收到但没上报"的帧，比丢新帧更糟。
//!
//! ## V1.4 的变化
//!
//! **J1708 整条通路已删除**（固件任务、协议模块、链路命令号三处一起删）：
//! U4 收发器不再贴装、PB10/PB11/PC4 全部悬空，留着只会对着空气收噪声。
//! 现在固件只跑 CAN1 / CAN2 / K 线 / ADC 四条采集任务，
//! 其中 CAN1 / CAN2 是 UDS（ISO 15765-4）与 J1939 的主通路。

use core::sync::atomic::{AtomicU16, AtomicU32, Ordering};

use embassy_futures::select::{select3, Either3};
use embassy_stm32::can::{Can, Frame};
use embassy_stm32::usart::{BufferedUartRx, BufferedUartTx};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::Timer;
use embedded_can::Id;
use embedded_io_async::Read;
use vci_core::adc::CHANNEL_COUNT;
use vci_core::{can as cancore, kline, link};

use crate::adc::Adc1;

/// 上行通道容量。
///
/// 64 帧 × 约 72 字节 ≈ 4.6 KB。CAN 在 250 kbps 下理论峰值约 8000 帧/秒，
/// 但上行链路（921600）每秒只能送走约 3400 帧，所以通道 inherently 会满；
/// 满了就丢，靠 [`Stats::tx_drop`] 让上位机知道丢了多少。
pub const CHANNEL_CAP: usize = 64;

/// 下行命令通道容量（命令很少，2 帧足够）。
pub const CFG_CAP: usize = 4;

/// ADC 采样周期（毫秒），可由 `SET_ADC_PERIOD_MS` 改写。
pub static ADC_PERIOD_MS: AtomicU16 = AtomicU16::new(200);

/// K 线波特率请求值（0 = 不改），由 `SET_KLINE_BAUD` 写入，K 线任务自己取。
pub static KLINE_BAUD_REQ: AtomicU32 = AtomicU32::new(0);

/// 上行通道。所有采集任务往这里塞，`uplink` 任务从这里取。
pub static BUS_CHAN: Channel<CriticalSectionRawMutex, BusEvent, CHANNEL_CAP> = Channel::new();

/// CAN1 波特率请求（`SET_CAN1_BITRATE`）。
pub static CAN1_CFG: Channel<CriticalSectionRawMutex, u32, CFG_CAP> = Channel::new();

/// CAN2 波特率请求（`SET_CAN2_BITRATE`）。
pub static CAN2_CFG: Channel<CriticalSectionRawMutex, u32, CFG_CAP> = Channel::new();

/// 发送队列容量。
///
/// 8 帧够用：上位机发命令是"发一条等一条 ACK"的节奏，
/// 真要连发（比如 J1939 多包传输）也该由上位机自己控速，
/// 这里塞满了就回 `BUSY`，比悄悄排队更可控。
///
/// ## 为什么是独立队列而不是一个共享队列
///
/// 共享队列的话，CAN1 任务可能取到"发给 CAN2"的请求，只能再放回去。
/// 放回去这一步既可能失败（队列又满了），也可能造成两个任务互相踢皮球。
/// 一条总线一个队列，`cmd_task` 按目标直接投递，没有路由问题。
pub const TX_CAP: usize = 8;

/// UART 类总线待发帧的最大字节数。
///
/// 取 K 线的 [`kline::CAPTURE_MAX`]（64）——现在只有 K 线走这个类型，
/// 留这么大是为了 K 线的 64 字节长帧。
pub const UART_TX_MAX: usize = kline::CAPTURE_MAX;

/// 一条 UART 类总线的待发帧（当前只有 K 线在用）。
#[derive(Clone, Copy, Debug)]
pub struct FrameTx {
    /// 有效字节数，`0..=UART_TX_MAX`。
    pub len: u8,
    /// 数据。只有 `data[..len]` 有效，其余为 0。
    pub data: [u8; UART_TX_MAX],
}

/// 一条 CAN 待发请求。
///
/// 比 [`cancore::CanFrame`] 多带两个字段，都是**给 ACK 用的**：
///
/// - `cmd`：原始命令号。J1939 地址声明（`0x14`）和裸发一帧（`0x11`）
///   在总线上都是"往 CAN1 写一帧"，但上位机必须能区分这两件事，
///   不能全都回成 `0x11`。
/// - `detail`：成功时写进 ACK 的附加信息。`TX_CAN_FRAME` 填实际 dlc，
///   `J1939_CLAIM_ADDRESS` 填声明用的源地址。
///
/// 这两个字段在投递时就算好了，发送任务只管原样回报，
/// 避免发送任务再去猜"这帧是哪个命令发来的"。
#[derive(Clone, Copy, Debug)]
pub struct CanTxReq {
    /// 原始命令号，见 [`link::cmd`]。
    pub cmd: u8,
    /// ACK 的 `detail` 字段（成功时回报）。
    pub detail: u16,
    /// 要发的帧。
    pub frame: cancore::CanFrame,
}

/// CAN1 待发帧队列。
pub static CAN1_TX: Channel<CriticalSectionRawMutex, CanTxReq, TX_CAP> = Channel::new();
/// CAN2 待发帧队列。
pub static CAN2_TX: Channel<CriticalSectionRawMutex, CanTxReq, TX_CAP> = Channel::new();
/// K 线待发帧队列。
pub static KLINE_TX: Channel<CriticalSectionRawMutex, FrameTx, TX_CAP> = Channel::new();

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
    /// 一帧 K 线 / KW1281。
    KLine(KLineFrame),
    /// 3 路模拟量快照，单位毫伏。顺序见 [`vci_core::adc::CHANNELS`]。
    Adc([u32; CHANNEL_COUNT]),
    /// 命令执行结果（发给上位机的回执）。
    ///
    /// 走同一条上行通道而不是另开一条，是为了让 ACK 跟总线数据保持**同序**：
    /// 上位机看到 ACK 时，之前产生的采集帧一定已经排在它前面发出去了。
    CmdAck(link::Ack),
}

/// 全局计数器。
///
/// 上位机靠 [`link::Status`] 判断链路和各总线是否活着，
/// 所以这里全部用原子类型，任何任务都能读、任何任务都能加。
///
/// V1.4 上只剩 CAN1 / CAN2 / K 线三个计数，与 [`link::Status`] 的 23 字节布局一一对应。
pub struct Stats {
    pub can1_rx: AtomicU32,
    pub can2_rx: AtomicU32,
    pub kline_rx: AtomicU32,
    /// 上行通道满导致的丢帧数。
    pub tx_drop: AtomicU16,
    /// SLIP 解码错误（由 cmd 任务累加）。
    pub slip_errors: AtomicU16,
}

impl Stats {
    /// 建一个全零计数器。
    pub const fn new() -> Self {
        Self {
            can1_rx: AtomicU32::new(0),
            can2_rx: AtomicU32::new(0),
            kline_rx: AtomicU32::new(0),
            tx_drop: AtomicU16::new(0),
            slip_errors: AtomicU16::new(0),
        }
    }

    /// 丢一帧（通道满）。
    pub fn drop_one(&self) {
        self.tx_drop.fetch_add(1, Ordering::Relaxed);
    }

    /// 按总线累加接收计数。
    ///
    /// `bus` 取值与 [`BusEvent::Can`] 的 `bus` 字段一致：0 = CAN1，1 = CAN2；
    /// 其余值算 K 线（K 线任务传 3）。
    pub fn bump(&self, bus: u8) {
        match bus {
            0 => {
                self.can1_rx.fetch_add(1, Ordering::Relaxed);
            }
            1 => {
                self.can2_rx.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                self.kline_rx.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// 打包成 [`link::Status`] 载荷。
    pub fn snapshot(&self, uptime_s: u32) -> link::Status {
        link::Status {
            uptime_s,
            can1_rx: self.can1_rx.load(Ordering::Relaxed),
            can2_rx: self.can2_rx.load(Ordering::Relaxed),
            kline_rx: self.kline_rx.load(Ordering::Relaxed),
            // V1.4 没有按键，原来的 PAUSED 位来源已删除，这里恒为 0。
            // 只有 bus-off 才会置位，而 bus-off 由各 CAN 任务自己置。
            flags: 0,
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

/// CAN1 任务（J1939 / ISO 15765-4，PB8/PB9），收发一体。
#[embassy_executor::task]
pub async fn can1_task(
    can: Can<'static>,
    cfg: Receiver<'static, CriticalSectionRawMutex, u32, CFG_CAP>,
    txq: Receiver<'static, CriticalSectionRawMutex, CanTxReq, TX_CAP>,
) {
    can_loop(0, can, cfg, txq).await
}

/// CAN2 任务（CANEX，PB12/PB13），收发一体。
#[embassy_executor::task]
pub async fn can2_task(
    can: Can<'static>,
    cfg: Receiver<'static, CriticalSectionRawMutex, u32, CFG_CAP>,
    txq: Receiver<'static, CriticalSectionRawMutex, CanTxReq, TX_CAP>,
) {
    can_loop(1, can, cfg, txq).await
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

/// CAN 主循环。
///
/// 用 `select3` 同时等三件事：
/// 1. `can.read()` —— 总线来帧（中断驱动，零延迟）；
/// 2. `cfg.receive()` —— 上位机要求改波特率；
/// 3. `txq.receive()` —— 上位机要求发帧。
///
/// 每轮再把 FIFO 里剩下的帧一次读完。bxCAN 的接收 FIFO 只有 3 个邮箱，
/// 只读一帧就回去 await 的话，突发报文会溢出。
///
/// ## 发送为什么用 `try_write` 而不是 `write`
///
/// `write()` 会 `await` 到有空闲发送邮箱为止。bxCAN 只有 3 个邮箱，
/// 总线 bus-off 或对方不在时邮箱不会被释放，`write()` 就会**永远挂着**，
/// 连带的接收任务也一起死。`try_write()` 拿不到邮箱立刻返回 `BUSY`，
/// 上位机可以重试或者先查总线状态。
async fn can_loop(
    bus: u8,
    mut can: Can<'static>,
    cfg: Receiver<'static, CriticalSectionRawMutex, u32, CFG_CAP>,
    txq: Receiver<'static, CriticalSectionRawMutex, CanTxReq, TX_CAP>,
) {
    let tx = BUS_CHAN.sender();
    let mut bitrate = 250_000u32;

    loop {
        let ev = select3(can.read(), cfg.receive(), txq.receive()).await;

        match ev {
            Either3::First(Ok(env)) => {
                emit_can(bus, &env.frame, &tx);
            }
            Either3::First(Err(_e)) => {
                // 总线错误（总线关闭 / 过载）。帧本身丢了，计数交给 STATUS 帧，
                // 这里不做恢复——bxCAN 的自动恢复由硬件完成。
            }
            Either3::Second(b) => {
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
            Either3::Third(req) => {
                let ack = send_can(&mut can, &req);
                emit_ack(ack, &tx);
            }
        }

        while let Ok(env) = can.try_read() {
            emit_can(bus, &env.frame, &tx);
        }
    }
}

/// 发一帧 CAN，返回应答。
///
/// 邮箱满 / ID 越界都只回报 `BUSY` 或 `BAD_ARG`，绝不阻塞。
/// 应答里的命令号和 `detail` 直接取请求包，调用方不用再管来源。
fn send_can(can: &mut Can<'static>, req: &CanTxReq) -> link::Ack {
    use embedded_can::{ExtendedId, StandardId};

    let cf = &req.frame;
    let dlc = (cf.dlc as usize).min(cancore::MAX_DATA);

    // ---- 1. ID 合法性**显式**校验 ----
    //
    // ⚠️ 不能只靠下面的 `cf.id as u16`。`Frame::new_standard` 的参数是 u16，
    // 超范围的高位会在类型转换时被**静默丢弃**：
    // `cf.id = 0x1_0000` 截成 `0`，通过 `StandardId::new` 的校验，
    // 然后真的发上总线——上位机以为发的是 A，车上跑的却是 B。
    // 这正是本函数要极力避免的那种错误。
    let id = if cf.extended {
        ExtendedId::new(cf.id).map(Id::Extended)
    } else {
        // 先判范围再 `as u16`，顺序不能反
        if cf.id > 0x07FF {
            None
        } else {
            StandardId::new(cf.id as u16).map(Id::Standard)
        }
    };
    let Some(id) = id else {
        return link::Ack::new(req.cmd, link::ack::BAD_ARG, req.detail);
    };

    // ---- 2. 建帧 ----
    let made = if cf.rtr {
        // 远程帧没有数据段：`dlc` 的语义是"请对方回多少字节"，不是数据长度。
        // 走 `new_data` 会发出一帧**带 8 字节数据的普通帧**，
        // 对端看到的是数据而不是请求，完全两回事。
        Frame::new_remote(id, dlc)
    } else {
        Frame::new_data(id, &cf.data[..dlc])
    };

    let Ok(frame) = made else {
        return link::Ack::new(req.cmd, link::ack::BAD_ARG, req.detail);
    };

    match can.try_write(&frame) {
        Ok(_) => link::Ack::new(req.cmd, link::ack::OK, req.detail),
        Err(_) => link::Ack::new(req.cmd, link::ack::BUSY, req.detail),
    }
}

/// 把一帧 CAN 上报（采集方向）。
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
// 发送公共部分
// ===================================================================

/// 把一条命令应答塞进上行通道。
///
/// 应答是"上位机在等的东西"，塞不进去说明上行已经堵死，
/// 这时候丢帧比阻塞更可取——阻塞会让整个采集链路停摆。
fn emit_ack(ack: link::Ack, tx: &Sender<'static, CriticalSectionRawMutex, BusEvent, CHANNEL_CAP>) {
    if tx.try_send(BusEvent::CmdAck(ack)).is_err() {
        STATS.drop_one();
    }
}

// ===================================================================
// K 线
// ===================================================================

/// K 线采集任务（KW1281 / KWP2000，UART4）。
///
/// K 线的帧长写在帧头里，不需要像串口字节流那样量字节间隔。
/// 但仍然要超时收尾：对端发了一半就断线时，状态机会一直等剩下的字节。
///
/// ⚠️ V1.4 上 U5（L9637D）是 DNP，这路代码保留但**板上没有物理收发器**，
/// 实际收不到任何东西。等有替代料贴上去就能直接用。
#[embassy_executor::task]
pub async fn kline_task(
    mut rx: BufferedUartRx<'static>,
    mut tx: BufferedUartTx<'static>,
) {
    let out = BUS_CHAN.sender();
    let q = KLINE_TX.receiver();
    let mut asm = KLineAssembler::new();
    let mut buf = [0u8; 32];

    loop {
        let ev = select3(rx.read(&mut buf), q.receive(), Timer::after_millis(KLINE_IDLE_MS)).await;

        match ev {
            Either3::First(Ok(n)) if n > 0 => {
                for &b in &buf[..n] {
                    if let Some(f) = asm.push(b) {
                        emit_kline(f, &out);
                    }
                }
            }
            Either3::First(Ok(_)) => {}
            Either3::First(Err(_)) => asm.reset(),
            Either3::Second(req) => {
                asm.reset();
                // K 线是单线半双工，方向由 L9637D 芯片内部处理，
                // 不需要 MCU 拉方向脚，直接写就行。
                let ack = send_kline(&mut tx, &req).await;
                emit_ack(ack, &out);
            }
            Either3::Third(_) => {
                if let Some(f) = asm.flush() {
                    emit_kline(f, &out);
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

/// 发一帧 K 线。
///
/// 帧间需要**字节间延时**（KW1281 规范要求 5 个字节的间隔，
/// 否则 ECU 会当成一帧）。这里只做最小实现——整帧一次性写出，
/// 字节间隔交给上位机按协议自己切帧。
async fn send_kline(tx: &mut BufferedUartTx<'static>, req: &FrameTx) -> link::Ack {
    let n = (req.len as usize).min(UART_TX_MAX);
    if n == 0 {
        return link::Ack::new(link::cmd::TX_KLINE, link::ack::BAD_ARG, 0);
    }

    use embedded_io_async::Write;
    let w = tx.write_all(&req.data[..n]).await;
    if w.is_ok() {
        let _ = tx.flush().await;
    }

    if w.is_ok() {
        link::Ack::new(link::cmd::TX_KLINE, link::ack::OK, n as u16)
    } else {
        link::Ack::new(link::cmd::TX_KLINE, link::ack::BUSY, 0)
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
/// 3 通道 × 每通道 2 次转换 × 约 20 µs ≈ 0.12 ms，
/// 采样本身是"卡一下"，默认 200 ms 周期下占比不到 0.1%，可以忽略。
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