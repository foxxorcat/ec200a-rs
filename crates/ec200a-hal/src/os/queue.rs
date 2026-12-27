//! Fixed-capacity value-copy message queue over `ql_rtos_queue_*`.

use core::marker::PhantomData;
use core::mem::MaybeUninit;
use core::ptr::null_mut;

use ec200a_sys::ffi::{
    ql_rtos_queue_create, ql_rtos_queue_delete, ql_rtos_queue_get_cnt, ql_rtos_queue_release,
    ql_rtos_queue_wait,
};

use super::{Error, WAIT_FOREVER_MS};

/// ThreadX message queue holding `capacity` messages of `T`.
///
/// `ql_rtos_queue_release/wait` take a buffer + size and the OSA layer copies
/// **`size_of::<T>()` bytes by value** into/out of the queue (no caller
/// pointers retained).  `T: Copy` makes the move-in/move-out semantics
/// explicit; `T` must be plain-old-data.
///
/// Limits (verified, `docs/abi/boot_abi.md` §6.6): `msg_size` ≤ 256 bytes
/// (`> 256` → `-6743`, [`Error::SIZE`]); OSA allocates
/// `(msg_size + 4) * max_msgs` bytes (ThreadX per-message word header), so the
/// usable depth is exactly `max_msgs`; `max_msgs` has no explicit upper bound.
/// The `size` argument of wait/release should equal the queue's `msg_size`
/// (this wrapper always passes `size_of::<T>()`).
pub struct Queue<T: Copy> {
    handle: *mut u8,
    capacity: usize,
    _marker: PhantomData<T>,
}

// SAFETY: messages are copied by value; sharing the queue across threads is
// safe when `T` itself is `Send` (no references into caller memory are kept).
unsafe impl<T: Copy + Send> Send for Queue<T> {}
// Message passing between threads is safe when `T` is `Send`; `T: Copy` only
// promises bitwise duplication (kept as the API bound).
unsafe impl<T: Copy + Send> Sync for Queue<T> {}

impl<T: Copy> Queue<T> {
    /// Create a queue with room for `capacity` messages of `T`.
    ///
    /// `size_of::<T>()` must be 1..=256 bytes (else the OS returns `-6743`,
    /// [`Error::SIZE`]); `capacity == 0` is rejected locally.
    pub fn new(capacity: usize) -> Result<Self, Error> {
        let msg_size = core::mem::size_of::<T>();
        if msg_size == 0 || capacity == 0 || capacity > u32::MAX as usize {
            return Err(Error::INVALID);
        }
        let mut handle: *mut u8 = null_mut();
        let rc = unsafe { ql_rtos_queue_create(&mut handle, msg_size as u32, capacity as u32) };
        Error::from_rc(rc)?;
        Ok(Self {
            handle,
            capacity,
            _marker: PhantomData,
        })
    }

    #[inline(always)]
    fn msg_size() -> u32 {
        core::mem::size_of::<T>() as u32
    }

    /// Raw OS handle.
    #[inline(always)]
    pub fn handle(&self) -> *mut u8 {
        self.handle
    }

    /// Configured capacity (messages).
    #[inline(always)]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Send `value`, blocking until there is room (forever, thread context).
    ///
    /// # Panics
    /// Panics only on an OS error; use [`try_send`](Self::try_send)/
    /// [`send_timeout`](Self::send_timeout) to handle a full queue.
    pub fn send(&self, value: T) -> Result<(), Error> {
        self.send_timeout(value, WAIT_FOREVER_MS)
    }

    /// Send `value`, waiting at most `timeout_ms` milliseconds for room.
    /// `Err` with [`Error::is_timeout`] when the queue stayed full.
    pub fn send_timeout(&self, value: T, timeout_ms: u32) -> Result<(), Error> {
        let buf = &value as *const T as *const u8;
        Error::from_rc(unsafe {
            ql_rtos_queue_release(self.handle, Self::msg_size(), buf, timeout_ms)
        })
    }

    /// Send `value` only if the queue has room (`Err(Error::TIMEOUT)` if full).
    #[inline]
    pub fn try_send(&self, value: T) -> Result<(), Error> {
        self.send_timeout(value, 0)
    }

    /// Receive the next message, blocking until one arrives (forever, thread
    /// context).
    ///
    /// # Panics
    /// Panics only on an OS error; use [`try_recv`](Self::try_recv)/
    /// [`recv_timeout`](Self::recv_timeout) to handle an empty queue.
    pub fn recv(&self) -> T {
        match self.recv_timeout(WAIT_FOREVER_MS) {
            Ok(v) => v,
            Err(_) => panic!("ec200a_hal::os: queue recv failed"),
        }
    }

    /// Receive a message, waiting at most `timeout_ms` milliseconds.
    /// `Err` with [`Error::is_timeout`] when the queue stayed empty.
    pub fn recv_timeout(&self, timeout_ms: u32) -> Result<T, Error> {
        let mut slot = MaybeUninit::<T>::uninit();
        let rc = unsafe {
            ql_rtos_queue_wait(
                self.handle,
                slot.as_mut_ptr() as *mut u8,
                Self::msg_size(),
                timeout_ms,
            )
        };
        Error::from_rc(rc)?;
        Ok(unsafe { slot.assume_init() })
    }

    /// Receive a message if one is already queued (`Err(Error::TIMEOUT)` if empty).
    #[inline]
    pub fn try_recv(&self) -> Result<T, Error> {
        self.recv_timeout(0)
    }

    /// Number of messages currently queued (`ql_rtos_queue_get_cnt(q, &cnt)`,
    /// writes `*(u32*)(q_ref + 16)`); `0` on error.  Non-blocking; the helper
    /// only validates pointers, so it is safe outside ISR too.
    #[inline]
    pub fn len(&self) -> usize {
        let mut c: u32 = 0;
        let rc = unsafe { ql_rtos_queue_get_cnt(self.handle, &mut c) };
        if rc == 0 { c as usize } else { 0 }
    }

    /// True when no message is queued.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T: Copy> Drop for Queue<T> {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = ql_rtos_queue_delete(self.handle);
            }
        }
    }
}
