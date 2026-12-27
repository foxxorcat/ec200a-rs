//! PWM0 (pin 1) and PWM1 (pin 4) only. PWM2 belongs to NET_STATUS.
//! Use in task context with IRQ enabled, including Drop. Do not mix with
//! external PWM owners. Reconfiguration can interrupt the waveform.

use crate::periph::{Error, ServiceMutex};
use crate::peripherals::{Gpio28, Gpio30, Peri};
use ec200a_sys::{addr::pwm as abi, ffi};

/// Clock selector as used by the BETA0905 APP. Frequencies are nominal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Clock {
    Fast = 0,
    Slow = 1,
}

/// Validated counts, with duty = high / period. No public raw ABI constructor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    clock: Clock,
    div: u32,
    period: u16,
    high: u16,
}

impl Config {
    /// Divisor 1..=64, period 1..=1024, high 0..=period. Period 1 only
    /// represents static levels. OSLO would divide by zero or truncate 1025.
    pub const fn new(clock: Clock, div: u32, period: u16, high: u16) -> Result<Self, Error> {
        if div == 0 || div > 64 || period == 0 || period > 1024 || high > period {
            return Err(Error::INVALID_ARG);
        }
        Ok(Self {
            clock,
            div,
            period,
            high,
        })
    }
}

// One bit per active waveform. The population count is the shared clock's
// reference count. A static GPIO level holds no clock reference.
static ACTIVE: ServiceMutex<u8> = ServiceMutex::new();

#[cfg(not(test))]
mod io {
    // Only the fixed probe words and the two aligned APBC registers below.
    pub(super) unsafe fn read(address: usize) -> u32 {
        unsafe { (address as *const u32).read_volatile() }
    }
    pub(super) unsafe fn write(address: usize, value: u32) {
        unsafe { (address as *mut u32).write_volatile(value) }
    }
}
#[cfg(test)]
use crate::pwm_io as io;

fn verify_gate() -> Result<(), Error> {
    for (a, expected) in abi::PROBES {
        if unsafe { io::read(a) } != expected {
            return Err(Error::UNSUPPORTED);
        }
    }
    Ok(())
}

/// Owns the corresponding pin through configuration, operation and cleanup.
#[must_use = "dropping the channel stops output and releases the pad"]
pub struct Pwm<'d, P> {
    _pin: Peri<'d, P>,
    index: u8,
    configured: bool,
}

pub type Pwm0<'d> = Pwm<'d, Gpio28>;
pub type Pwm1<'d> = Pwm<'d, Gpio30>;

impl<'d> Pwm0<'d> {
    pub fn new(pin: Peri<'d, Gpio28>, config: Config) -> Result<Self, Error> {
        Self::start(pin, 0, config)
    }
}
impl<'d> Pwm1<'d> {
    pub fn new(pin: Peri<'d, Gpio30>, config: Config) -> Result<Self, Error> {
        Self::start(pin, 1, config)
    }
}

impl<'d, P> Pwm<'d, P> {
    fn start(pin: Peri<'d, P>, index: u8, config: Config) -> Result<Self, Error> {
        let mut channel = Self {
            _pin: pin,
            index,
            configured: false,
        };
        channel.configure(config)?;
        Ok(channel)
    }

    fn chip(&self) -> u32 {
        117 + u32::from(self.index)
    }

    /// Replace the previous output. On setup failure the old output is not
    /// restored. Endpoint levels use checked GPIO calls, never a zero period.
    pub fn configure(&mut self, config: Config) -> Result<(), Error> {
        let mut active = ACTIVE.lock()?;
        verify_gate()?;
        if self.configured {
            self.disconnect(&mut active)?;
        }
        let chip = self.chip();
        let bit = 1 << self.index;
        if *active & bit != 0 {
            return Err(Error::UNSUPPORTED);
        }
        self.configured = true;
        let Config {
            div,
            high,
            period,
            clock,
        } = config;
        let result = if high == 0 || high == period {
            let level = u32::from(high != 0);
            Error::check(unsafe { ffi::ql_gpio_init(chip, 1, 2 - level, level) })
        } else {
            // #303 turns on the shared clock during configuration, before
            // #301. Include this channel even when unwinding a partial setup.
            *active |= bit;
            let args = [
                div,
                u32::from(high) | (u32::from(period) << 16),
                clock as u32,
            ];
            Error::check(unsafe { ffi::ql_pwm_config_plus_ex(chip, &args) })
                .and_then(|_| Error::check(unsafe { ffi::ql_pwm_enable(chip) }))
        };
        if result.is_err() {
            let _ = self.disconnect(&mut active);
        }
        result
    }

    // Called under ACTIVE after checking the BETA0905 gate layout.
    fn disconnect(&mut self, active: &mut u8) -> Result<(), Error> {
        let chip = self.chip();
        let bit = 1 << self.index;
        if *active & bit != 0 {
            if active.count_ones() == 1 {
                Error::check(unsafe { ffi::ql_pwm_disable(chip) })?;
            } else {
                // #302 clears bit 1 here, then unconditionally cuts the shared
                // bit 0. Perform only its channel-local step while a peer runs.
                let a = abi::CLOCKS[usize::from(self.index)];
                unsafe {
                    io::write(a, io::read(a) & !2);
                }
            }
            *active &= !bit;
        }
        self.configured = false;
        Error::check(unsafe { ffi::ql_gpio_deinit(chip) })
    }

    /// Stop and release the pad, reporting OSLO errors.
    pub fn stop(mut self) -> Result<(), Error> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<(), Error> {
        if self.configured {
            let mut active = ACTIVE.lock()?;
            verify_gate()?;
            self.disconnect(&mut active)?;
        }
        Ok(())
    }
}

impl<P> Drop for Pwm<'_, P> {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
