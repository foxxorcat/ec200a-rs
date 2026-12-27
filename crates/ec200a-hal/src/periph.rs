//! Shared error type for the on-chip peripheral / FS / PM wrappers
//! (`gpio`, `uart`, `spi`, `i2c`, `fs`, `pm`).

use core::fmt;

/// Synchronous driver mode (zero-cost direct FFI calls).
#[derive(Copy, Clone, Default, Debug)]
pub struct Blocking;
/// Embassy asynchronous driver mode (interrupt/worker driven, zero alloc).
#[derive(Copy, Clone, Default, Debug)]
pub struct Async;

/// Raw OSLO return code from a `ql_*` peripheral export: `0` = success,
/// negative = failure (some calls also return a positive count or state).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Error(pub i32);

impl Error {
    /// A HAL argument or pin mode was invalid. No I/O was attempted.
    pub const INVALID_ARG: Self = Self(-22);
    /// OSLO cannot encode this transaction without inserting extra STOPs.
    pub const UNSUPPORTED: Self = Self(-95);

    /// Raw OSLO return code.
    #[inline(always)]
    pub const fn code(self) -> i32 {
        self.0
    }

    /// `Ok(())` when `rc == 0`, else `Err(Error(rc))`.
    #[inline(always)]
    pub(crate) const fn check(rc: i32) -> Result<(), Error> {
        if rc == 0 { Ok(()) } else { Err(Error(rc)) }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ql error {}", self.0)
    }
}

impl core::error::Error for Error {}

impl embedded_hal::digital::Error for Error {
    fn kind(&self) -> embedded_hal::digital::ErrorKind {
        embedded_hal::digital::ErrorKind::Other
    }
}

impl embedded_hal::spi::Error for Error {
    fn kind(&self) -> embedded_hal::spi::ErrorKind {
        embedded_hal::spi::ErrorKind::Other
    }
}

impl embedded_hal::i2c::Error for Error {
    fn kind(&self) -> embedded_hal::i2c::ErrorKind {
        // The same OSLO status covers bus errors and a status wait timeout.
        // There is no evidence for a specific NACK or arbitration loss.
        match self.0 {
            -308 => embedded_hal::i2c::ErrorKind::Bus,
            _ => embedded_hal::i2c::ErrorKind::Other,
        }
    }
}

impl embedded_io::Error for Error {
    fn kind(&self) -> embedded_io::ErrorKind {
        match *self {
            Self::INVALID_ARG => embedded_io::ErrorKind::InvalidInput,
            Self::UNSUPPORTED => embedded_io::ErrorKind::Unsupported,
            Self(-9) => embedded_io::ErrorKind::NotConnected,
            _ => embedded_io::ErrorKind::Other,
        }
    }
}
