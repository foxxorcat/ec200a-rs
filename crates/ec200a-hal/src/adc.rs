//! Blocking PMIC ADC. Only sample powered inputs between GND and VBAT_BB.
//! Use in task context with interrupts enabled.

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

/// Owns the single OSLO ADC registration until dropped.
pub struct Adc<'d> {
    _token: Peri<'d, peripherals::Adc>,
}

impl<'d> Adc<'d> {
    pub fn new(token: Peri<'d, peripherals::Adc>) -> Result<Self, Error> {
        Error::check(unsafe { ffi::ql_adc_init() })?;
        Ok(Self { _token: token })
    }

    /// Millivolts after OSLO's ADC and divider scaling. The firmware returns
    /// 1 on success. A zero status indicates failure even if the buffer is 0.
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
