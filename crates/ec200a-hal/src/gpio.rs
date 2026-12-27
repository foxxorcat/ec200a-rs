//! Typed GPIO and external-interrupt drivers over OSLO `ql_gpio_*`/`ql_eint_*`.
//!
//! The 30 valid EC200A-CNHA pins are represented by `peripherals::Gpio*` ZSTs.
//! A driver consumes its `Peri`, so a pin cannot simultaneously be owned by a
//! GPIO driver and a UART/SPI/I2C constructor.  `release()` returns the token
//! after `ql_gpio_deinit`, allowing a later, sequential use of the same pin.

use core::sync::atomic::{AtomicU32, Ordering};

use ec200a_sys::ffi;

pub use crate::periph::Error;
use crate::peripherals::{AnyPin, Peri, Pin};

/// EC200A-CNHA pin, named by its QuecPython `Pin.GPIOx` number.
///
/// Only the 30 pins with a physical module pin are represented. GPIO34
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

const CHIP_PAIRS: [(u8, u8); 30] = [
    (1, 25),
    (2, 26),
    (3, 28),
    (4, 27),
    (5, 123),
    (6, 21),
    (7, 22),
    (8, 51),
    (9, 119),
    (10, 33),
    (11, 34),
    (12, 36),
    (13, 35),
    (14, 52),
    (15, 19),
    (18, 31),
    (19, 32),
    (20, 99),
    (22, 24),
    (27, 37),
    (28, 117),
    (29, 120),
    (30, 118),
    (35, 50),
    (36, 20),
    (43, 23),
    (44, 54),
    (45, 53),
    (46, 126),
    (47, 43),
];
const PIN_PAIRS: [(u8, u8); 30] = [
    (1, 27),
    (2, 26),
    (3, 24),
    (4, 25),
    (5, 5),
    (6, 135),
    (7, 136),
    (8, 68),
    (9, 3),
    (10, 40),
    (11, 37),
    (12, 38),
    (13, 39),
    (14, 67),
    (15, 13),
    (18, 65),
    (19, 64),
    (20, 139),
    (22, 127),
    (27, 28),
    (28, 1),
    (29, 2),
    (30, 4),
    (35, 42),
    (36, 119),
    (43, 62),
    (44, 63),
    (45, 66),
    (46, 6),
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

    #[inline(always)]
    pub const fn qpy(self) -> u8 {
        self as u8
    }
    #[inline(always)]
    pub const fn chip(self) -> u8 {
        CHIP_OF[self as usize]
    }
    #[inline(always)]
    pub const fn physical_pin(self) -> u8 {
        PIN_OF[self as usize]
    }

    pub fn from_qpy(qpy: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.qpy() == qpy)
    }
    pub fn from_chip(chip: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.chip() == chip)
    }
}

/// Pull configuration.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Pull {
    Disable = 0,
    Up = 1,
    Down = 2,
}

/// Edge trigger for the external interrupt controller.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Trigger {
    Rising = 1,
    Falling = 2,
    Both = 3,
}

const GPIO5_CHIP: u32 = 123;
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
pub struct Output<'d> {
    high: bool,
    pin: Option<Peri<'d, AnyPin>>,
}

impl<'d> Output<'d> {
    pub fn new<P: Pin>(pin: Peri<'d, P>) -> Result<Self, Error> {
        Self::new_with(pin, false)
    }

    pub fn new_with<P: Pin>(pin: Peri<'d, P>, initial_high: bool) -> Result<Self, Error> {
        let pin = pin.degrade();
        init_pin(pin.pin_id(), 1, Pull::Disable, initial_high as u32)?;
        Ok(Self {
            pin: Some(pin),
            high: initial_high,
        })
    }

    pub fn pin(&self) -> PinId {
        self.pin.as_ref().unwrap().pin_id()
    }

    pub fn set_level(&mut self, high: bool) -> Result<(), Error> {
        Error::check(unsafe { ffi::ql_gpio_set_level(self.pin().chip() as u32, high as u32) })?;
        self.high = high;
        Ok(())
    }
    pub fn set_high(&mut self) -> Result<(), Error> {
        self.set_level(true)
    }
    pub fn set_low(&mut self) -> Result<(), Error> {
        self.set_level(false)
    }

    /// Deinitialise and return the pin token.
    pub fn release(mut self) -> Peri<'d, AnyPin> {
        let pin = self.pin.take().unwrap();
        deinit_pin(pin.pin_id());
        pin
    }
}

impl<'d> Drop for Output<'d> {
    fn drop(&mut self) {
        if let Some(pin) = self.pin.take() {
            deinit_pin(pin.pin_id());
        }
    }
}
impl<'d> embedded_hal::digital::ErrorType for Output<'d> {
    type Error = Error;
}
impl<'d> embedded_hal::digital::OutputPin for Output<'d> {
    fn set_low(&mut self) -> Result<(), Error> {
        Output::set_low(self)
    }
    fn set_high(&mut self) -> Result<(), Error> {
        Output::set_high(self)
    }
}

/// Track drive state only after a successful write. Pad voltage can differ.
impl embedded_hal::digital::StatefulOutputPin for Output<'_> {
    fn is_set_high(&mut self) -> Result<bool, Error> {
        self.driven_high()
    }
    fn is_set_low(&mut self) -> Result<bool, Error> {
        Ok(!self.high)
    }
}

/// A GPIO configured as an input.
pub struct Input<'d> {
    pin: Option<Peri<'d, AnyPin>>,
}

impl<'d> Input<'d> {
    pub fn new<P: Pin>(pin: Peri<'d, P>) -> Result<Self, Error> {
        Self::with_pull(pin, Pull::Disable)
    }
    pub fn with_pull<P: Pin>(pin: Peri<'d, P>, pull: Pull) -> Result<Self, Error> {
        let pin = pin.degrade();
        init_pin(pin.pin_id(), 0, pull, 0)?;
        Ok(Self { pin: Some(pin) })
    }
    pub fn pin(&self) -> PinId {
        self.pin.as_ref().unwrap().pin_id()
    }
    pub fn is_high(&self) -> Result<bool, Error> {
        let mut v = 0u8;
        Error::check(unsafe { ffi::ql_gpio_get_level(self.pin().chip() as u32, &mut v) })?;
        Ok(v != 0)
    }
    pub fn is_low(&self) -> Result<bool, Error> {
        self.is_high().map(|v| !v)
    }
    pub fn release(mut self) -> Peri<'d, AnyPin> {
        let pin = self.pin.take().unwrap();
        deinit_pin(pin.pin_id());
        pin
    }
}
impl<'d> Drop for Input<'d> {
    fn drop(&mut self) {
        if let Some(pin) = self.pin.take() {
            deinit_pin(pin.pin_id());
        }
    }
}
impl<'d> embedded_hal::digital::ErrorType for Input<'d> {
    type Error = Error;
}
impl<'d> embedded_hal::digital::InputPin for Input<'d> {
    fn is_high(&mut self) -> Result<bool, Error> {
        Input::is_high(self)
    }
    fn is_low(&mut self) -> Result<bool, Error> {
        Input::is_low(self)
    }
}

/// A pin whose direction can be changed without giving up ownership.
pub struct Flex<'d> {
    pin: Option<Peri<'d, AnyPin>>,
    output: bool,
    high: Option<bool>,
}

impl<'d> Flex<'d> {
    pub fn new<P: Pin>(pin: Peri<'d, P>) -> Result<Self, Error> {
        let pin = pin.degrade();
        init_pin(pin.pin_id(), 0, Pull::Disable, 0)?;
        Ok(Self {
            pin: Some(pin),
            output: false,
            high: None,
        })
    }
    pub fn pin(&self) -> PinId {
        self.pin.as_ref().unwrap().pin_id()
    }
    pub fn set_input(&mut self, pull: Pull) -> Result<(), Error> {
        Error::check(unsafe { ffi::ql_gpio_set_direction(self.pin().chip() as u32, 0) })?;
        self.output = false;
        self.high = None;
        Error::check(unsafe { ffi::ql_gpio_set_pull(self.pin().chip() as u32, pull as u32) })
    }
    pub fn set_output(&mut self, high: bool) -> Result<(), Error> {
        Error::check(unsafe { ffi::ql_gpio_set_direction(self.pin().chip() as u32, 1) })?;
        self.output = true;
        self.high = None;
        self.set_level(high)
    }
    pub fn is_output(&self) -> bool {
        self.output
    }
    pub fn is_high(&self) -> Result<bool, Error> {
        let mut v = 0u8;
        Error::check(unsafe { ffi::ql_gpio_get_level(self.pin().chip() as u32, &mut v) })?;
        Ok(v != 0)
    }
    pub fn is_low(&self) -> Result<bool, Error> {
        self.is_high().map(|v| !v)
    }
    pub fn set_level(&mut self, high: bool) -> Result<(), Error> {
        if !self.output {
            return Err(Error::INVALID_ARG);
        }
        Error::check(unsafe { ffi::ql_gpio_set_level(self.pin().chip() as u32, high as u32) })?;
        self.high = Some(high);
        Ok(())
    }
    pub fn set_high(&mut self) -> Result<(), Error> {
        self.set_level(true)
    }
    pub fn set_low(&mut self) -> Result<(), Error> {
        self.set_level(false)
    }
    pub fn release(mut self) -> Peri<'d, AnyPin> {
        let pin = self.pin.take().unwrap();
        deinit_pin(pin.pin_id());
        pin
    }
}
impl<'d> Drop for Flex<'d> {
    fn drop(&mut self) {
        if let Some(pin) = self.pin.take() {
            deinit_pin(pin.pin_id());
        }
    }
}
impl<'d> embedded_hal::digital::ErrorType for Flex<'d> {
    type Error = Error;
}
impl<'d> embedded_hal::digital::OutputPin for Flex<'d> {
    fn set_low(&mut self) -> Result<(), Error> {
        Flex::set_low(self)
    }
    fn set_high(&mut self) -> Result<(), Error> {
        Flex::set_high(self)
    }
}
impl<'d> embedded_hal::digital::InputPin for Flex<'d> {
    fn is_high(&mut self) -> Result<bool, Error> {
        Flex::is_high(self)
    }
    fn is_low(&mut self) -> Result<bool, Error> {
        Flex::is_low(self)
    }
}

/// No valid drive state until `set_output` has successfully set a level.
impl embedded_hal::digital::StatefulOutputPin for Flex<'_> {
    fn is_set_high(&mut self) -> Result<bool, Error> {
        self.driven_high()
    }
    fn is_set_low(&mut self) -> Result<bool, Error> {
        self.is_set_high().map(|high| !high)
    }
}

/// Number of typed pins / external interrupt slots.
const NPINS: usize = 30;

/// Monotonic edge counters used by ExtiInput (also useful for diagnostics).
static COUNTS: [AtomicU32; NPINS] = [const { AtomicU32::new(0) }; NPINS];

/// Return a pin's current level without constructing a driver (used by the
/// asynchronous high/low waiters).
fn read_level(pin: PinId) -> Result<bool, Error> {
    let mut v = 0u8;
    Error::check(unsafe { ffi::ql_gpio_get_level(pin.chip() as u32, &mut v) })?;
    Ok(v != 0)
}

// ---------------------------------------------------------------------------
// External interrupt input and asynchronous edge waits
// ---------------------------------------------------------------------------

#[cfg(feature = "embassy")]
use crate::waker::WakerSlot;
#[cfg(feature = "embassy")]
use core::future::Future;
#[cfg(feature = "embassy")]
use core::pin::Pin as StdPin;
#[cfg(feature = "embassy")]
use core::ptr::null;
#[cfg(feature = "embassy")]
use core::task::{Context, Poll};

#[cfg(feature = "embassy")]
static EXTI_WAKERS: [WakerSlot; NPINS] = [const { WakerSlot::new() }; NPINS];

#[cfg(feature = "embassy")]
fn exti_event(index: usize) {
    COUNTS[index].fetch_add(1, Ordering::Release);
    EXTI_WAKERS[index].wake();
}

#[cfg(feature = "embassy")]
macro_rules! exti_isrs {
    ($($name:ident => $idx:expr),+ $(,)?) => {
        $(
            extern "C" fn $name() { exti_event($idx); }
        )+
        const ISRS: [extern "C" fn(); NPINS] = [$($name),+];
    };
}

#[cfg(feature = "embassy")]
exti_isrs! {
    isr_gpio1 => 0, isr_gpio2 => 1, isr_gpio3 => 2, isr_gpio4 => 3,
    isr_gpio5 => 4, isr_gpio6 => 5, isr_gpio7 => 6, isr_gpio8 => 7,
    isr_gpio9 => 8, isr_gpio10 => 9, isr_gpio11 => 10, isr_gpio12 => 11,
    isr_gpio13 => 12, isr_gpio14 => 13, isr_gpio15 => 14, isr_gpio18 => 15,
    isr_gpio19 => 16, isr_gpio20 => 17, isr_gpio22 => 18, isr_gpio27 => 19,
    isr_gpio28 => 20, isr_gpio29 => 21, isr_gpio30 => 22, isr_gpio35 => 23,
    isr_gpio36 => 24, isr_gpio43 => 25, isr_gpio44 => 26, isr_gpio45 => 27,
    isr_gpio46 => 28, isr_gpio47 => 29,
}

/// Callback and re-enable counts for one EXTI measurement window.
#[cfg(feature = "embassy")]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct EdgeStats {
    /// HISR callbacks observed, including any delivered during initial setup.
    pub edges: u32,
    /// Successful re-enables after observing progress, excluding initial setup.
    /// A callback seen at the deadline does not require another enable.
    pub rearms: u32,
}

/// An input pin with interrupt-driven edge waits.  The pin is initialized on
/// construction, but the interrupt is armed only while a wait future is alive.
pub struct ExtiInput<'d> {
    pin: Option<Peri<'d, AnyPin>>,
    active: bool,
    #[cfg(feature = "embassy")]
    pull: Pull,
}

impl<'d> ExtiInput<'d> {
    pub fn new<P: Pin>(pin: Peri<'d, P>, pull: Pull) -> Result<Self, Error> {
        let pin = pin.degrade();
        init_pin(pin.pin_id(), 0, pull, 0)?;
        Ok(Self {
            pin: Some(pin),
            active: false,
            #[cfg(feature = "embassy")]
            pull,
        })
    }

    pub fn pin(&self) -> PinId {
        self.pin.as_ref().unwrap().pin_id()
    }
    pub fn is_high(&self) -> Result<bool, Error> {
        read_level(self.pin())
    }
    pub fn is_low(&self) -> Result<bool, Error> {
        self.is_high().map(|v| !v)
    }
    pub fn count(&self) -> u32 {
        COUNTS[self.pin.as_ref().unwrap().value.index()].load(Ordering::Acquire)
    }

    /// Count callbacks over one window. BETA0905 masks each delivered edge
    /// until the task re-enables it. Edges in that gap can be lost.
    #[cfg(feature = "embassy")]
    pub async fn count_edges_for(&mut self, trigger: Trigger, ms: u32) -> Result<u32, Error> {
        Ok(self.count_edges_with_stats(trigger, ms).await?.edges)
    }

    /// Like [Self::count_edges_for], with the actual re-enable count.
    /// Registers once. Timeout, cancellation and errors release the slot.
    #[cfg(feature = "embassy")]
    pub async fn count_edges_with_stats(
        &mut self,
        trigger: Trigger,
        ms: u32,
    ) -> Result<EdgeStats, Error> {
        struct Armed<'a, 'd>(&'a mut ExtiInput<'d>);
        impl Drop for Armed<'_, '_> {
            fn drop(&mut self) {
                self.0.disarm();
            }
        }
        let start = self.count();
        self.arm(trigger)?;
        let armed = Armed(self);
        let slot = &EXTI_WAKERS[armed.0.pin.as_ref().unwrap().value.index()];
        let mut deadline = core::pin::pin!(embassy_time::Timer::after_millis(ms.into()));
        let mut seen = start;
        let mut rearms = 0u32;
        core::future::poll_fn(|cx| {
            if deadline.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Ok(EdgeStats {
                    edges: armed.0.count().wrapping_sub(start),
                    rearms,
                }));
            }
            let current = armed.0.count();
            if current != seen {
                seen = current;
                armed.0.enable(trigger)?;
                rearms = rearms.wrapping_add(1);
            }
            // An edge can arrive inside enable() or before registration.
            // Yield to the executor instead of spinning under a fast source.
            slot.register(cx.waker());
            if armed.0.count() != seen {
                cx.waker().wake_by_ref();
            }
            Poll::Pending
        })
        .await
    }

    #[cfg(feature = "embassy")]
    fn arm(&mut self, trigger: Trigger) -> Result<(), Error> {
        self.disarm();
        let pin = self.pin();
        let index = self.pin.as_ref().unwrap().value.index();
        let chip = pin.chip() as u32;
        let cb = ISRS[index] as *const ();
        let (irq, wake) = if chip == GPIO27_CHIP {
            (cb, null())
        } else {
            (null(), cb)
        };
        Error::check(unsafe {
            ffi::ql_eint_register(chip, trigger as u32, self.pull as u32, irq, wake)
        })?;
        self.active = true;
        if let Err(e) = self.enable(trigger) {
            self.disarm();
            return Err(e);
        }
        Ok(())
    }

    // Registration survives delivery, but both IRQ and wake paths are one-shot.
    // Only the waiting task may re-enable the line, never the HISR.
    #[cfg(feature = "embassy")]
    fn enable(&self, trigger: Trigger) -> Result<(), Error> {
        let chip = self.pin().chip() as u32;
        let rc = if chip == GPIO27_CHIP {
            unsafe { ffi::ql_eint_enable(chip, trigger as u32) }
        } else {
            unsafe { ffi::ql_eint_enable_wakeup(chip, trigger as u32) }
        };
        Error::check(rc)
    }

    fn disarm(&mut self) {
        if !self.active {
            return;
        }
        let chip = self.pin().chip() as u32;
        unsafe {
            if chip == GPIO27_CHIP {
                let _ = ffi::ql_eint_disable(chip);
            } else {
                let _ = ffi::ql_eint_disable_wakeup(chip);
            }
            let _ = ffi::ql_eint_unregister(chip);
        }
        self.active = false;
        #[cfg(feature = "embassy")]
        EXTI_WAKERS[self.pin.as_ref().unwrap().value.index()].clear();
    }

    pub fn release(mut self) -> Peri<'d, AnyPin> {
        self.disarm();
        let pin = self.pin.take().unwrap();
        deinit_pin(pin.pin_id());
        pin
    }

    #[cfg(feature = "embassy")]
    pub fn wait_for_rising_edge(&mut self) -> EdgeFuture<'_, 'd> {
        EdgeFuture::new(self, Trigger::Rising, None)
    }
    #[cfg(feature = "embassy")]
    pub fn wait_for_falling_edge(&mut self) -> EdgeFuture<'_, 'd> {
        EdgeFuture::new(self, Trigger::Falling, None)
    }
    #[cfg(feature = "embassy")]
    pub fn wait_for_any_edge(&mut self) -> EdgeFuture<'_, 'd> {
        EdgeFuture::new(self, Trigger::Both, None)
    }
    #[cfg(feature = "embassy")]
    pub fn wait_for_high(&mut self) -> EdgeFuture<'_, 'd> {
        EdgeFuture::new(self, Trigger::Rising, Some(true))
    }
    #[cfg(feature = "embassy")]
    pub fn wait_for_low(&mut self) -> EdgeFuture<'_, 'd> {
        EdgeFuture::new(self, Trigger::Falling, Some(false))
    }
}

impl<'d> Drop for ExtiInput<'d> {
    fn drop(&mut self) {
        self.disarm();
        if let Some(pin) = self.pin.take() {
            deinit_pin(pin.pin_id());
        }
    }
}

impl<'d> embedded_hal::digital::ErrorType for ExtiInput<'d> {
    type Error = Error;
}

impl embedded_hal::digital::InputPin for ExtiInput<'_> {
    fn is_high(&mut self) -> Result<bool, Error> {
        ExtiInput::is_high(self)
    }
    fn is_low(&mut self) -> Result<bool, Error> {
        ExtiInput::is_low(self)
    }
}

/// A single armed wait. The event counter is sampled before arming, then
/// checked before and after waker registration to catch concurrent callbacks.
#[cfg(feature = "embassy")]
pub struct EdgeFuture<'a, 'd> {
    owner: Option<&'a mut ExtiInput<'d>>,
    baseline: u32,
    immediate: bool,
    error: Option<Error>,
    finished: bool,
}

#[cfg(feature = "embassy")]
impl<'a, 'd> EdgeFuture<'a, 'd> {
    fn new(owner: &'a mut ExtiInput<'d>, trigger: Trigger, level: Option<bool>) -> Self {
        let baseline = owner.count();
        let mut immediate = false;
        let mut error = None;
        if let Some(wanted) = level {
            match read_level(owner.pin()) {
                Ok(v) if v == wanted => immediate = true,
                Ok(_) => {}
                Err(e) => error = Some(e),
            }
        }
        if !immediate && error.is_none() {
            match owner.arm(trigger) {
                Err(e) => error = Some(e),
                Ok(()) => {
                    // The pin may have changed between the first sample and enable.
                    if let Some(wanted) = level {
                        match read_level(owner.pin()) {
                            Ok(v) => immediate = v == wanted,
                            Err(e) => error = Some(e),
                        }
                    }
                }
            }
        }
        Self {
            owner: Some(owner),
            baseline,
            immediate,
            error,
            finished: false,
        }
    }

    fn finish(&mut self) -> Result<(), Error> {
        self.finished = true;
        if let Some(owner) = self.owner.as_mut() {
            owner.disarm();
        }
        match self.error.take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

#[cfg(feature = "embassy")]
impl<'a, 'd> Future for EdgeFuture<'a, 'd> {
    type Output = Result<(), Error>;

    fn poll(self: StdPin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.finished {
            return Poll::Ready(Ok(()));
        }
        let index = this
            .owner
            .as_ref()
            .unwrap()
            .pin
            .as_ref()
            .unwrap()
            .value
            .index();
        if this.immediate
            || this.error.is_some()
            || COUNTS[index].load(Ordering::Acquire) != this.baseline
        {
            return Poll::Ready(this.finish());
        }
        EXTI_WAKERS[index].register(cx.waker());
        if COUNTS[index].load(Ordering::Acquire) != this.baseline {
            Poll::Ready(this.finish())
        } else {
            Poll::Pending
        }
    }
}

#[cfg(feature = "embassy")]
impl<'a, 'd> Drop for EdgeFuture<'a, 'd> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.finish();
        }
    }
}

#[cfg(feature = "embassy")]
impl<'d> embedded_hal_async::digital::Wait for ExtiInput<'d> {
    async fn wait_for_high(&mut self) -> Result<(), Error> {
        ExtiInput::wait_for_high(self).await
    }
    async fn wait_for_low(&mut self) -> Result<(), Error> {
        ExtiInput::wait_for_low(self).await
    }
    async fn wait_for_rising_edge(&mut self) -> Result<(), Error> {
        ExtiInput::wait_for_rising_edge(self).await
    }
    async fn wait_for_falling_edge(&mut self) -> Result<(), Error> {
        ExtiInput::wait_for_falling_edge(self).await
    }
    async fn wait_for_any_edge(&mut self) -> Result<(), Error> {
        ExtiInput::wait_for_any_edge(self).await
    }
}

// Both digital trait generations query the same cached state. v0.2
// requires shared access, while v1.0 takes an exclusive borrow.
impl Output<'_> {
    pub(crate) fn driven_high(&self) -> Result<bool, Error> {
        Ok(self.high)
    }
}

impl Flex<'_> {
    pub(crate) fn driven_high(&self) -> Result<bool, Error> {
        self.high.ok_or(Error::INVALID_ARG)
    }
}
