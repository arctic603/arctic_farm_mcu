//! 板级初始化：时钟、GPIO、CAN1/CAN2、USART2/3/UART4、ADC 引脚。
//!
//! 引脚全部来自 `docs/PROTOCOLS.md` §4（从 KiCad 网表导出），
//! 这里不再重复抄表，只写"哪个外设用哪个脚"。
//!
//! ## V1.3 相对 V1.2 的变化（影响固件的部分）
//!
//! - 新增 `J6` 三针调试口（+3V3 / NRST / BOOT0）+ `SW2` 复位键，
//!   `BOOT0` 从硬接 GND 改成 10k 下拉 + 跳线，`NRST` 补了 10k 上拉和 100nF。
//!   → 对固件无影响，但**可以正常用 probe-rs 调试了**。
//! - `PA9` 新增 `USB_VBUS` 分压检测（R39/R40 → `U1.42`）。
//!   → 本固件**不使用**这个脚：PA9 在 F105 上是 USART1_TX，
//!     而 USB 走的是 PA11/PA12（DM/DP）。这个检测是给 ROM bootloader
//!     的 DFU 用的（AN2606 要求 F105 进 DFU 前必须检测到 VBUS 高电平），
//!     属于硬件设计约束，不是运行期功能。
//! - `F1` 换成 1.5 A/72 V 一次性保险丝，`C19` 换成 1 nF/250 V。
//!   → 对固件无影响。
//!
//! ## 关于 CAN 重映射
//!
//! `Can::new()` 内部会调用 `set_as_af!`，在 F1 上展开成
//! `pin.set_as_af(af_type)` + `pin.afio_remap()`。后者由 metapac
//! 按 `AFIO_MAPR` 的 remap 值生成，所以**不需要手写 AFIO 寄存器**。
//!
//! 已核对 `stm32-metapac 21.0.0` 的 `stm32f105rc/metadata.rs`：
//!
//! | 外设 | 引脚 | AFIO_MAPR 字段 | 写入值 |
//! |------|------|----------------|--------|
//! | CAN1 | PA11/PA12 | CAN1_REMAP (13:14) | 0 |
//! | CAN1 | **PB8/PB9** | CAN1_REMAP | **2** |
//! | CAN1 | PD0/PD1 | CAN1_REMAP | 3 |
//! | CAN2 | **PB12/PB13** | CAN2_REMAP (22) | 0 |
//! | CAN2 | PB5/PB6 | CAN2_REMAP | 1 |
//!
//! 注意 CAN1_REMAP=1 是保留值，PB8/PB9 用的是 2，
//! 跟很多老资料上写的"01 = PB8/PB9"不一样，别照抄。
//!
//! 另：CAN2 的 remap 位**不在 MAPR2**，而在 MAPR bit22。
//! 这块板 CAN2 走 PB12/PB13，正好是默认值，所以不重映射。

use embassy_stm32::bind_interrupts;
use embassy_stm32::can::{self, Can};
use embassy_stm32::gpio::{Flex, Input, Level, Output, Pin, Pull, Speed};
use embassy_stm32::peripherals;
use embassy_stm32::rcc::{
    AHBPrescaler, APBPrescaler, Hse, HseMode, Pll, PllMul, PllPreDiv, PllSource, Sysclk,
};
use embassy_stm32::time::Hertz;
use embassy_stm32::usart::{self, BufferedUart, Config as UsartConfig};
use embassy_stm32::{Config, Peri};

/// 系统时钟 72 MHz。
pub const SYSCLK_HZ: u32 = 72_000_000;
/// HSE 晶振 8 MHz（板上有 8M 无源晶振）。
pub const HSE_HZ: u32 = 8_000_000;
/// USART2（ESP32 链路）波特率。
pub const ESP_BAUD: u32 = 921_600;
/// J1708 波特率。
pub const J1708_BAUD: u32 = 9_600;
/// K 线默认波特率。
pub const KLINE_BAUD: u32 = 9_600;

/// 所有中断绑定。
///
/// 说明：
/// - `TIM2` 是 embassy-time 的时间驱动。F1 上 TIM2 的 UP（更新）和 CC（捕获/比较）
///   **共用同一个中断向量**，所以一条 `TIM2 => a, b;` 把两个 handler 都挂上去。
///   少挂一个的后果是 `gp16.rs` 里 `unpend() + enable()` 的那个没实现，
///   链接期直接报 `TIM2` 未定义。
/// - `USARTx => usart::BufferedInterruptHandler<...>`：0.6 里 buffered 版叫
///   `BufferedInterruptHandler`，`usart::InterruptHandler` 是给 DMA 版留的。
/// - CAN1 的向量名是 **`CAN1_TX` / `CAN1_RX0`**，不是 F103 那种
///   `USB_HP_CAN1_TX` / `USB_LP_CAN1_RX0`。F105 属于 Connectivity Line，
///   USB OTG FS 有自己独立的 `OTG_FS` / `OTG_FS_WKUP` 向量（67 / 42），
///   跟 CAN1 的 19 / 20 不冲突。已核对 `stm32-metapac 21.0.0`
///   的 `stm32f105rc/pac.rs` 与 `metadata_0119.rs`（signal→interrupt 映射）。
bind_interrupts!(pub struct Irqs {
    TIM2 => embassy_stm32::timer::UpdateInterruptHandler<peripherals::TIM2>,
        embassy_stm32::timer::CaptureCompareInterruptHandler<peripherals::TIM2>;
    CAN1_TX => can::TxInterruptHandler<peripherals::CAN1>;
    CAN1_RX0 => can::Rx0InterruptHandler<peripherals::CAN1>;
    CAN1_RX1 => can::Rx1InterruptHandler<peripherals::CAN1>;
    CAN1_SCE => can::SceInterruptHandler<peripherals::CAN1>;
    CAN2_TX => can::TxInterruptHandler<peripherals::CAN2>;
    CAN2_RX0 => can::Rx0InterruptHandler<peripherals::CAN2>;
    CAN2_RX1 => can::Rx1InterruptHandler<peripherals::CAN2>;
    CAN2_SCE => can::SceInterruptHandler<peripherals::CAN2>;
    USART2 => usart::BufferedInterruptHandler<peripherals::USART2>;
    USART3 => usart::BufferedInterruptHandler<peripherals::USART3>;
    UART4 => usart::BufferedInterruptHandler<peripherals::UART4>;
});

/// USART2 发送缓冲区。
///
/// 上行帧最坏 1 KB 左右（SLIP 转义后），256 字节够用——
/// `BufferedUart` 的 `write()` 会在缓冲区满时等中断排空，不会丢数据。
static mut USART2_TX: [u8; 256] = [0; 256];
/// USART2 接收缓冲区。
static mut USART2_RX: [u8; 256] = [0; 256];
/// USART3（J1708）发送缓冲区。
static mut USART3_TX: [u8; 64] = [0; 64];
/// USART3（J1708）接收缓冲区。
///
/// J1708 最长 21 字节，64 足够放下两帧；`eager_reads = Some(1)`
/// 保证每字节都能单独取出来量帧间隔。
static mut USART3_RX: [u8; 64] = [0; 64];
/// UART4（K 线）发送缓冲区。
static mut UART4_TX: [u8; 64] = [0; 64];
/// UART4（K 线）接收缓冲区。
static mut UART4_RX: [u8; 128] = [0; 128];

/// 板上外设句柄。
///
/// 拆成这个结构体而不是让 `main` 里堆 20 个局部变量，
/// 是因为后面要按总线分给不同任务，所有权得一次性理清楚。
pub struct Board {
    /// CAN1（J1939 / ISO15765-4，PB8/PB9）。
    pub can1: Can<'static>,
    /// CAN2（CANEX，PB12/PB13）。
    pub can2: Can<'static>,
    /// USART2 ↔ ESP32-C3。
    pub esp: BufferedUart<'static>,
    /// USART3 ↔ J1708 收发器。
    pub j1708: BufferedUart<'static>,
    /// UART4 ↔ K 线收发器。
    pub kline: BufferedUart<'static>,
    /// J1708 收发方向控制（PC4，高 = 发送）。
    pub j1708_de: Output<'static>,
    /// 电源指示灯（PB4，低电平点亮）。
    pub led_pwr: Output<'static>,
    /// CAN1 活动灯（PB5，低电平点亮）。
    pub led_can1: Output<'static>,
    /// CAN2 活动灯（PB6，低电平点亮）。
    pub led_can2: Output<'static>,
    /// 无线状态灯（PB7，低电平点亮）。
    pub led_bt: Output<'static>,
    /// 教学按键（PC5，按下为低）。
    pub key: Input<'static>,
    /// ESP32 就绪握手（PB14）。
    pub esp_ready: Input<'static>,
    /// ADC1。
    pub adc: Peri<'static, peripherals::ADC1>,
}

/// 初始化时钟并取外设。
///
/// 8 MHz HSE → PLL ×9 → 72 MHz；APB1 = 36 MHz，APB2 = 72 MHz。
/// ADC 预分频由 embassy 默认设成 /6（12 MHz），符合 F1 的 14 MHz 上限。
pub fn init() -> embassy_stm32::Peripherals {
    let mut config = Config::default();
    config.rcc.hse = Some(Hse {
        freq: Hertz(HSE_HZ),
        mode: HseMode::Oscillator,
    });
    config.rcc.pll = Some(Pll {
        src: PllSource::HSE,
        prediv: PllPreDiv::DIV1,
        mul: PllMul::MUL9,
    });
    config.rcc.sys = Sysclk::PLL1_P;
    config.rcc.ahb_pre = AHBPrescaler::DIV1;
    config.rcc.apb1_pre = APBPrescaler::DIV2;
    config.rcc.apb2_pre = APBPrescaler::DIV1;

    embassy_stm32::init(config)
}

/// 把一个引脚切成模拟输入（ADC 用）。
///
/// embassy-stm32 0.6 **没有**公开的 `Analog` 引脚类型，只能用 `Flex` 做一次
/// "建 → 设模拟 → drop"。`Flex` 的 `Drop` 会调 `set_as_disconnected()`，
/// 在 gpio_v1 上它写的就是模拟模式（CNF=11 / MODE=00），
/// 所以 drop 完状态正好是我们要的。
///
/// 为什么必须显式切：复位后所有脚都是"浮空输入"，数字输入的施密特触发器
/// 仍然上电。ADC 分压网络的内阻有 25 kΩ（100k 串 33k 的并联值），
/// 输入级的漏电流会在上面产生可见误差，而且容易拾取干扰。
fn set_analog(pin: Peri<'static, impl Pin>) {
    let mut f = Flex::new(pin);
    f.set_as_analog();
}

/// 把外设组装成 [`Board`]。
///
/// CAN 的波特率在 `Can::new` 之后单独设（`modify_config` 的 Drop 才生效），
/// 这里先设默认值：CAN1 = 250k，CAN2 = 250k（CANEX 待定，见 PROTOCOLS §2）。
pub fn take(p: embassy_stm32::Peripherals) -> Board {
    // ---- 指示与按键 ----
    let led_pwr = Output::new(p.PB4, Level::High, Speed::Low);
    let led_can1 = Output::new(p.PB5, Level::High, Speed::Low);
    let led_can2 = Output::new(p.PB6, Level::High, Speed::Low);
    let led_bt = Output::new(p.PB7, Level::High, Speed::Low);
    let key = Input::new(p.PC5, Pull::Up);
    let esp_ready = Input::new(p.PB14, Pull::Down);
    let j1708_de = Output::new(p.PC4, Level::Low, Speed::Low);

    // ---- ADC 输入引脚全部切模拟模式 ----
    //
    // 顺序对应 `vci_core::adc::CHANNELS`，改了这里就得同步改那张表。
    set_analog(p.PA0); // ADC_VBAT   IN0   100k+10k  → 36.3 V
    set_analog(p.PA4); // ADC_CANH   IN4   100k+33k  → 13.3 V
    set_analog(p.PA5); // ADC_CANL   IN5   100k+33k  → 13.3 V
    set_analog(p.PA6); // ADC_J1708P IN6   100k+33k  → 13.3 V
    set_analog(p.PA7); // ADC_J1708N IN7   100k+33k  → 13.3 V
    set_analog(p.PB0); // ADC_CEXH   IN8   100k+33k  → 13.3 V
    set_analog(p.PB1); // ADC_CEXL   IN9   100k+33k  → 13.3 V
    set_analog(p.PC0); // PROBE_CH1  IN10  直通      → 3.3 V
    set_analog(p.PC1); // PROBE_CH2  IN11  直通      → 3.3 V
    set_analog(p.PC2); // ADC_KLINE  IN12  100k+10k  → 36.3 V

    // ---- CAN1（PB8/PB9，自动重映射） ----
    let mut can1 = Can::new(p.CAN1, p.PB8, p.PB9, Irqs);
    can1.modify_config()
        .set_bitrate(250_000)
        .set_loopback(false)
        .set_silent(false);

    // ---- CAN2（PB12/PB13，默认引脚，无重映射） ----
    let mut can2 = Can::new(p.CAN2, p.PB12, p.PB13, Irqs);
    can2.modify_config()
        .set_bitrate(250_000)
        .set_loopback(false)
        .set_silent(false);

    // ---- USART2 ↔ ESP32 ----
    // 引脚顺序是 (rx, tx)：PA3 是 RX，PA2 是 TX。
    //
    // ⚠️ `usart::Config` 是 `#[non_exhaustive]`（`src/usart/mod.rs:196`），
    // 外部 crate **不能**用结构体字面量构造，`..Default::default()` 这种
    // functional-update 写法同样会被 E0639 拦下。
    // 只能先 `default()` 再逐字段赋值。
    let mut esp_cfg = UsartConfig::default();
    esp_cfg.baudrate = ESP_BAUD;
    // SAFETY: 这些 static mut 只在初始化时取一次可变引用，
    // 之后所有权随 BufferedUart 走，不会再被别处访问。
    let esp = unsafe {
        BufferedUart::new(
            p.USART2,
            p.PA3,
            p.PA2,
            &mut USART2_TX,
            &mut USART2_RX,
            Irqs,
            esp_cfg,
        )
    }
    .unwrap();

    // ---- USART3 ↔ J1708 ----
    // eager_reads = Some(1)：每个字节到达就唤醒一次，
    // 这样 `read()` 返回的时刻能用来估算帧间隔。
    let mut j1708_cfg = UsartConfig::default();
    j1708_cfg.baudrate = J1708_BAUD;
    j1708_cfg.eager_reads = Some(1);
    let j1708 = unsafe {
        BufferedUart::new(
            p.USART3,
            p.PB11,
            p.PB10,
            &mut USART3_TX,
            &mut USART3_RX,
            Irqs,
            j1708_cfg,
        )
    }
    .unwrap();

    // ---- UART4 ↔ K 线 ----
    let mut kline_cfg = UsartConfig::default();
    kline_cfg.baudrate = KLINE_BAUD;
    kline_cfg.eager_reads = Some(1);
    let kline = unsafe {
        BufferedUart::new(
            p.UART4,
            p.PC11,
            p.PC10,
            &mut UART4_TX,
            &mut UART4_RX,
            Irqs,
            kline_cfg,
        )
    }
    .unwrap();

    Board {
        can1,
        can2,
        esp,
        j1708,
        kline,
        j1708_de,
        led_pwr,
        led_can1,
        led_can2,
        led_bt,
        key,
        esp_ready,
        adc: p.ADC1,
    }
}