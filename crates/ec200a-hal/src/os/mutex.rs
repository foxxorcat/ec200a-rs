//! Binary (non-recursive) OSA mutex + RAII guard over `ql_rtos_mutex_*`.

use core::cell::UnsafeCell;
use core::marker::PhantomData;
use core::ops::{Deref, DerefMut};
use core::ptr::null_mut;

use ec200a_sys::ffi::{
    ql_rtos_mutex_create, ql_rtos_mutex_delete, ql_rtos_mutex_lock, ql_rtos_mutex_try_lock,
    ql_rtos_mutex_unlock,
};

use super::{Error, WAIT_FOREVER_MS};

/// Mutex-protected value.
///
/// The OS object is an OSA mutex implemented like a **binary semaphore**
/// (`initial=1, max=1`; `ql_rtos_mutex_lock` shares its wait core `0x680AE54`
/// with `ql_rtos_semaphore_wait`, `unlock` shares `0x680AECE` with
/// `release`).  It is **not recursive**: locking again from the same task
/// blocks forever (use [`try_lock`](Self::try_lock)/[`lock_timeout`](Self::lock_timeout)).
/// The OS records no owner — any task could unlock — so the guard keeps
/// Rust-side discipline:
///
/// * Acquire only from a ThreadX thread context (never from an ISR).
/// * [`MutexGuard`] is `!Send`/`!Sync`: do **not** hold it across `.await`
///   (the executor may resume the task on another thread).
/// * `unlock` on an unlocked mutex returns `-1` ([`Error::INVALID`]).
/// * `Send`/`Sync` bounds follow `std`: `Mutex<T>: Send`/`Sync` iff `T: Send`.
pub struct Mutex<T: ?Sized> {
    handle: *mut u8,
    value: UnsafeCell<T>,
}

// SAFETY: the OS mutex serialises all access to `value`; `T: Send` is required
// to move/share the protected value across threads.
unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    /// Create a mutex protecting `value`.
    pub fn new(value: T) -> Result<Self, Error> {
        let mut handle: *mut u8 = null_mut();
        let rc = unsafe { ql_rtos_mutex_create(&mut handle) };
        Error::from_rc(rc)?;
        Ok(Self {
            handle,
            value: UnsafeCell::new(value),
        })
    }

    /// Consume the mutex and return the protected value (deletes the OS mutex).
    pub fn into_inner(self) -> T {
        let this = core::mem::ManuallyDrop::new(self);
        let value = unsafe { core::ptr::read(this.value.get()) };
        unsafe {
            let _ = ql_rtos_mutex_delete(this.handle);
        }
        value
    }
}

impl<T: ?Sized> Mutex<T> {
    #[inline(always)]
    fn raw_lock(&self, timeout_ms: u32) -> Result<(), Error> {
        Error::from_rc(unsafe { ql_rtos_mutex_lock(self.handle, timeout_ms) })
    }

    /// Acquire the mutex, blocking indefinitely (thread context only; a
    /// second `lock()` on the same thread blocks forever — non-recursive).
    ///
    /// # Panics
    /// Panics only on an OS error (e.g. called from an ISR, where a blocking
    /// lock is forbidden, or `-6737`).  Not usable from an ISR.
    pub fn lock(&self) -> MutexGuard<'_, T> {
        match self.raw_lock(WAIT_FOREVER_MS) {
            Ok(()) => MutexGuard::new(self),
            Err(_) => panic!("ec200a_hal::os: mutex lock failed"),
        }
    }

    /// Acquire the mutex, waiting at most `timeout_ms` milliseconds.
    /// Not acquired in time → `Err(Error::TIMEOUT)` (`-6711`, same code as a
    /// semaphore/queue timeout); ISR with non-zero timeout → `-6737`;
    /// `lock_timeout(0)` on a held mutex → `Err(Error::TIMEOUT)`.
    pub fn lock_timeout(&self, timeout_ms: u32) -> Result<MutexGuard<'_, T>, Error> {
        self.raw_lock(timeout_ms)?;
        Ok(MutexGuard::new(self))
    }

    /// Try to acquire the mutex without blocking (`None` if held elsewhere;
    /// the OS returns `-6711` on busy).  Passes `ticks = 0` straight to the
    /// kernel (`0x68483D0` only checks ISR when `ticks != 0`), so it is usable
    /// from an ISR as well.
    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        // ql_rtos_mutex_try_lock: 0 = acquired; any other code = not acquired.
        let rc = unsafe { ql_rtos_mutex_try_lock(self.handle) };
        if rc == 0 {
            Some(MutexGuard::new(self))
        } else {
            None
        }
    }

    /// Direct mutable access without locking (requires `&mut self`).
    #[inline]
    pub fn get_mut(&mut self) -> &mut T {
        // SAFETY: `&mut self` guarantees exclusive access.
        unsafe { &mut *self.value.get() }
    }
}

/// RAII lock token returned by [`Mutex::lock`]/[`Mutex::lock_timeout`]/
/// [`Mutex::try_lock`].  Unlocks in `Drop` (`ql_rtos_mutex_unlock`; `-1` is
/// ignored if the OS token was already released).
///
/// `!Send` + `!Sync` (the `PhantomData<*mut ()>`): the token stays on the
/// acquiring thread — never hold it across `.await`, never from an ISR.
pub struct MutexGuard<'a, T: ?Sized> {
    mutex: &'a Mutex<T>,
    _not_send: PhantomData<*mut ()>,
}

impl<'a, T: ?Sized> MutexGuard<'a, T> {
    #[inline(always)]
    fn new(mutex: &'a Mutex<T>) -> Self {
        Self {
            mutex,
            _not_send: PhantomData,
        }
    }
}

impl<T: ?Sized> Deref for MutexGuard<'_, T> {
    type Target = T;
    #[inline(always)]
    fn deref(&self) -> &T {
        unsafe { &*self.mutex.value.get() }
    }
}

impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.mutex.value.get() }
    }
}

impl<T: ?Sized> Drop for MutexGuard<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        unsafe {
            let _ = ql_rtos_mutex_unlock(self.mutex.handle);
        }
    }
}

impl<T: ?Sized> Drop for Mutex<T> {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = ql_rtos_mutex_delete(self.handle);
            }
        }
    }
}
