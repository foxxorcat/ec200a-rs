//! Blocking PMIC ADC. Only sample powered inputs between GND and VBAT_BB.
//! Do not drive either pin without VBAT. Each normal read performs 14 PMIC
//! transactions, with lock waits and possible retries. Never call in IRQ/HISR
//! or an interrupt-masked critical section. No hard latency bound.

use ec200a_sys::ffi;

pub use crate::periph::Error;
use crate::peripherals::{self, Peri};

/// Dedicated analog inputs on EC200A-CNHA.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Channel {
    /// ADC0 on module pin 45.
    Adc0 = 0,
    /// ADC1 on module pin 44.
    Adc1 = 1,
}

/// Timing of one blocking read. A zero OS tick delta means no 5 ms boundary
/// crossed. Raw RTC ticks give finer relative counts, not calibrated µs.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Sample {
    pub millivolts: u16,
    pub os_ticks: u32,
    pub rtc_ticks: u32,
}

/// Owns the single OSLO ADC registration until dropped.
pub struct Adc<'d> {
    _token: Peri<'d, peripherals::Adc>,
}

impl<'d> Adc<'d> {
    pub fn new(token: Peri<'d, peripherals::Adc>) -> Result<Self, Error> {
        Error::check(unsafe { ffi::ql_adc_init() })?;
        Ok(Self { _token: token })
    }

    /// Includes task preemption and clock read overhead. Both counters wrap.
    pub fn read_timed(&mut self, channel: Channel) -> Result<Sample, Error> {
        let start = crate::os::systicks();
        let raw = unsafe { ffi::ql_rtc_get_ticks() };
        let millivolts = self.read_mv(channel)?;
        let rtc_ticks = unsafe { ffi::ql_rtc_get_ticks() }.wrapping_sub(raw);
        let os_ticks = crate::os::systicks().wrapping_sub(start);
        Ok(Sample {
            millivolts,
            os_ticks,
            rtc_ticks,
        })
    }

    /// Millivolts after OSLO's ADC and divider scaling. The firmware returns
    /// 1 for a valid channel, even if a lower-level PMIC fault was masked.
    /// A zero status indicates failure even if the buffer is 0.
    pub fn read_mv(&mut self, channel: Channel) -> Result<u16, Error> {
        let mut mv = 0;
        match unsafe { ffi::ql_adc_read(channel as u32, &mut mv) } {
            1 => Ok(mv),
            rc => Err(Error(rc)),
        }
    }
}

impl Drop for Adc<'_> {
    fn drop(&mut self) {
        // Only a successful ql_adc_init grants permission to deinitialize.
        let _ = unsafe { ffi::ql_adc_deinit() };
    }
}
