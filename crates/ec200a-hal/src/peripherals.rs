//! Typed ownership of EC200A-CNHA pins and peripheral tokens.
//!
//! `Peripherals::take()` hands out the single ownership set.  Individual
//! drivers consume a `Peri<'d, T>` token; moving both a UART/SPI token and its
//! associated pin tokens into a constructor makes conflicting simultaneous
//! uses unrepresentable.  `reborrow()` only shortens a token's lifetime and
//! does not create a second independently usable hardware owner.

use core::marker::PhantomData;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::gpio::PinId;

/// A zero-sized, lifetime-carrying ownership token.
pub struct Peri<'d, T> {
    pub(crate) value: T,
    _lifetime: PhantomData<&'d mut T>,
}

impl<'d, T: Copy> Peri<'d, T> {
    pub(crate) const fn new(value: T) -> Self {
        Self {
            value,
            _lifetime: PhantomData,
        }
    }

    /// Reborrow this owner for a shorter lifetime.  The original remains
    /// borrowed for the duration of the returned token, just like `&mut T`.
    pub fn reborrow(&mut self) -> Peri<'_, T> {
        Peri::new(self.value)
    }
}

mod sealed {
    pub trait Sealed {}
}

/// A physical GPIO pin with a valid entry in the EC200A-CNHA table.
pub trait Pin: sealed::Sealed + Copy + 'static {
    /// Index in the 30-entry pin/EXTI table.
    const INDEX: usize;
    /// QuecPython `GPIOx` number.
    const QPY: u8;
    /// Convert to the shared firmware pin descriptor.
    fn pin_id(self) -> PinId;
    /// Chip GPIO number expected by OSLO.
    fn chip_gpio(self) -> u8 {
        self.pin_id().chip()
    }
    /// Physical module pin number.
    fn physical_pin(self) -> u8 {
        self.pin_id().physical_pin()
    }
}

/// Type-erased pin owner.  The original pin token is consumed by `degrade`.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct AnyPin {
    id: PinId,
    index: u8,
}

impl AnyPin {
    pub const fn pin_id(self) -> PinId {
        self.id
    }
    pub const fn chip_gpio(self) -> u8 {
        self.id.chip()
    }
    pub const fn physical_pin(self) -> u8 {
        self.id.physical_pin()
    }
    pub const fn index(self) -> usize {
        self.index as usize
    }
}

impl<'d, T: Pin> Peri<'d, T> {
    /// Erase the pin's type while retaining the same ownership/lifetime.
    pub fn degrade(self) -> Peri<'d, AnyPin> {
        Peri::new(AnyPin {
            id: self.value.pin_id(),
            index: T::INDEX as u8,
        })
    }
}

impl<'d> Peri<'d, AnyPin> {
    pub(crate) fn pin_id(&self) -> PinId {
        self.value.id
    }
}

macro_rules! pins {
    ($($name:ident => ($q:literal, $idx:literal)),+ $(,)?) => {
        $(
            #[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
            pub struct $name;
            impl sealed::Sealed for $name {}
            impl Pin for $name {
                const INDEX: usize = $idx;
                const QPY: u8 = $q;
                fn pin_id(self) -> PinId { PinId::$name }
            }
        )+
    };
}

// Exactly the 30 valid entries of PinId::ALL.  GPIO34/chip16 and all 0x80
// invalid QuecPython entries intentionally have no token type.
pins! {
    Gpio1 => (1, 0), Gpio2 => (2, 1), Gpio3 => (3, 2), Gpio4 => (4, 3),
    Gpio5 => (5, 4), Gpio6 => (6, 5), Gpio7 => (7, 6), Gpio8 => (8, 7),
    Gpio9 => (9, 8), Gpio10 => (10, 9), Gpio11 => (11, 10), Gpio12 => (12, 11),
    Gpio13 => (13, 12), Gpio14 => (14, 13), Gpio15 => (15, 14),
    Gpio18 => (18, 15), Gpio19 => (19, 16), Gpio20 => (20, 17),
    Gpio22 => (22, 18), Gpio27 => (27, 19), Gpio28 => (28, 20),
    Gpio29 => (29, 21), Gpio30 => (30, 22), Gpio35 => (35, 23),
    Gpio36 => (36, 24), Gpio43 => (43, 25), Gpio44 => (44, 26),
    Gpio45 => (45, 27), Gpio46 => (46, 28), Gpio47 => (47, 29),
}

/// A UART token and the pins it must consume.
pub trait UartToken: sealed::Sealed + 'static {
    const PORT: u32;
    type Tx: Pin;
    type Rx: Pin;
}
#[derive(Copy, Clone, Default, Debug)]
pub struct Uart1;
#[derive(Copy, Clone, Default, Debug)]
pub struct Uart2;
impl sealed::Sealed for Uart1 {}
impl sealed::Sealed for Uart2 {}
impl UartToken for Uart1 {
    const PORT: u32 = 1;
    type Tx = Gpio44; // module pin 63
    type Rx = Gpio45; // module pin 66
}
impl UartToken for Uart2 {
    const PORT: u32 = 2;
    type Tx = Gpio14; // module pin 67
    type Rx = Gpio8; // module pin 68
}

/// An SPI token and its four consumed pins.
pub trait SpiToken: sealed::Sealed + 'static {
    const PORT: u32;
    type Clk: Pin;
    type Mosi: Pin;
    type Miso: Pin;
    type Cs: Pin;
}
#[derive(Copy, Clone, Default, Debug)]
pub struct Spi0;
#[derive(Copy, Clone, Default, Debug)]
pub struct Spi1;
impl sealed::Sealed for Spi0 {}
impl sealed::Sealed for Spi1 {}
impl SpiToken for Spi0 {
    const PORT: u32 = 0;
    type Clk = Gpio10; // 40
    type Mosi = Gpio12; // 38
    type Miso = Gpio13; // 39
    type Cs = Gpio11; // 37
}
impl SpiToken for Spi1 {
    const PORT: u32 = 2;
    type Clk = Gpio1; // 27
    type Mosi = Gpio4; // 25
    type Miso = Gpio3; // 24
    type Cs = Gpio2; // 26
}

/// Reserve the four PCM pads against SPI1 or simultaneous GPIO use. This
/// is a board-level ownership guard only. It never configures the mux,
/// starts audio, or guarantees that OSLO has released a previous function.
/// Dropping the guard ends a reborrow. Flush SPI before changing functions.
#[must_use = "keep the PCM reservation alive while the board uses these pads"]
pub struct PcmPins<'d>(PhantomData<&'d mut ()>);

impl<'d> PcmPins<'d> {
    /// Module pin order 24 (DIN), 25 (DOUT), 26 (SYNC), 27 (CLK).
    pub fn reserve(
        _din: Peri<'d, Gpio3>,
        _dout: Peri<'d, Gpio4>,
        _sync: Peri<'d, Gpio2>,
        _clk: Peri<'d, Gpio1>,
    ) -> Self {
        Self(PhantomData)
    }
}

// Keep the borrows live to the end of scope even for an unused guard.
impl Drop for PcmPins<'_> {
    fn drop(&mut self) {}
}

/// I2C0 token.  SCL (module pin 41) is dedicated and has no GPIO token;
/// SDA (module pin 42) is consumed as Gpio35.
#[derive(Copy, Clone, Default, Debug)]
pub struct I2c0;
impl sealed::Sealed for I2c0 {}
pub trait I2cToken: sealed::Sealed + 'static {
    const PORT: u32 = 0;
    type Sda: Pin;
}
impl I2cToken for I2c0 {
    type Sda = Gpio35;
}

/// USB CDC / REPL port 3 token.
#[derive(Copy, Clone, Default, Debug)]
pub struct Port3;
impl sealed::Sealed for Port3 {}
/// File-system owner token.
#[derive(Copy, Clone, Default, Debug)]
pub struct Fs;
impl sealed::Sealed for Fs {}
/// Power-management owner token.
#[derive(Copy, Clone, Default, Debug)]
pub struct Pm;
impl sealed::Sealed for Pm {}
/// Shared PMIC ADC for the two dedicated analog inputs.
#[derive(Copy, Clone, Debug)]
pub struct Adc;
/// System calendar clock.
#[derive(Copy, Clone, Debug)]
pub struct Rtc;
/// OSLO software task watchdog.
#[derive(Copy, Clone, Debug)]
pub struct Wdt;

/// The complete set of typed EC200A resources.
pub struct Peripherals {
    pub gpio1: Peri<'static, Gpio1>,
    pub gpio2: Peri<'static, Gpio2>,
    pub gpio3: Peri<'static, Gpio3>,
    pub gpio4: Peri<'static, Gpio4>,
    pub gpio5: Peri<'static, Gpio5>,
    pub gpio6: Peri<'static, Gpio6>,
    pub gpio7: Peri<'static, Gpio7>,
    pub gpio8: Peri<'static, Gpio8>,
    pub gpio9: Peri<'static, Gpio9>,
    pub gpio10: Peri<'static, Gpio10>,
    pub gpio11: Peri<'static, Gpio11>,
    pub gpio12: Peri<'static, Gpio12>,
    pub gpio13: Peri<'static, Gpio13>,
    pub gpio14: Peri<'static, Gpio14>,
    pub gpio15: Peri<'static, Gpio15>,
    pub gpio18: Peri<'static, Gpio18>,
    pub gpio19: Peri<'static, Gpio19>,
    pub gpio20: Peri<'static, Gpio20>,
    pub gpio22: Peri<'static, Gpio22>,
    pub gpio27: Peri<'static, Gpio27>,
    pub gpio28: Peri<'static, Gpio28>,
    pub gpio29: Peri<'static, Gpio29>,
    pub gpio30: Peri<'static, Gpio30>,
    pub gpio35: Peri<'static, Gpio35>,
    pub gpio36: Peri<'static, Gpio36>,
    pub gpio43: Peri<'static, Gpio43>,
    pub gpio44: Peri<'static, Gpio44>,
    pub gpio45: Peri<'static, Gpio45>,
    pub gpio46: Peri<'static, Gpio46>,
    pub gpio47: Peri<'static, Gpio47>,
    pub uart1: Peri<'static, Uart1>,
    pub uart2: Peri<'static, Uart2>,
    pub port3: Peri<'static, Port3>,
    pub spi0: Peri<'static, Spi0>,
    pub spi1: Peri<'static, Spi1>,
    pub i2c0: Peri<'static, I2c0>,
    pub fs: Peri<'static, Fs>,
    pub pm: Peri<'static, Pm>,
    pub adc: Peri<'static, Adc>,
    pub rtc: Peri<'static, Rtc>,
    pub wdt: Peri<'static, Wdt>,
}

static TAKEN: AtomicBool = AtomicBool::new(false);

impl Peripherals {
    /// Take the singleton resource set once.  No heap or global allocator is
    /// involved; the fields are all zero-sized tokens.
    pub fn take() -> Option<Peripherals> {
        if TAKEN
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return None;
        }
        Some(Peripherals {
            gpio1: Peri::new(Gpio1),
            gpio2: Peri::new(Gpio2),
            gpio3: Peri::new(Gpio3),
            gpio4: Peri::new(Gpio4),
            gpio5: Peri::new(Gpio5),
            gpio6: Peri::new(Gpio6),
            gpio7: Peri::new(Gpio7),
            gpio8: Peri::new(Gpio8),
            gpio9: Peri::new(Gpio9),
            gpio10: Peri::new(Gpio10),
            gpio11: Peri::new(Gpio11),
            gpio12: Peri::new(Gpio12),
            gpio13: Peri::new(Gpio13),
            gpio14: Peri::new(Gpio14),
            gpio15: Peri::new(Gpio15),
            gpio18: Peri::new(Gpio18),
            gpio19: Peri::new(Gpio19),
            gpio20: Peri::new(Gpio20),
            gpio22: Peri::new(Gpio22),
            gpio27: Peri::new(Gpio27),
            gpio28: Peri::new(Gpio28),
            gpio29: Peri::new(Gpio29),
            gpio30: Peri::new(Gpio30),
            gpio35: Peri::new(Gpio35),
            gpio36: Peri::new(Gpio36),
            gpio43: Peri::new(Gpio43),
            gpio44: Peri::new(Gpio44),
            gpio45: Peri::new(Gpio45),
            gpio46: Peri::new(Gpio46),
            gpio47: Peri::new(Gpio47),
            uart1: Peri::new(Uart1),
            uart2: Peri::new(Uart2),
            port3: Peri::new(Port3),
            spi0: Peri::new(Spi0),
            spi1: Peri::new(Spi1),
            i2c0: Peri::new(I2c0),
            fs: Peri::new(Fs),
            pm: Peri::new(Pm),
            adc: Peri::new(Adc),
            rtc: Peri::new(Rtc),
            wdt: Peri::new(Wdt),
        })
    }

    /// Whether the singleton has already been taken (diagnostics only).
    pub fn is_taken() -> bool {
        TAKEN.load(Ordering::Acquire)
    }
}
