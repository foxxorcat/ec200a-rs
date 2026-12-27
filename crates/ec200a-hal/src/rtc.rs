//! OSLO calendar clock. Keep all calls in task context with interrupts enabled.
//! Only [`Rtc::set_with_nvm_write`] changes time and may write PMIC_RTC_SETTING.nvm.
//! No alarm API: all three BETA0905 APP alarm backends just return zero.

use ec200a_sys::ffi;

use crate::peripherals::{self, Peri};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidCalendar,
    Oslo(i32),
}

/// Calendar fields as exposed by OSLO, without timezone conversion.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    /// Accept 1970 through 2099. OSLO counts four-year cycles and its epoch
    /// conversion rejects pre-1970 values. Year 2100 is a Gregorian exception.
    pub fn is_valid(&self) -> bool {
        let days = match self.month {
            2 if self.year & 3 == 0 => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return false,
        };
        (1970..=2099).contains(&self.year)
            && (1..=days).contains(&self.day)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }
}

/// Owns the system calendar API. Network time updates may change the clock.
pub struct Rtc<'d> {
    _token: Peri<'d, peripherals::Rtc>,
}

impl<'d> Rtc<'d> {
    pub fn new(token: Peri<'d, peripherals::Rtc>) -> Self {
        Self { _token: token }
    }

    /// Read a validated date and OSLO weekday (0 = Sunday, 6 = Saturday).
    pub fn read(&mut self) -> Result<(DateTime, u8), Error> {
        let mut raw = [0; 7];
        let rc = unsafe { ffi::ql_rtc_get_time(&mut raw) };
        if rc != 0 {
            return Err(Error::Oslo(rc));
        }
        let [sec, min, hour, day, month, year, weekday] = raw;
        let byte = |v| u8::try_from(v).map_err(|_| Error::InvalidCalendar);
        let time = DateTime {
            year: u16::try_from(year).map_err(|_| Error::InvalidCalendar)?,
            month: byte(month)?,
            day: byte(day)?,
            hour: byte(hour)?,
            minute: byte(min)?,
            second: byte(sec)?,
        };
        if !time.is_valid() || !(0..=6).contains(&weekday) {
            return Err(Error::InvalidCalendar);
        }
        Ok((time, weekday as u8))
    }

    /// Changes the system clock and attempts to overwrite `PMIC_RTC_SETTING.nvm`.
    /// Validate before calling OSLO. The setter computes the weekday itself.
    /// Read back to check the clock. A zero OSLO status cannot confirm that
    /// the setting survived a loss of power.
    pub fn set_with_nvm_write(&mut self, time: DateTime) -> Result<(), Error> {
        if !time.is_valid() {
            return Err(Error::InvalidCalendar);
        }
        let raw = [
            i32::from(time.second),
            i32::from(time.minute),
            i32::from(time.hour),
            i32::from(time.day),
            i32::from(time.month),
            i32::from(time.year),
            0,
        ];
        match unsafe { ffi::ql_rtc_set_time(&raw) } {
            0 => Ok(()),
            rc => Err(Error::Oslo(rc)),
        }
    }
}

/// A wrapping read of BETA0905 timer 1 (#111), independent of the calendar.
/// Sample in task context. Compare within one continuous run, less than
/// 2^32 ticks apart (about 36 h 25 min). Continuity across D2 is unverified.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Instant(u32);

impl Instant {
    /// Nominal rate for the 32 kHz clock selection on the CNHA EVB.
    pub const HZ: u32 = 32_768;

    #[inline]
    pub fn now() -> Self {
        Self(unsafe { ffi::ql_rtc_get_ticks() })
    }

    pub const fn ticks(self) -> u32 {
        self.0
    }

    pub const fn ticks_since(self, earlier: Self) -> u32 {
        self.0.wrapping_sub(earlier.0)
    }

    /// Nominal elapsed time, rounded down to whole microseconds. The
    /// widened product fits even for a full u32 delta.
    pub const fn micros_since(self, earlier: Self) -> u64 {
        self.ticks_since(earlier) as u64 * 1_000_000 / Self::HZ as u64
    }
}
