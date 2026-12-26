//! Arctic603 V1.3 采集板固件入口。
//!
//! ## 板子上的角色分工
//!
//! ```text
//!  车辆总线                STM32F105RCT6              ESP32-C3-WROOM-02U
//!  ┌──────────┐          ┌───────────────┐          ┌──────────────┐
//!  │ J1939    │──CAN1───►│               │──USART2──►│ WiFi / BLE   │──► 上位机
//!  │ CANEX    │──CAN2───►│   本固件       │  921600   │              │
//!  │ J1708    │──USART3─►│  · 采数        │          └──────────────┘
//!  │ K 线     │──UART4──►│  · 打包 SLIP   │
//!  │ 10 路 ADC│─────────►│  · 响应命令    │
//!  └──────────┘          └───────────────┘
//! ```
//!
//! ESP32-C3 **不是主 MCU**，它只是个无线从机：本固件把数据打包成 SLIP 丢给它，
//! 它负责发到 WiFi / BLE。所以协议解析全在 STM32 上做，ESP32 那边越笨越好
//! （改协议不用重新烧无线固件）。
//!
//! ## 任务划分
//!
//! | 任务 | 职责 | 阻塞点 |
//! |------|------|--------|
//! | `can1_task` | CAN1（J1939）收帧 | `can.read()` |
//! | `can2_task` | CAN2（CANEX）收帧 | `can.read()` |
//! | `j1708_task` | J1708 组帧 | `rx.read()` |
//! | `kline_task` | K 线组帧 | `rx.read()` |
//! | `adc_task` | 10 路模拟量 | 定时器 |
//! | `uplink_task` | 打包 + 发 USART2 | 通道 / 发送缓冲 |
//! | `cmd_task` | 解命令 | `rx.read()` |
//! | `housekeeping_task` | 灯 / 按键 / 心跳 | 50 ms 定时 |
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
#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = board::init();
    let mut b = board::take(p);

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
    let (j1708_tx, j1708_rx) = b.j1708.split();
    let (kline_tx, kline_rx) = b.kline.split();

    // ---- 采集任务 ----
    //
    // J1708 和 K 线的发送半边也交给各自的任务拿着（v1 只收不发）：
    // 一是保住 USART 时钟，二是后面加"发请求"功能时不用再改任务签名。
    spawner.spawn(bus::can1_task(b.can1, bus::CAN1_CFG.receiver()));
    spawner.spawn(bus::can2_task(b.can2, bus::CAN2_CFG.receiver()));
    spawner.spawn(bus::j1708_task(j1708_rx, j1708_tx, b.j1708_de));
    spawner.spawn(bus::kline_task(kline_rx, kline_tx));
    spawner.spawn(bus::adc_task(adc));

    // ---- 链路任务 ----
    spawner.spawn(uplink::uplink_task(
        esp_tx,
        bus::BUS_CHAN.receiver(),
        uplink::STATUS_REQ.receiver(),
    ));
    spawner.spawn(uplink::cmd_task(esp_rx));

    // ---- 灯与按键 ----
    spawner.spawn(housekeeping_task(
        b.led_pwr,
        b.led_can1,
        b.led_can2,
        b.led_bt,
        b.key,
        b.esp_ready,
    ));
}

/// 指示灯、按键、无线状态。
///
/// 灯全部**低电平点亮**（LED 阴极接 MCU），所以 `set_low()` = 亮。
///
/// 行为：
/// - `LED_PWR`：常亮，上电即亮；
/// - `LED_CAN1/2`：有帧时亮，80 ms 内没新帧就灭（肉眼能看到"在闪"）；
/// - `LED_BT`：ESP32 就绪时 1 Hz 心跳，未就绪时灭；
/// - 按键 PC5：按住 = 暂停上行（只丢数据，不停采集），状态写进 STATUS。
#[embassy_executor::task]
async fn housekeeping_task(
    mut led_pwr: Output<'static>,
    mut led_can1: Output<'static>,
    mut led_can2: Output<'static>,
    mut led_bt: Output<'static>,
    key: Input<'static>,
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

        // 按键：按下为低
        let pressed = !key.is_high();
        STATS.paused.store(pressed, Ordering::Relaxed);

        Timer::after_millis(50).await;
    }
}