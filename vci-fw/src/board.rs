//! 板级初始化：时钟、GPIO、CAN1/CAN2、USART2/UART4、ADC 引脚。
//!
//! 引脚来自 Arctic603 **V1.4** 原理图网表（`hardware/` 下的 `Arctic603.kicad_sch`），
//! 这里不重复抄表，只写"哪个外设用哪个脚"。
//!
//! ## V1.4 相对 V1.3 的变化（影响固件的部分）
//!
//! - **J1708 整条通路取消**：U4 `SN65HVD1782` 不再贴装，OBD 的 J1.1/J1.8 标 NC，
//!   `PB10` / `PB11` / `PC4` 在原理图上全部 `unconnected`。
//!   → 固件**不再初始化 USART3**，也没有 `DE` 方向脚。
//! - **PC5 按键取消**：板上没有 SW1，PC5 悬空。
//!   → 固件不再读按键，"按住暂停上行"这个功能随之消失。
//! - **7 路总线电压分压取消**：`PA4`/`PA5`/`PA6`/`PA7`/`PB0`/`PB1`/`PC2` 全部
//!   `unconnected`，只剩 `PA0`（电池电压）+ `PC0`/`PC1`（两路表笔）有效。
//!   → 固件只把这 3 个脚切模拟输入，ADC 快照也只剩 3 路。
//! - `PA9` 的 `USB_VBUS` 分压检测保留，但本固件**不使用**这个脚：
//!   PA9 在 F105 上是 USART1_TX，而 USB 走 PA11/PA12（DM/DP）。
//!   这个检测是给 ROM bootloader 的 DFU 用的（AN2606 要求 F105 进 DFU 前
//!   必须检测到 VBUS 高电平），属于硬件设计约束，不是运行期功能。
//! - **K 线的 U5 `L9637D` 当前是 DNP（停售不贴）**，所以 UART4 虽然照常初始化，
//!   但板上没有物理收发器。固件保留这路代码，等 U5 有替代料再贴。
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
///
/// 这个值不参与任何计算，存在的意义是**给编译期断言当基准**：
/// 下面那条 `assert!` 把"HSE × PLL 倍频"和它钉在一起，
/// 以后改晶振或改倍频忘了同步，编译期就会报错，
/// 而不是烧进去之后发现所有波特率都偏了。
pub const SYSCLK_HZ: u32 = 72_000_000;
/// HSE 晶振 8 MHz（板上有 8M 无源晶振）。
pub const HSE_HZ: u32 = 8_000_000;
/// PLL 倍频系数（对应 [`PllMul::MUL9`]）。
pub const PLL_MUL: u32 = 9;
/// USART2（ESP32 链路）波特率。
pub const ESP_BAUD: u32 = 921_600;
/// K 线默认波特率。
///
/// ⚠️ V1.4 上 U5（L9637D）是 DNP，UART4 虽照常初始化但板上没有收发器，
/// 这个值目前只影响寄存器配置，没有物理信号出去。
pub const KLINE_BAUD: u32 = 9_600;

// 编译期校验：HSE 8 MHz × 9 = 72 MHz。
//
// 为什么用 `const _` 而不是普通 `const`：不需要起名字，也不会被 `dead_code`
// 警告。触发条件就是 [`init`] 里 `PllMul::MUL9` 和 [`HSE_HZ`] 任一处被改动。
const _: () = assert!(HSE_HZ * PLL_MUL == SYSCLK_HZ, "HSE × PLL 倍频 ≠ SYSCLK_HZ");

// 所有中断绑定。
//
// ⚠️ 这里**没有 TIM2，而且不能加**。`Cargo.toml` 里的 `time-driver-tim2`
// feature 会让 embassy-stm32 自己 `bind_interrupts!` 一个内部的 TIM2 handler；
// 用户代码再绑一次就是两个同名 handler，链接期报 duplicate symbol。
// 想把时间驱动换到 TIM3，改 feature（`time-driver-tim3`），不是改这张表。
//
// 说明：
// - `USARTx => usart::BufferedInterruptHandler<...>`：0.6 里 buffered 版叫
//   `BufferedInterruptHandler`，`usart::InterruptHandler` 是给 DMA 版留的。
// - CAN1 的向量名是 **`CAN1_TX` / `CAN1_RX0`**，不是 F103 那种
//   `USB_HP_CAN1_TX` / `USB_LP_CAN1_RX0`。F105 属于 Connectivity Line，
//   USB OTG FS 有自己独立的 `OTG_FS` / `OTG_FS_WKUP` 向量（67 / 42），
//   跟 CAN1 的 19 / 20 不冲突。已核对 `stm32-metapac 21.0.0`
//   的 `stm32f105rc/pac.rs` 与 `metadata_0119.rs`（signal→interrupt 映射）。
bind_interrupts!(pub struct Irqs {
    CAN1_TX => can::TxInterruptHandler<peripherals::CAN1>;
    CAN1_RX0 => can::Rx0InterruptHandler<peripherals::CAN1>;
    CAN1_RX1 => can::Rx1InterruptHandler<peripherals::CAN1>;
    CAN1_SCE => can::SceInterruptHandler<peripherals::CAN1>;
    CAN2_TX => can::TxInterruptHandler<peripherals::CAN2>;
    CAN2_RX0 => can::Rx0InterruptHandler<peripherals::CAN2>;
    CAN2_RX1 => can::Rx1InterruptHandler<peripherals::CAN2>;
    CAN2_SCE => can::SceInterruptHandler<peripherals::CAN2>;
    USART2 => usart::BufferedInterruptHandler<peripherals::USART2>;
    // USART3 在 V1.4 上已无对应外设（J1708 通路取消），不再绑定。
    UART4 => usart::BufferedInterruptHandler<peripherals::UART4>;
});

/// USART2 发送缓冲区。
///
/// 上行帧最坏 1 KB 左右（SLIP 转义后），256 字节够用——
/// `BufferedUart` 的 `write()` 会在缓冲区满时等中断排空，不会丢数据。
static mut USART2_TX: [u8; 256] = [0; 256];
/// USART2 接收缓冲区。
static mut USART2_RX: [u8; 256] = [0; 256];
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
    /// UART4 ↔ K 线收发器（V1.4 上 U5 是 DNP，暂无物理通路）。
    pub kline: BufferedUart<'static>,
    /// 电源指示灯（PB4，低电平点亮）。
    pub led_pwr: Output<'static>,
    /// CAN1 活动灯（PB5，低电平点亮）。
    pub led_can1: Output<'static>,
    /// CAN2 活动灯（PB6，低电平点亮）。
    pub led_can2: Output<'static>,
    /// 无线状态灯（PB7，低电平点亮）。
    pub led_bt: Output<'static>,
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
    // LED_PWR 接在 PB4，而 F1 复位后 PB4 默认是 JTAG 的 NJTRST。
    // 设为 SwdOnly：关掉 JTAG（释放 PA15/PB3/PB4），保留 SWD（PA13/PA14 继续供 probe-rs/ST-Link 用）。
    // 后续 CAN 重映射写 AFIO_MAPR 时用的是 SWJ_CFG::NO_OP（保持原值），不会把这里的设置冲掉。
    config.swj = embassy_stm32::gpio::SwjCfg::SwdOnly;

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
/// 仍然上电。ADC 分压网络的内阻有 9.1 kΩ（100k 并 10k），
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
    // ---- 指示灯与 ESP32 握手 ----
    let led_pwr = Output::new(p.PB4, Level::High, Speed::Low);
    let led_can1 = Output::new(p.PB5, Level::High, Speed::Low);
    let led_can2 = Output::new(p.PB6, Level::High, Speed::Low);
    let led_bt = Output::new(p.PB7, Level::High, Speed::Low);
    let esp_ready = Input::new(p.PB14, Pull::Down);

    // ---- ADC 输入引脚切模拟模式 ----
    //
    // ⚠️ 这里的**先后顺序无所谓**（每路都是独立的"建 Flex → 设模拟 → drop"），
    // 真正必须对得上的是**引脚 ↔ ADC 通道号**的映射，它写在
    // `vci_core::adc::CHANNELS` 里。每行行尾注的 `IN<n>` 就是那个通道号。
    //
    // V1.4 只保留 3 路：电池电压 + 两路表笔。其余 7 个脚（PA4/PA5/PA6/PA7/
    // PB0/PB1/PC2）在原理图上是 unconnected，**不要**再把它们切模拟输入——
    // 悬空引脚的读数只是随机噪声，上报上去只会误导上位机。
    set_analog(p.PA0); // ADC_VBAT  IN0   100k+10k  → 36.3 V
    set_analog(p.PC0); // PROBE_CH1 IN10  直通      → 3.3 V
    set_analog(p.PC1); // PROBE_CH2 IN11  直通      → 3.3 V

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
    // SAFETY: 这两个串口都只在 `take()` 里取一次缓冲区的可变引用，
    // 之后 `&'static mut [u8]` 的所有权随 `BufferedUart` 走，
    // 不会再有任何其他代码路径碰这些 static mut。
    //
    // 写法上用 `&mut *addr_of_mut!(X)` 而不是 `&mut X`：
    // 后者会触发 `static_mut_refs` lint（rustc 1.82 起对 `static mut`
    // 取引用告警）。`addr_of_mut!` 拿裸指针再解引用，语义完全一样，
    // 但不产生这个警告。两处不是功能差异，纯粹是降噪。
    let esp = unsafe {
        BufferedUart::new(
            p.USART2,
            p.PA3,
            p.PA2,
            &mut *core::ptr::addr_of_mut!(USART2_TX),
            &mut *core::ptr::addr_of_mut!(USART2_RX),
            Irqs,
            esp_cfg,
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
            &mut *core::ptr::addr_of_mut!(UART4_TX),
            &mut *core::ptr::addr_of_mut!(UART4_RX),
            Irqs,
            kline_cfg,
        )
    }
    .unwrap();

    Board {
        can1,
        can2,
        esp,
        kline,
        led_pwr,
        led_can1,
        led_can2,
        led_bt,
        esp_ready,
        adc: p.ADC1,
    }
}