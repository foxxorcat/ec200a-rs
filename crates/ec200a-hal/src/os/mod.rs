//! `ec200a_hal::os` — safe, **zero-allocation** OS primitives over OSLO's
//! ThreadX / `ql_rtos_*` exports (BETA0002 / BETA0905).
//!
//! * Uses **only** `ec200a-sys` FFI: no `alloc`, no `embassy-*`, no global
//!   allocator (see `AGENTS.md`: lower-layer crates must stay heap-free).
//!   Lives in `ec200a-hal` (module `os`) so the workspace keeps 3 core crates;
//!   `ec200a-rt` must not depend on this module (`rt` calls `ec200a-sys`
//!   directly for its executor wake-up semaphore and tick clock).
//! * Every wrapper owns one OSA/ThreadX object created through its
//!   `ql_rtos_*_create` export and deletes it in `Drop`.
//! * Timeouts are **milliseconds** (`u32`): [`WAIT_FOREVER_MS`] = `0xFFFF_FFFF`,
//!   `0` = try.  The OS tick is 5 ms (`ql_rtos_get_systicks`), so a wait
//!   truncates ms → ticks by `/5` (1..4 ms behave as try; see
//!   `docs/abi/boot_abi.md` §6).
//!
//! | type | exported wrapper | verified ABI (§6.1/§6.6 of `docs/abi/boot_abi.md`) |
//! |---|---|---|
//! | [`Semaphore`] | counting semaphore; `init=0` → max `0xFFFF_FFFE`, `init!=0` → max `init` | `ql_rtos_semaphore_*` |
//! | [`Mutex`] / [`MutexGuard`] | binary mutual exclusion (OSA object `initial=1, max=1`; **not** recursive, no owner check in the OS); `!Send` guard | `ql_rtos_mutex_*` |
//! | [`Queue`] | fixed-capacity value-copy queue (`size_of::<T>()` bytes/msg) | `ql_rtos_queue_*` |
//! | [`Task`] | spawn/sleep/current/delete wrappers around a ThreadX thread | `ql_rtos_task_*` |
//! | [`block_on()`] | drive a future with no delayed wakes from a ThreadX thread with a stack-local semaphore + hand-written `RawWaker` | local `ql_rtos_semaphore_*` |
//!
//! ## Rules of use
//! * [`Mutex`]: **non-recursive** binary mutex (OSA implements it with the same
//!   code as a `init=1, max=1` semaphore — `ql_rtos_mutex_lock` shares
//!   `0x680AE54` with `ql_rtos_semaphore_wait`); re-locking from the same
//!   thread blocks/deadlocks.  The OS does not record an owner (any task can
//!   unlock), but `MutexGuard` is `!Send`/`!Sync` so Rust code releases on the
//!   acquiring thread; never hold it across `.await`.  `lock`/`lock_timeout(>0)`
//!   are forbidden in ISR (`-6737`); `try_lock` (`ticks=0`) passes through.
//!   `unlock` when already unlocked → `-1`.
//! * [`Queue`]: `T: Copy` — messages are copied by value into/out of the OS
//!   queue (`size_of::<T>()` bytes; OSA allocates `(msg_size+4)*max_msgs`);
//!   no pointers into caller memory are stored.  `msg_size` limit 256 bytes
//!   (`> 256` → `-6743`).
//! * [`block_on()`]: waker lifetime is bound to the call; only futures whose
//!   wake-ups happen before `block_on` returns (e.g. `embassy_time::Timer`)
//!   are supported.  It blocks the calling ThreadX thread (other tasks and the
//!   embassy executor keep running; the executor's time driver wakes timers).
//! * No wrapper may be created/called from `[app+0]`/`[app+4]` (before the OS
//!   runs); use them from `[app+8]` / application tasks.
pub mod block_on;
pub mod error;
pub mod mutex;
pub mod queue;
pub mod semaphore;
mod spawn;
pub mod task;

pub use crate::spawn_task;
pub use block_on::block_on;
pub use error::Error;
pub use mutex::{Mutex, MutexGuard};
pub use queue::Queue;
pub use semaphore::Semaphore;
pub use spawn::{SpawnError, TaskSlot};
pub use task::Task;

/// Wait forever for `wait`/`lock`/`send`/`recv` (milliseconds argument):
/// passed through to `ql_rtos_*` as `0xFFFF_FFFF`.
pub const WAIT_FOREVER_MS: u32 = 0xFFFF_FFFF;

/// Current OS tick (`ql_rtos_get_systicks`): **1 tick = 5 ms (200 Hz)**,
/// 32-bit, wraps after ~248.5 days.  Lock-free/ISR-safe inside OSLO.
#[inline(always)]
pub fn systicks() -> u32 {
    unsafe { ec200a_sys::ffi::ql_rtos_get_systicks() }
}
