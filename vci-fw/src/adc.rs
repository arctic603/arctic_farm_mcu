//! ADC1 驱动（裸 PAC 寄存器轮询）。
//!
//! 为什么不用 `embassy_stm32::adc`：
//! 0.6 版 F1 的 `Adc::read()` 走 `poll_fn` + `EOCIE`，但 `Adc::new()`
//! 并不绑定 ADC 中断（签名里连 `_irq` 都没有）。没有中断就没有唤醒源，
//! 任务只能靠别的任务唤醒才能被重新 poll —— 一旦系统空闲就会卡死在
//! 采样点上。这里改成"启动转换 + 忙等 EOC"，行为确定，且 10 Hz 轮询
//! 根本不需要异步。
//!
//! 寄存器用法参照 RM0008 §12 与 embassy-stm32 `src/adc/f1.rs` 的
//! `read()`/`set_channel_sample_time()`，逐条对齐。

use vci_core::adc::{self, CHANNEL_COUNT};

use embassy_stm32::{pac, peripherals, Peri};

/// 单次转换的最大等待循环数。
///
/// ADC 时钟 = PCLK2 / 6 = 72 / 6 = 12 MHz。
/// 最坏情况（239.5 周期采样 + 12.5 周期转换）约 21 µs，
/// 在 72 MHz 下 2_000_000 次循环 ≈ 20 ms，足够兜底又不会真的卡死。
const EOC_TIMEOUT: u32 = 2_000_000;

/// ADC 驱动。
///
/// 只持有 `ADC1` 外设，不占引脚：引脚在 [`crate::board::take`] 里
/// 统一切成模拟输入（`set_analog`）。
///
/// 寄存器访问走 `pac::ADC1` 这个 ZST 常量。metapac 把每个外设都生成为
/// 一个 `Copy` 的常量值（跟 `pac::RCC`、`pac::FLASH` 一个用法），
/// 所以不需要从 `Peri` 里"取"寄存器块。
pub struct Adc1 {
    /// ADC1 的所有权。只用来"占住"，防止别处再取一次。
    _peri: Peri<'static, peripherals::ADC1>,
}

impl Adc1 {
    /// 使能 ADC1 时钟、复位、上电并做一次校准。
    ///
    /// 采样时间统一用 239.5 周期（12 MHz 下约 20 µs），
    /// 这是 10 Hz 轮询下精度和速度最平衡的选择。
    pub fn new(_peri: Peri<'static, peripherals::ADC1>) -> Self {
        // 时钟：ADC 挂在 APB2 上，ADCPRE 由 embassy 的 rcc 配置成 /6（12 MHz）。
        pac::RCC.apb2enr().modify(|w| w.set_adc1en(true));

        // 上电
        pac::ADC1.cr2().modify(|w| w.set_adon(true));
        // 上电后至少等 2 个 ADC 周期才能校准
        delay_cycles(200);

        // 复位校准
        pac::ADC1.cr2().modify(|w| w.set_rstcal(true));
        while pac::ADC1.cr2().read().rstcal() {}

        // 启动校准，等 CAL 位清零
        pac::ADC1.cr2().modify(|w| w.set_cal(true));
        while pac::ADC1.cr2().read().cal() {}

        // 单次转换模式（CONT=0），软件触发（EXTSEL=0b111 + SWSTART）
        pac::ADC1.cr1().modify(|w| {
            w.set_scan(false);
            w.set_discen(false);
            w.set_eocie(false);
        });
        //
        // ⚠️ 这里 `set_exttrig(false)`，而 embassy 的 `adc/f1.rs` 用的是
        // `set_exttrig(true)` —— **两者都对，别"顺手统一"**：
        //
        //   · EXTTRIG 只在 EXTSEL 选中的外部事件**真的到来时**才触发转换。
        //   · `EXTSEL = 0b111` 在 F1 上的含义是"软件启动"，
        //     ST 官方 SPL/HAL 的 `ADC_ExternalTrigConv_None` 就是
        //     `EXTSEL=111 | EXTTRIG=0`（0x000E0000）。
        //   · embassy 那边的 `true` 同样落在 111 上，只是把使能位也置了；
        //     因为 111 不映射到任何硬件事件，置与不置行为一致。
        //
        // 我们随后用 `set_swstart(true)` 启动转换，走的就是这条路。
        pac::ADC1.cr2().modify(|w| {
            w.set_cont(false);
            w.set_exttrig(false);
            w.set_extsel(7);
        });
        // 规则通道序列只有 1 个
        pac::ADC1.sqr1().modify(|w| w.set_l(0));

        // 所有通道统一 239.5 周期。
        //
        // SMPR2 管 CH0..CH9（10 个 3-bit 字段，索引 0..10），
        // SMPR1 管 CH10..CH17（8 个 3-bit 字段，索引 0..8）。
        // 已核对 `stm32-metapac 21.0.0` 的 `peripherals/adc_f1.rs`：
        // `Smpr2::set_smp` 里是 `assert!(n < 10)`、`Smpr1::set_smp` 里
        // 是 `assert!(n < 8)`，所以两个循环的初值都从 0 开始。
        pac::ADC1.smpr2().write(|w| {
            for ch in 0..10 {
                w.set_smp(ch, pac::adc::vals::SampleTime::CYCLES239_5);
            }
        });
        pac::ADC1.smpr1().write(|w| {
            for ch in 0..8 {
                w.set_smp(ch, pac::adc::vals::SampleTime::CYCLES239_5);
            }
        });

        Self { _peri }
    }

    /// 单次采样一个通道，返回 12 位原始码值。
    pub fn read_raw(&mut self, channel: u8) -> u16 {
        // 只改序列第 0 位，长度保持 1
        pac::ADC1.sqr3().modify(|w| w.set_sq(0, channel));

        // 启动转换
        pac::ADC1.cr2().modify(|w| w.set_swstart(true));

        // 等 EOC（读 DR 会自动清零）
        let mut guard = EOC_TIMEOUT;
        while !pac::ADC1.sr().read().eoc() {
            guard -= 1;
            if guard == 0 {
                // 超时：丢掉这次采样，返回 0 让上层当作无效值
                return 0;
            }
        }

        pac::ADC1.dr().read().0 as u16
    }

    /// 按 [`vci_core::adc::CHANNELS`] 的顺序采一轮，结果直接换算成毫伏。
    ///
    /// 每采一通道丢一个样本（第一次转换的采样保持电容还没充满），
    /// 这是 F1 ADC 的常见做法。
    pub fn sample_all_mv(&mut self) -> [u32; CHANNEL_COUNT] {
        let mut out = [0u32; CHANNEL_COUNT];
        for (i, def) in adc::CHANNELS.iter().enumerate() {
            // 丢一个样本
            let _ = self.read_raw(def.channel);
            let raw = self.read_raw(def.channel);
            out[i] = adc::raw_to_mv(raw, def, adc::VDDA_NOMINAL_MV);
        }
        out
    }
}

/// 粗略延时（按 CPU 周期数）。
fn delay_cycles(mut n: u32) {
    while n > 0 {
        // 一条 nop 约 1 周期，循环开销也算进去
        cortex_m::asm::nop();
        n -= 1;
    }
}