//! Counting semaphore over `ql_rtos_semaphore_*` (BETA0905 OSLO).

use core::ptr::null_mut;

use ec200a_sys::ffi::{
    ql_rtos_semaphore_create, ql_rtos_semaphore_delete, ql_rtos_semaphore_release,
    ql_rtos_semaphore_wait,
};

use crate::{Error, WAIT_FOREVER_MS};

/// Owned ThreadX/OSA semaphore.  Deletes the OS object on drop.
///
/// `initial == 0` creates an "event/counting" semaphore with maximum count
/// `0xFFFF_FFFE` (repeated `release()` never fails); `initial != 0` creates a
/// semaphore whose maximum count equals `initial` (e.g. `new(1)` is binary —
/// a second `release()` returns [`Error::INVALID`]).
pub struct Semaphore {
    handle: *mut u8,
}

// The handle is an opaque OS object; all `ql_rtos_semaphore_*` calls are
// thread-safe (release is additionally ISR-safe).
unsafe impl Send for Semaphore {}
unsafe impl Sync for Semaphore {}

impl Semaphore {
    /// Create a semaphore with `initial` tokens (see type docs for max count).
    pub fn new(initial: u32) -> Result<Self, Error> {
        let mut handle: *mut u8 = null_mut();
        let rc = unsafe { ql_rtos_semaphore_create(&mut handle, initial) };
        Error::from_rc(rc)?;
        Ok(Self { handle })
    }

    /// Raw OS handle (for `__pender` / ISR-side release via [`release_raw`](Self::release_raw)).
    #[inline(always)]
    pub fn handle(&self) -> *mut u8 {
        self.handle
    }

    /// Wait up to `timeout_ms` **milliseconds** for a token (`0` = try,
    /// [`WAIT_FOREVER_MS`] = block).  OS tick is 5 ms: 1..4 ms behave as try.
    #[inline(always)]
    pub fn wait(&self, timeout_ms: u32) -> Result<(), Error> {
        Error::from_rc(unsafe { ql_rtos_semaphore_wait(self.handle, timeout_ms) })
    }

    /// Block until a token is available.
    #[inline(always)]
    pub fn wait_forever(&self) -> Result<(), Error> {
        self.wait(WAIT_FOREVER_MS)
    }

    /// Take a token only if one is immediately available (`Err(Error::TIMEOUT)`
    /// = none; also returned from an ISR where blocking is forbidden).
    #[inline(always)]
    pub fn try_wait(&self) -> Result<(), Error> {
        self.wait(0)
    }

    /// Release one token (`tx_semaphore_put`).  Non-blocking and ISR-safe.
    /// Returns [`Error::INVALID`] if the semaphore is already at its maximum.
    #[inline(always)]
    pub fn release(&self) -> Result<(), Error> {
        Error::from_rc(unsafe { ql_rtos_semaphore_release(self.handle) })
    }

    /// Release a token through a raw handle only (no `&self`): usable from
    /// `__pender`/ISR where only an `AtomicU32` handle is stored.  The caller
    /// must guarantee the handle belongs to a live semaphore.
    ///
    /// # Safety
    /// `handle` must be a live semaphore handle created by [`Semaphore::new`]
    /// that has not been dropped.
    #[inline(always)]
    pub unsafe fn release_raw(handle: *mut u8) -> Result<(), Error> {
        Error::from_rc(unsafe { ql_rtos_semaphore_release(handle) })
    }

}

impl Drop for Semaphore {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = ql_rtos_semaphore_delete(self.handle);
            }
        }
    }
}
