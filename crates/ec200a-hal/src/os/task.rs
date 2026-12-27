//! ThreadX task helpers over `ql_rtos_task_*`.

use core::ptr::null_mut;

use ec200a_sys::ffi::{
    ql_rtos_task_create, ql_rtos_task_delete, ql_rtos_task_get_current_ref, ql_rtos_task_sleep_ms,
};

use super::Error;

/// Handle to a ThreadX thread created by [`Task::spawn`].
///
/// * `Drop` requests deletion of the referenced task **unless it is the
///   calling task itself** (a task never deletes itself implicitly; dropping
///   its own handle does nothing — use [`Task::delete`] on its own handle or
///   `ql_rtos_task_delete(NULL)` to self-delete).
/// * Deletion is **asynchronous**: the adapter posts an 8-byte command
///   `{self_flag, handle}` to the OSA task-command queue (`0x6B546CC`); an OSA
///   worker (not located statically) performs the actual delete later.  The
///   call itself returns 0 quickly (self-delete does one `sleep_s(0)` yield
///   before returning).
/// * The entry function is a plain `unsafe extern "C" fn(usize)` receiving the
///   spawn `arg` — no heap allocation is involved; share state through
///   `&'static` values/statics.
pub struct Task {
    handle: *mut u8,
}

// The handle is an opaque OS object; deleting it from another thread is an
// OS-level operation (see `docs/abi/boot_abi.md` §6.6 for the verified semantics).
unsafe impl Send for Task {}

impl Task {
    /// Create a ThreadX thread running `entry(arg)`.
    ///
    /// * `stack_size`: bytes; ≥ `0xC8` (200) after OSA alignment (smaller →
    ///   `-6740`); the pointer is rounded up to 4 bytes and 1..3 bytes are
    ///   reserved; the stack comes from the OSA/OSLO heap (not the APP heap).
    /// * `priority`: ThreadX priority (lower number = higher priority).  The
    ///   wrapper clamps to 252 (`min(prio, 0xFC)`) and the kernel adds 3
    ///   (`prio+3 >= 256` → `-6729`), so 0..=252 is accepted; 0..2 are the
    ///   OS-reserved band — use e.g. 100 like the main task.
    /// * `name`: NUL-terminated task name (`b"os_bg\0"`).
    ///
    /// Returns the task handle; `0` on success from the OS.
    pub fn spawn(
        entry: unsafe extern "C" fn(usize),
        arg: usize,
        stack_size: u32,
        priority: u32,
        name: &'static [u8],
    ) -> Result<Self, Error> {
        if name.last() != Some(&0) {
            return Err(Error::INVALID);
        }
        let mut handle: *mut u8 = null_mut();
        let rc = unsafe {
            ql_rtos_task_create(
                &mut handle,
                stack_size,
                priority,
                name.as_ptr(),
                Some(entry),
                arg as *mut u8,
            )
        };
        Error::from_rc(rc)?;
        Ok(Self { handle })
    }

    /// Raw OS handle (argument for `ql_rtos_task_delete` etc.).
    #[inline(always)]
    pub fn handle(&self) -> *mut u8 {
        self.handle
    }

    /// Opaque reference of the calling task (`ql_rtos_task_get_current_ref`),
    /// usable as a task handle; NULL when the caller is not an OSA task
    /// (`*out = [0x6B47A8C]`, or `*(u32*)(ref+44) <= 2` for system tasks).
    ///
    /// The OS export takes an **out pointer** (`int f(void **ref)`), verified
    /// via `0x06A53E8C -> 0x06A85AB2 -> 0x675ED70`.
    #[inline]
    pub fn current() -> *mut u8 {
        let mut r: *mut u8 = null_mut();
        unsafe {
            let _ = ql_rtos_task_get_current_ref(&mut r);
        }
        r
    }

    /// Sleep `ms` milliseconds in the calling task.
    ///
    /// OS tick = 5 ms: values `< 5` are clamped to 5; the wrapper divides by 5
    /// (1..4 ms → one tick).  Outside a task context the OS returns **+19**
    /// ([`Error::NOT_TASK`]).
    #[inline]
    pub fn sleep_ms(ms: u32) -> Result<(), Error> {
        let rc = unsafe { ql_rtos_task_sleep_ms(ms) };
        Error::from_rc(rc)
    }

    /// Request deletion of the task referenced by this handle and consume it.
    ///
    /// * Non-NULL handle: validated (`0x6A859FA`) then `{self=0, handle}` is
    ///   posted to the OSA worker; returns 0 (deletion is asynchronous).
    /// * Own handle (or `NULL` via the raw FFI): `{self=1, current_ref}` is
    ///   posted, one `sleep_s(0)` yield happens, returns 0; the OSA worker
    ///   removes the calling task later.
    pub fn delete(self) -> Result<(), Error> {
        let rc = unsafe { ql_rtos_task_delete(self.handle) };
        core::mem::forget(self);
        Error::from_rc(rc)
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != Task::current() {
            unsafe {
                let _ = ql_rtos_task_delete(self.handle);
            }
        }
    }
}
