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
    /// The caller's I/O budget expired before further progress.
    pub const TIMED_OUT: Self = Self(-110);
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
            Self::TIMED_OUT => embedded_io::ErrorKind::TimedOut,
            Self::UNSUPPORTED => embedded_io::ErrorKind::Unsupported,
            Self(-9) => embedded_io::ErrorKind::NotConnected,
            _ => embedded_io::ErrorKind::Other,
        }
    }
}

// A task mutex is created on first mutation, never by a diagnostic read.
// This keeps shared OSLO operations serialized without masking interrupts.
use crate::os::{Mutex, MutexGuard, Task, WAIT_FOREVER_MS};
use core::{
    cell::UnsafeCell,
    mem::MaybeUninit,
    sync::atomic::{AtomicU8, Ordering},
};

pub(crate) struct ServiceMutex<T> {
    state: AtomicU8,
    slot: UnsafeCell<MaybeUninit<Mutex<T>>>,
}

// SAFETY: only the 0 -> 1 winner constructs the mutex. After publishing
// state 2 the slot is immutable and only Mutex guards access T.
unsafe impl<T: Send> Sync for ServiceMutex<T> {}

impl<T: Send + Default> ServiceMutex<T> {
    pub(crate) const fn new() -> Self {
        Self {
            state: AtomicU8::new(0),
            slot: UnsafeCell::new(MaybeUninit::uninit()),
        }
    }

    pub(crate) fn lock(&'static self) -> Result<MutexGuard<'static, T>, Error> {
        while self.state.load(Ordering::Acquire) != 2 {
            if self
                .state
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let m = Mutex::new(T::default()).map_err(|e| {
                    self.state.store(0, Ordering::Release);
                    Error(e.code())
                })?;
                unsafe { (*self.slot.get()).write(m) };
                self.state.store(2, Ordering::Release);
            } else {
                // Yield during first use, including to a lower priority initializer.
                Task::sleep_ms(5).map_err(|e| Error(e.code()))?;
            }
        }
        unsafe { (*self.slot.get()).assume_init_ref() }
            .lock_timeout(WAIT_FOREVER_MS)
            .map_err(|e| Error(e.code()))
    }
}
