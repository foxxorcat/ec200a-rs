//! GPIO and external-interrupt wrappers over OSLO `ql_gpio_*` / `ql_eint_*`.
//!
//! Pins are addressed by [`PinId`] — the QuecPython `machine.Pin.GPIOx` number
//! of the EC200A-CNHA 30-pin table (`docs/pinout_periph.md` §1.2).  Two static
//! tables map that number to the chip GPIO (`0..=127`) OSLO expects and to the
//! module pin, so an invalid QuecPython number (`0x80` in the firmware table)
//! can never reach OSLO.
//!
//! `Output` / `Input` implement the `embedded-hal` v1.0 `OutputPin` /
//! `InputPin` traits (plus inherent methods); `ExtiPin` registers a per-pin
//! ISR trampoline that only bumps an `AtomicU32` (ISR-safe, zero-alloc).

use core::sync::atomic::{AtomicU32, Ordering};

use ec200a_sys::ffi;

pub use crate::periph::Error;

/// EC200A-CNHA pin, named by its QuecPython `Pin.GPIOx` number.
///
/// Only the 30 pins with a physical module pin are represented.  `GPIO34`
/// (chip GPIO 16) is valid in the firmware table but has no module pin, and
/// the 16 invalid QuecPython numbers (`0x80` sentinel) are not representable.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum PinId {
    Gpio1 = 1,
    Gpio2,
    Gpio3,
    Gpio4,
    Gpio5,
    Gpio6,
    Gpio7,
    Gpio8,
    Gpio9,
    Gpio10,
    Gpio11,
    Gpio12,
    Gpio13,
    Gpio14,
    Gpio15,
    Gpio18 = 18,
    Gpio19,
    Gpio20,
    Gpio22 = 22,
    Gpio27 = 27,
    Gpio28,
    Gpio29,
    Gpio30,
    Gpio35 = 35,
    Gpio36,
    Gpio43 = 43,
    Gpio44,
    Gpio45,
    Gpio46,
    Gpio47,
}

/// `(QuecPython number, chip GPIO)` pairs (`docs/pinout_periph.md` §1.2).
const CHIP_PAIRS: [(u8, u8); 30] = [
    (1, 25), (2, 26), (3, 28), (4, 27), (5, 123), (6, 21), (7, 22), (8, 51),
    (9, 119), (10, 33), (11, 34), (12, 36), (13, 35), (14, 52), (15, 19),
    (18, 31), (19, 32), (20, 99), (22, 24), (27, 37), (28, 117), (29, 120),
    (30, 118), (35, 50), (36, 20), (43, 23), (44, 54), (45, 53), (46, 126),
    (47, 43),
];

/// `(QuecPython number, module pin)` pairs (`docs/pinout_periph.md` §1.2).
const PIN_PAIRS: [(u8, u8); 30] = [
    (1, 27), (2, 26), (3, 24), (4, 25), (5, 5), (6, 135), (7, 136), (8, 68),
    (9, 3), (10, 40), (11, 37), (12, 38), (13, 39), (14, 67), (15, 13),
    (18, 65), (19, 64), (20, 139), (22, 127), (27, 28), (28, 1), (29, 2),
    (30, 4), (35, 42), (36, 119), (43, 62), (44, 63), (45, 66), (46, 6),
    (47, 23),
];

const fn table_from(pairs: &[(u8, u8); 30]) -> [u8; 48] {
    let mut t = [0u8; 48];
    let mut i = 0;
    while i < 30 {
        t[pairs[i].0 as usize] = pairs[i].1;
        i += 1;
    }
    t
}

const CHIP_OF: [u8; 48] = table_from(&CHIP_PAIRS);
const PIN_OF: [u8; 48] = table_from(&PIN_PAIRS);

impl PinId {
    /// All 30 valid EC200A-CNHA pins.
    pub const ALL: [PinId; 30] = [
        PinId::Gpio1,
        PinId::Gpio2,
        PinId::Gpio3,
        PinId::Gpio4,
        PinId::Gpio5,
        PinId::Gpio6,
        PinId::Gpio7,
        PinId::Gpio8,
        PinId::Gpio9,
        PinId::Gpio10,
        PinId::Gpio11,
        PinId::Gpio12,
        PinId::Gpio13,
        PinId::Gpio14,
        PinId::Gpio15,
        PinId::Gpio18,
        PinId::Gpio19,
        PinId::Gpio20,
        PinId::Gpio22,
        PinId::Gpio27,
        PinId::Gpio28,
        PinId::Gpio29,
        PinId::Gpio30,
        PinId::Gpio35,
        PinId::Gpio36,
        PinId::Gpio43,
        PinId::Gpio44,
        PinId::Gpio45,
        PinId::Gpio46,
        PinId::Gpio47,
    ];

    /// QuecPython `GPIOx` number.
    #[inline(always)]
    pub const fn qpy(self) -> u8 {
        self as u8
    }

    /// Chip GPIO number (`0..=127`) that OSLO's `ql_gpio_*` expects.
    #[inline(always)]
    pub const fn chip(self) -> u8 {
        CHIP_OF[self as usize]
    }

    /// Module pin (physical pin) number.
    #[inline(always)]
    pub const fn physical_pin(self) -> u8 {
        PIN_OF[self as usize]
    }

    /// Look up a pin by QuecPython `GPIOx` number; invalid numbers (`0x80` in
    /// the firmware table, or out of range) return `None`.
    pub fn from_qpy(n: u8) -> Option<PinId> {
        PinId::ALL.iter().copied().find(|p| p.qpy() == n)
    }

    /// Look up a pin by chip GPIO number.
    pub fn from_chip(chip: u8) -> Option<PinId> {
        PinId::ALL.iter().copied().find(|p| p.chip() == chip)
    }
}

/// Pin pull configuration (`ql_gpio_init` / `ql_gpio_set_pull` encoding).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Pull {
    /// No pull resistor (`0`).
    Disable = 0,
    /// Pull-up (`1`).
    Up = 1,
    /// Pull-down (`2`).
    Down = 2,
}

/// External-interrupt edge selection (`ql_eint_*` trigger encoding).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Trigger {
    /// Rising edge (`1`).
    Rising = 1,
    /// Falling edge (`2`).
    Falling = 2,
    /// Both edges (`3`).
    Both = 3,
}

/// GPIO5 (chip GPIO 123) is also driven by OSLO's LED task; the vendor APP
/// releases it with `ql_check_pin_net_mode(1, 123)` on init and hands it back
/// on deinit.
const GPIO5_CHIP: u32 = 123;
/// GPIO27 (chip GPIO 37) is the one pin whose ExtInt uses the normal IRQ path.
const GPIO27_CHIP: u32 = 37;

fn init_pin(pin: PinId, dir: u32, pull: Pull, level: u32) -> Result<(), Error> {
    let chip = pin.chip() as u32;
    Error::check(unsafe { ffi::ql_gpio_init(chip, dir, pull as u32, level) })?;
    if chip == GPIO5_CHIP {
        unsafe { ffi::ql_check_pin_net_mode(1, chip) };
    }
    Ok(())
}

fn deinit_pin(pin: PinId) {
    let chip = pin.chip() as u32;
    let _ = unsafe { ffi::ql_gpio_deinit(chip) };
    if chip == GPIO5_CHIP {
        unsafe { ffi::ql_check_pin_net_mode(0, chip) };
    }
}

/// A GPIO configured as an output.
pub struct Output {
    pin: PinId,
}

impl Output {
    /// Configure `pin` as an output driven low.
    pub fn new(pin: PinId) -> Result<Self, Error> {
        Self::new_with(pin, false)
    }

    /// Configure `pin` as an output driven to `initial_high`.
    pub fn new_with(pin: PinId, initial_high: bool) -> Result<Self, Error> {
        init_pin(pin, 1, Pull::Disable, initial_high as u32)?;
        Ok(Self { pin })
    }

    /// The pin this output drives.
    #[inline(always)]
    pub fn pin(&self) -> PinId {
        self.pin
    }

    /// Drive the pin high.
    pub fn set_high(&mut self) -> Result<(), Error> {
        self.set_level(true)
    }

    /// Drive the pin low.
    pub fn set_low(&mut self) -> Result<(), Error> {
        self.set_level(false)
    }

    /// Drive the pin to `high` (`ql_gpio_set_level`; fails on an input pin).
    pub fn set_level(&mut self, high: bool) -> Result<(), Error> {
        Error::check(unsafe { ffi::ql_gpio_set_level(self.pin.chip() as u32, high as u32) })
    }

    /// Release the pin now (same as dropping it: `ql_gpio_deinit`).
    pub fn release(self) {}
}

impl Drop for Output {
    fn drop(&mut self) {
        deinit_pin(self.pin);
    }
}

impl embedded_hal::digital::ErrorType for Output {
    type Error = Error;
}

impl embedded_hal::digital::OutputPin for Output {
    fn set_low(&mut self) -> Result<(), Error> {
        Output::set_low(self)
    }

    fn set_high(&mut self) -> Result<(), Error> {
        Output::set_high(self)
    }
}

/// A GPIO configured as an input.
pub struct Input {
    pin: PinId,
}

impl Input {
    /// Configure `pin` as an input with no pull resistor.
    pub fn new(pin: PinId) -> Result<Self, Error> {
        Self::with_pull(pin, Pull::Disable)
    }

    /// Configure `pin` as an input with the given pull.
    pub fn with_pull(pin: PinId, pull: Pull) -> Result<Self, Error> {
        init_pin(pin, 0, pull, 0)?;
        Ok(Self { pin })
    }

    /// The pin this input samples.
    #[inline(always)]
    pub fn pin(&self) -> PinId {
        self.pin
    }

    /// Sample the pin level (`true` = high).
    pub fn is_high(&mut self) -> Result<bool, Error> {
        let mut v = 0u8;
        Error::check(unsafe { ffi::ql_gpio_get_level(self.pin.chip() as u32, &mut v) })?;
        Ok(v != 0)
    }

    /// Sample the pin level (`true` = low).
    pub fn is_low(&mut self) -> Result<bool, Error> {
        Ok(!self.is_high()?)
    }

    /// Release the pin now (same as dropping it).
    pub fn release(self) {}
}

impl Drop for Input {
    fn drop(&mut self) {
        deinit_pin(self.pin);
    }
}

impl embedded_hal::digital::ErrorType for Input {
    type Error = Error;
}

impl embedded_hal::digital::InputPin for Input {
    fn is_high(&mut self) -> Result<bool, Error> {
        Input::is_high(self)
    }

    fn is_low(&mut self) -> Result<bool, Error> {
        Input::is_low(self)
    }
}

/// Number of entries in [`PinId::ALL`] and in the edge-counter table.
const NPINS: usize = 30;

/// Edge counters, one per `PinId::ALL` entry; bumped from the ISR.
static COUNTS: [AtomicU32; NPINS] = [const { AtomicU32::new(0) }; NPINS];

macro_rules! exti_isrs {
    ($(($isr:ident, $idx:literal)),* $(,)?) => {
        $(
            extern "C" fn $isr() {
                COUNTS[$idx].fetch_add(1, Ordering::Relaxed);
            }
        )*
        /// One trampoline per pin, in `PinId::ALL` order.
        const ISRS: [extern "C" fn(); NPINS] = [$($isr),*];
    };
}

exti_isrs!(
    (isr_gpio1, 0),
    (isr_gpio2, 1),
    (isr_gpio3, 2),
    (isr_gpio4, 3),
    (isr_gpio5, 4),
    (isr_gpio6, 5),
    (isr_gpio7, 6),
    (isr_gpio8, 7),
    (isr_gpio9, 8),
    (isr_gpio10, 9),
    (isr_gpio11, 10),
    (isr_gpio12, 11),
    (isr_gpio13, 12),
    (isr_gpio14, 13),
    (isr_gpio15, 14),
    (isr_gpio18, 15),
    (isr_gpio19, 16),
    (isr_gpio20, 17),
    (isr_gpio22, 18),
    (isr_gpio27, 19),
    (isr_gpio28, 20),
    (isr_gpio29, 21),
    (isr_gpio30, 22),
    (isr_gpio35, 23),
    (isr_gpio36, 24),
    (isr_gpio43, 25),
    (isr_gpio44, 26),
    (isr_gpio45, 27),
    (isr_gpio46, 28),
    (isr_gpio47, 29),
);

fn index_of(pin: PinId) -> usize {
    PinId::ALL.iter().position(|p| *p == pin).unwrap_or(0)
}

/// An input pin with an OSLO external-interrupt registration.
///
/// The registered ISR is a per-pin trampoline that only increments an
/// `AtomicU32` (ISR-safe, no allocation, no OS calls); read it with
/// [`count`](Self::count).  The vendor APP routes every pin except GPIO27
/// through the wake-up path (`wu_cb` + `ql_eint_enable_wakeup`); this wrapper
/// does the same.
pub struct ExtiPin {
    pin: PinId,
    trigger: Trigger,
}

impl ExtiPin {
    /// Configure `pin` as an input with `pull`, register the ISR and enable
    /// the interrupt for `trigger`.
    pub fn new(pin: PinId, trigger: Trigger, pull: Pull) -> Result<Self, Error> {
        let chip = pin.chip() as u32;
        init_pin(pin, 0, pull, 0)?;
        let isr = ISRS[index_of(pin)] as *const ();
        let (irq, wu) = if chip == GPIO27_CHIP {
            (isr, core::ptr::null())
        } else {
            (core::ptr::null(), isr)
        };
        let rc = unsafe { ffi::ql_eint_register(chip, trigger as u32, pull as u32, irq, wu) };
        if rc != 0 {
            deinit_pin(pin);
            return Err(Error(rc));
        }
        COUNTS[index_of(pin)].store(0, Ordering::Relaxed);
        let this = Self { pin, trigger };
        this.enable()?;
        Ok(this)
    }

    /// The pin this interrupt watches.
    #[inline(always)]
    pub fn pin(&self) -> PinId {
        self.pin
    }

    /// Enable the interrupt for the configured trigger.
    pub fn enable(&self) -> Result<(), Error> {
        let chip = self.pin.chip() as u32;
        let rc = if chip == GPIO27_CHIP {
            unsafe { ffi::ql_eint_enable(chip, self.trigger as u32) }
        } else {
            unsafe { ffi::ql_eint_enable_wakeup(chip, self.trigger as u32) }
        };
        Error::check(rc)
    }

    /// Disable the interrupt.
    pub fn disable(&self) -> Result<(), Error> {
        let chip = self.pin.chip() as u32;
        let rc = if chip == GPIO27_CHIP {
            unsafe { ffi::ql_eint_disable(chip) }
        } else {
            unsafe { ffi::ql_eint_disable_wakeup(chip) }
        };
        Error::check(rc)
    }

    /// Number of edges seen since the last reset.
    pub fn count(&self) -> u32 {
        COUNTS[index_of(self.pin)].load(Ordering::Relaxed)
    }

    /// Clear the edge counter.
    pub fn reset(&self) {
        COUNTS[index_of(self.pin)].store(0, Ordering::Relaxed);
    }

    /// Sample the pin level (`true` = high).
    pub fn level(&self) -> Result<bool, Error> {
        let mut v = 0u8;
        Error::check(unsafe { ffi::ql_gpio_get_level(self.pin.chip() as u32, &mut v) })?;
        Ok(v != 0)
    }

    /// Disable, unregister and release the pin now (same as dropping it).
    pub fn release(self) {}
}

impl Drop for ExtiPin {
    fn drop(&mut self) {
        let _ = self.disable();
        let _ = unsafe { ffi::ql_eint_unregister(self.pin.chip() as u32) };
        deinit_pin(self.pin);
    }
}
