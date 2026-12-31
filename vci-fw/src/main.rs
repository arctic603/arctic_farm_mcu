//! Arctic603 **V1.4** 采集板固件入口。
//!
//! ## 板子上的角色分工
//!
//! ```text
//!  车辆总线                STM32F105RCT6              ESP32-C3-WROOM-02U
//!  ┌──────────┐          ┌───────────────┐          ┌──────────────┐
//!  │ J1939    │──CAN1───►│               │──USART2──►│ WiFi / BLE   │──► 上位机
//!  │ CANEX    │──CAN2───►│   本固件       │  921600   │              │
//!  │ K 线     │◄─UART4──►│  · 收发        │          └──────────────┘
//!  │ 3 路 ADC │─────────►│  · 打包 SLIP   │
//!  └──────────┘          │  · 响应命令    │
//!                        └───────────────┘
//! ```
//!
//! V1.4 已经**没有 J1708**（U4 收发器取消，PB10/PB11/PC4 全悬空），
//! ADC 也从 10 路缩到 3 路（电池电压 + 两路表笔）。K 线的 U5（L9637D）
//! 当前是 DNP，代码保留但没有物理通路。
//!
//! ESP32-C3 **不是主 MCU**，它只是个无线从机：本固件把数据打包成 SLIP 丢给它，
//! 它负责发到 WiFi / BLE。所以协议解析全在 STM32 上做，ESP32 那边越笨越好
//! （改协议不用重新烧无线固件）。
//!
//! ## 任务划分
//!
//! | 任务 | 职责 | 阻塞点 |
//! |------|------|--------|
//! | `can1_task` | CAN1（J1939）收发 | `select3(读帧 / 改速率 / 待发帧)` |
//! | `can2_task` | CAN2（CANEX）收发 | 同上 |
//! | `kline_task` | K 线收发 | `select3(读字节 / 待发帧 / 空闲超时)` |
//! | `adc_task` | 3 路模拟量 | 定时器 |
//! | `uplink_task` | 打包 + 发 USART2 | 通道 / 发送缓冲 |
//! | `cmd_task` | 解命令 | `rx.read()` |
//! | `housekeeping_task` | 灯 / 心跳 | 50 ms 定时 |
//!
//! 所有采集任务只往 `BUS_CHAN` 塞，唯一的消费者是 `uplink_task`。
//! 通道满就丢帧并计数，**不阻塞**——CAN 的接收 FIFO 只有 3 个邮箱，
//! 采集任务一阻塞就是实打实的丢帧。

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_stm32::can::{filter::Mask32, Fifo};
use embassy_stm32::gpio::{Input, Output};
use embassy_time::{Duration, Instant, Timer};
use panic_halt as _;

mod adc;
mod board;
mod bus;
mod uplink;

use bus::STATS;

/// 滤波器组数。
///
/// F105 的 bxCAN1 一共 28 个滤波组，`set_split(14)` 把前 14 个给 CAN1、
/// 后 14 个给 CAN2。CAN2 是 **slave 实例**（`NUM_FILTER_BANKS: 0`），
/// 它的滤波器必须通过 CAN1 的 `slave_filters()` 配——
/// 直接对 CAN2 调 `modify_filters()` 是改不到寄存器的。
const CAN1_BANKS: u8 = 14;

/// 主函数。
///
/// 执行器平台由 `embassy-executor` 提供（Cargo.toml 里开了
/// `platform-cortex-m` + `executor-thread`），所以这里**不传任何参数**：
/// `#[embassy_executor::main]` 在 cortex-m 上的默认展开就是
/// ```ignore
/// let mut executor = ::embassy_executor::Executor::new();
/// executor.run(|spawner| spawner.spawn(__embassy_main(spawner).unwrap()))
/// ```
/// 即默认 executor = `::embassy_executor::Executor`、
/// 默认 entry = `cortex_m_rt::entry`。
///
/// 老写法 `#[embassy_executor::main(executor = "embassy_stm32::executor::Executor", entry = "cortex_m_rt::entry")]`
/// 是 embassy-stm32 自带 executor 时代的产物，现在两个参数都不能要：
/// `embassy_stm32::executor` 模块在 F1 上根本编不出来（见 Cargo.toml 注释）。
///
/// ## ⚠️ 每个 spawn 后面都必须 `.unwrap()`
///
/// embassy-executor 0.10 换了分工（宏在 embassy-executor-macros 0.8）：
///
/// - `#[task]` 生成的函数返回 `Result<SpawnToken<impl Sized>, SpawnError>`
///   （`macros/task.rs:251`）——任务池满时是 `Err(Busy)`；
/// - `Spawner::spawn()` 收 `SpawnToken<S>`，**返回 `()`**（`spawner.rs:162`），
///   不再是 `Result`。
///
/// 所以顺序必须是「先 `unwrap` 出 token，再交给 spawn」。宏自己的 `#[main]`
/// 展开就是这么写的（`macros/main.rs:192-194`）：
///
/// ```ignore
/// let main_task = __embassy_main(spawner).unwrap();
/// spawner.spawn(main_task);
/// ```
///
/// 少写 `.unwrap()` 直接 E0308（期望 `SpawnToken<S>`，实际是 `Result<...>`）。
/// 反过来更不能写 `let _ = task();` —— `SpawnToken` 的 `Drop` 里是
/// `panic!`（`spawner.rs:51-56`），"拿到 token 却没 spawn" 会把板子直接炸掉。
/// 7 个任务都只 spawn 一次，`pool_size` 默认 1 够用，`unwrap()` 不会真失败。
#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = board::init();
    let mut b = board::take(p);

    // ---- 开机跑马灯（自检） ----
    //
    // 放在 CAN 滤波器、CAN enable 和所有任务 spawn 之前：
    // 保证一上电就先跑灯；哪怕 CAN 总线没接导致 enable 等不到空闲位，
    // 跑马灯也已经跑完了。跑完把 4 个 LED 句柄交还给 housekeeping_task。
    startup_marquee(&mut b.led_pwr, &mut b.led_can1, &mut b.led_can2, &mut b.led_bt).await;

    // ---- CAN 滤波器 ----
    //
    // 先配滤波器再 `enable()`：滤波器只能在初始化模式下改，
    // `modify_filters()` 内部会进 FINIT，Drop 时退出。
    {
        let mut f = b.can1.modify_filters();
        f.set_split(CAN1_BANKS);
        // CAN1：全部收，进 FIFO0
        f.enable_bank(0, Fifo::Fifo0, Mask32::accept_all());
        // CAN2（slave）：同样全部收，进 FIFO1
        f.slave_filters()
            .enable_bank(0, Fifo::Fifo1, Mask32::accept_all());
    }

    // `enable()` 会等 11 个连续隐性位（总线空闲）。
    // 总线没接也能过——隐性位就是空闲电平。
    b.can1.enable().await;
    b.can2.enable().await;

    // ---- 模拟量 ----
    let adc = adc::Adc1::new(b.adc);

    // ---- 串口拆半 ----
    //
    // `BufferedUart::split` 把驱动拆成发送半边和接收半边，
    // 这样 `uplink_task` 和 `cmd_task` 可以各拿一半，不用互相等锁。
    //
    // 两个半边各自 `drop` 时只会 deinit 自己那块缓冲，
    // 只有**两个都 drop** 才会关 USART 时钟（embassy 内部用引用计数），
    // 所以哪怕只收不发，接收半边也照常工作。
    let (esp_tx, esp_rx) = b.esp.split();
    let (kline_tx, kline_rx) = b.kline.split();

    // ---- 采集任务 ----
    //
    // 每条总线一个任务，**收发都在同一个任务里**：
    // `select3` 分别是「总线上来数据 / 上位机要改配置 / 上位机要发东西」。
    // 放在一个任务里是因为发送必须独占外设——CAN 的发送邮箱、
    // UART 的发送缓冲，两个任务同时摸会互相踩。
    //
    // CAN1/CAN2 的发送队列在参数里（一个任务一个队列，不会有路由问题）；
    // K 线的发送队列在任务内部取 `static` 的 `receiver()`。
    //
    // 每个 spawn 都带 `.unwrap()`，理由见 [`main`] 的文档注释。
    spawner.spawn(
        bus::can1_task(
            b.can1,
            bus::CAN1_CFG.receiver(),
            bus::CAN1_TX.receiver(),
        )
        .unwrap(),
    );
    spawner.spawn(
        bus::can2_task(
            b.can2,
            bus::CAN2_CFG.receiver(),
            bus::CAN2_TX.receiver(),
        )
        .unwrap(),
    );
    spawner.spawn(bus::kline_task(kline_rx, kline_tx).unwrap());
    spawner.spawn(bus::adc_task(adc).unwrap());

    // ---- 链路任务 ----
    spawner.spawn(
        uplink::uplink_task(
            esp_tx,
            bus::BUS_CHAN.receiver(),
            uplink::STATUS_REQ.receiver(),
        )
        .unwrap(),
    );
    spawner.spawn(uplink::cmd_task(esp_rx).unwrap());

    // ---- 灯 ----
    spawner.spawn(
        housekeeping_task(b.led_pwr, b.led_can1, b.led_can2, b.led_bt, b.esp_ready).unwrap(),
    );
}

/// 按位掩码设置 4 颗指示灯（低电平点亮，故 mask 对应位为 1 时拉低引脚）。
///
/// 位序：`bit0 = LED_PWR(PB4)`、`bit1 = LED_CAN1(PB5)`、`bit2 = LED_CAN2(PB6)`、`bit3 = LED_BT(PB7)`。
fn leds_mask(leds: &mut [&mut Output<'static>; 4], mask: u8) {
    for (i, led) in leds.iter_mut().enumerate() {
        if (mask >> i) & 1 != 0 {
            led.set_low();
        } else {
            led.set_high();
        }
    }
}

/// 开机跑马灯，总时长约 2.76 秒，纯延时非任务、不占用后台资源：
///
/// 1. 单向流水 3 圈：PWR → CAN1 → CAN2 → BT，每步 100 ms（1.2 s）；
/// 2. 往返追光 2 趟：折返序列两端不停顿，每步 80 ms（0.96 s）；
/// 3. 四灯齐闪 3 次：全亮 100 ms / 全灭 100 ms（0.6 s）。
///
/// 结束后四灯全灭返回，由 `housekeeping_task` 接管进入正常运行灯效。
async fn startup_marquee(
    led_pwr: &mut Output<'static>,
    led_can1: &mut Output<'static>,
    led_can2: &mut Output<'static>,
    led_bt: &mut Output<'static>,
) {
    let mut leds = [led_pwr, led_can1, led_can2, led_bt];

    // 1) 单向流水 3 圈
    for _ in 0..3 {
        for i in 0..4u8 {
            leds_mask(&mut leds, 1u8 << i);
            Timer::after_millis(100).await;
        }
    }

    // 2) 往返追光 2 趟（2,1,0,1,2,3 避免端点重复停留）
    const PINGPONG: [u8; 6] = [2, 1, 0, 1, 2, 3];
    for _ in 0..2 {
        for &idx in PINGPONG.iter() {
            leds_mask(&mut leds, 1u8 << idx);
            Timer::after_millis(80).await;
        }
    }

    // 3) 四灯齐闪 3 次收尾，最后停在全灭
    for _ in 0..3 {
        leds_mask(&mut leds, 0x0F);
        Timer::after_millis(100).await;
        leds_mask(&mut leds, 0x00);
        Timer::after_millis(100).await;
    }
}

/// 指示灯与无线状态。
///
/// 灯全部**低电平点亮**（LED 阴极接 MCU），所以 `set_low()` = 亮。
///
/// 行为（开机先执行 [`startup_marquee`]，约 2.76 秒后才进入本任务）：
/// - `LED_PWR`：常亮（上电后的前 ~2.8 s 先跑开机跑马灯）；
/// - `LED_CAN1/2`：有帧时亮，80 ms 内没新帧就灭（肉眼能看到"在闪"）；
/// - `LED_BT`：ESP32 就绪时 1 Hz 心跳，未就绪时灭。
///
/// V1.4 上没有按键（PC5 悬空），原来"按住暂停上行"的行为已删除。
#[embassy_executor::task]
async fn housekeeping_task(
    mut led_pwr: Output<'static>,
    mut led_can1: Output<'static>,
    mut led_can2: Output<'static>,
    mut led_bt: Output<'static>,
    esp_ready: Input<'static>,
) {
    use core::sync::atomic::Ordering;

    // 活动灯的点亮截止时间
    let mut on1_until = Instant::now();
    let mut on2_until = Instant::now();
    let mut prev1 = 0u32;
    let mut prev2 = 0u32;

    loop {
        let now = Instant::now();

        // 电源灯常亮
        led_pwr.set_low();

        // CAN1 活动指示
        let c1 = STATS.can1_rx.load(Ordering::Relaxed);
        if c1 != prev1 {
            prev1 = c1;
            on1_until = now + Duration::from_millis(80);
        }
        if now < on1_until {
            led_can1.set_low();
        } else {
            led_can1.set_high();
        }

        // CAN2 活动指示
        let c2 = STATS.can2_rx.load(Ordering::Relaxed);
        if c2 != prev2 {
            prev2 = c2;
            on2_until = now + Duration::from_millis(80);
        }
        if now < on2_until {
            led_can2.set_low();
        } else {
            led_can2.set_high();
        }

        // 无线灯：ESP32 就绪 → 1 Hz 心跳；未就绪 → 灭
        if esp_ready.is_high() {
            let secs = now.as_micros() / 1_000_000;
            if secs % 2 == 0 {
                led_bt.set_low();
            } else {
                led_bt.set_high();
            }
        } else {
            led_bt.set_high();
        }

        Timer::after_millis(50).await;
    }
}