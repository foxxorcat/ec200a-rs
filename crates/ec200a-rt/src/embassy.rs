//! ThreadX-backed `embassy` runtime (crate feature `embassy`).
//!
//! Enabled only when a consumer turns on `ec200a-rt/embassy`; `examples/bringup`
//! does not use it and stays completely embassy-free.
//!
//! # Design
//!
//! * **Executor** — `embassy_executor::raw::Executor`.  Its pender
//!   (`__pender`) releases a ThreadX counting semaphore through
//!   `ql_rtos_semaphore_release` (`ec200a_sys::ffi`, ISR-safe, non-blocking);
//!   the main loop ([`run`]) polls the executor and then blocks in
//!   `ql_rtos_semaphore_wait` (called outside any critical section) for the
//!   next deadline or wake-up.  No bare `WFE` loop.
//! * **Time driver** — `embassy_time_driver::Driver` on the **ThreadX tick**
//!   read through `ql_rtos_get_systicks` (`ec200a_sys::ffi`,
//!   `*(u32*)0x06B47AB8`, read under an IRQ-disabled critical section;
//!   **1 tick = 5 ms**, 200 Hz).  The 32-bit
//!   tick count is extended to a monotonic 64-bit tick count (wrap after
//!   `2^32` ticks ≈ 248.5 days is therefore transparent) and multiplied by 5 to
//!   give the embassy tick: `TICK_HZ = 1_000` → **1 embassy tick = 1 ms**.
//!   Timers use 32 static slots. Only queue operations run with IRQ masked.
//!   [`next_deadline`] drains expired wakers and returns the next deadline.
//! * **Why not `[0xD4014090]`?**  That 32-bit free-running counter is readable
//!   from APP (MPU region 9 covers it) but its exact frequency is NOT settled
//!   statically: OBM's own second conversions use `/3_000_000` (6 h = 21600 s,
//!   2 h = 7200 s) while its µs delay loop implies ~3.25 MHz (26 MHz / 8) —
//!   i.e. ≈3.0–3.25 MHz, not 1 MHz.  Using it uncalibrated would fire every
//!   timeout 3× early, so the statically known 5 ms ThreadX tick is used here.
//!   (See `docs/abi/memory_map.md` §5 / `docs/abi/boot_abi.md` §6.2.)
//! * **Waiting** — after `poll()`, the loop computes
//!   `timeout_ms = max(next_deadline - now, 5)` (deadlines and `now` are in
//!   1 ms ticks; minimum 5 ms because the OS tick is 5 ms and
//!   `ql_rtos_semaphore_wait` truncates ms→ticks by /5; a 0 ms wait would be a
//!   try and busy-spin).  No timers → `0xFFFF_FFFF` = wait forever (woken by
//!   `__pender`).  `ql_rtos_semaphore_wait` takes **milliseconds**
//!   (`0` = try, `0xFFFF_FFFF` = forever, others ÷5 → ThreadX ticks).
//! * **Cross-thread wake-up (`ARMED_WAIT`)** — a background ThreadX thread
//!   (e.g. `ec200a_hal::os::block_on(Timer::...)`) can register a timer while the
//!   executor loop is blocked.  Before `sem.wait()` the loop publishes the
//!   deadline it is about to sleep until in `ARMED_WAIT` (`u64::MAX` when it
//!   waits forever), then **re-checks** the queue; `TimeDriver::schedule_wake`
//!   compares the new `at` against `ARMED_WAIT` and releases the wake-up
//!   semaphore (same effect as `__pender`) when the new timer is earlier.  See
//!   `docs/abi/boot_abi.md` §6.5 for the ordering proof.
//!
//! # Usage
//!
//! ```ignore
//! // in the application task (after the hand-off):
//! let rc = unsafe { ec200a_rt::embassy::init() };     // semaphore + executor
//! let spawner = ec200a_rt::embassy::spawner();
//! spawner.spawn(my_task().unwrap());
//! unsafe { ec200a_rt::embassy::run() };               // never returns
//! ```
//!
//! For `#[embassy_executor::main]` specify
//! `entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor"`.
//! It supplies the spawner and runs this same semaphore loop. Do not mix the
//! automatic entry and manual initialization paths.
//!
//! `#[embassy_executor::task]` functions and `embassy_time::Timer` need
//! `embassy-executor` and `embassy-time` (with `tick-hz-1_000`) in the
//! application crate.

use core::cell::{RefCell, UnsafeCell};
use core::mem::MaybeUninit;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use core::task::Waker;

use critical_section::Mutex as CsMutex;
use embassy_executor::raw::Executor as RawExecutor;
pub use embassy_executor::{Spawner, task};
use embassy_time_driver::Driver;

mod adapter;
pub use adapter::Executor;

use ec200a_sys::ffi::{
    ql_rtos_get_systicks, ql_rtos_semaphore_create, ql_rtos_semaphore_release,
    ql_rtos_semaphore_wait, ql_rtos_task_sleep_ms,
};

// ===========================================================================
// Time base: ThreadX tick via ql_rtos_get_systicks()
// ===========================================================================

/// Embassy tick rate: 1 tick = 1 ms (`embassy-time-driver/tick-hz-1_000`,
/// enabled by the `embassy` feature).
pub const TICK_HZ: u64 = 1_000;

/// Duration of one OS tick returned by `ql_rtos_get_systicks()`: 5 ms (200 Hz).
/// Evidence: `ql_rtos_task_sleep_ms` does `ms / 5`, `ql_rtos_semaphore_wait`
/// divides its ms timeout by 5 (except 0xFFFFFFFF / 0), i.e. ThreadX is
/// configured with a 5 ms tick.
pub const OS_TICK_MS: u64 = 5;

/// `QL_WAIT_FOREVER` for `ql_rtos_semaphore_wait` (milliseconds argument).
pub const WAIT_FOREVER_MS: u32 = 0xFFFF_FFFF;

/// `ql_rtos_get_systicks()`: `*(u32*)0x06B47AB8` read under an IRQ-disabled
/// critical section; wraps every `2^32 * 5 ms ≈ 248.5 days`; extended below.
#[inline(always)]
fn raw_systicks() -> u32 {
    // Direct `ql_rtos_get_systicks()`: the OS tick timer already runs after
    // the hand-off, and the read is lock-free / takes no OS calls, so it is
    // safe from any context.
    unsafe { ql_rtos_get_systicks() }
}

// A ThreadX semaphore release can immediately switch tasks. The generic
// Embassy queue invokes Waker::wake during expiry and eviction, while its
// caller still holds the lock. Separate those operations from notification.
const TIMER_CAPACITY: usize = 32;

struct Timer {
    at: u64,
    waker: Waker,
}

enum Next {
    Wake(Waker),
    Deadline(u64),
}

struct TimeInner {
    timers: [Option<Timer>; TIMER_CAPACITY],
    last_raw: u32,
    /// Monotonic time in embassy ticks (1 tick = 1 ms).
    ms: u64,
}

impl TimeInner {
    // Coalesce a task's timers to its earliest deadline. A full queue hands
    // the displaced task back to the caller for re-polling after unlock.
    fn schedule(&mut self, at: u64, waker: &Waker, pending: &mut Option<Timer>) -> Option<Timer> {
        let mut vacant = None;
        for (i, slot) in self.timers.iter_mut().enumerate() {
            match slot {
                Some(t) if t.waker.will_wake(waker) => {
                    t.at = t.at.min(at);
                    return None;
                }
                None if vacant.is_none() => vacant = Some(i),
                _ => {}
            }
        }
        let index = vacant.unwrap_or(TIMER_CAPACITY - 1);
        core::mem::replace(&mut self.timers[index], pending.take())
    }

    // Move one due waker out at a time. No callback, allocation or array of
    // deferred callbacks on the caller's stack. Recheck after each wake.
    #[inline(never)]
    fn next_expiration(&mut self, now: u64) -> Next {
        let mut next = u64::MAX;
        for slot in &mut self.timers {
            if let Some(t) = slot {
                if t.at <= now {
                    return Next::Wake(slot.take().unwrap().waker);
                }
                next = next.min(t.at);
            }
        }
        Next::Deadline(next)
    }
}

/// Time driver + timer queue.  `embassy_time_driver::time_driver_impl!` below
/// exports `_embassy_time_now` / `_embassy_time_schedule_wake` for it.
struct TimeDriver {
    inner: CsMutex<RefCell<TimeInner>>,
}

impl TimeDriver {
    const fn new() -> Self {
        Self {
            inner: CsMutex::new(RefCell::new(TimeInner {
                timers: [const { None }; TIMER_CAPACITY],
                last_raw: 0,
                ms: 0,
            })),
        }
    }

    /// Advance the 64-bit millisecond accumulator from the 32-bit OS tick
    /// counter (wrap-safe: only the `wrapping_sub` delta is added).
    /// Caller must hold the critical section (the `RefCell` borrow guarantees it).
    fn now_locked(inner: &mut TimeInner) -> u64 {
        let raw = raw_systicks();
        let delta_ticks = raw.wrapping_sub(inner.last_raw);
        inner.last_raw = raw;
        inner.ms = inner.ms.wrapping_add((delta_ticks as u64) * OS_TICK_MS);
        inner.ms
    }
}

impl Driver for TimeDriver {
    fn now(&self) -> u64 {
        critical_section::with(|cs| {
            let mut inner = self.inner.borrow(cs).borrow_mut();
            Self::now_locked(&mut inner)
        })
    }

    fn schedule_wake(&self, at: u64, waker: &Waker) {
        // Cloning and dropping a Waker can also invoke user code. Keep the
        // unused clone outside the closure when a registration coalesces.
        let mut pending = Some(Timer {
            at,
            waker: waker.clone(),
        });
        let displaced = critical_section::with(|cs| {
            self.inner
                .borrow(cs)
                .borrow_mut()
                .schedule(at, waker, &mut pending)
        });
        drop(pending);
        if let Some(timer) = displaced {
            timer.waker.wake();
        }
        let _ = next_deadline();
        // The queue is published before comparing with the executor's
        // armed sleep. run() rechecks the queue after its matching store.
        if at < ARMED_WAIT.load(Ordering::Acquire) {
            pender(null_mut());
        }
    }
}

embassy_time_driver::time_driver_impl!(static DRIVER: TimeDriver = TimeDriver::new());

/// Current monotonic time in embassy ticks (1 tick = 1 ms, 5 ms granularity).
#[inline]
pub fn now_ticks() -> u64 {
    embassy_time_driver::now()
}

/// Drain expired timers (waking their wakers) and return the next deadline in
/// ticks, or `u64::MAX` when no timer is scheduled.
#[inline(never)]
pub fn next_deadline() -> u64 {
    loop {
        let next = critical_section::with(|cs| {
            let mut inner = DRIVER.inner.borrow(cs).borrow_mut();
            let now = TimeDriver::now_locked(&mut inner);
            inner.next_expiration(now)
        });
        match next {
            Next::Wake(waker) => waker.wake(),
            Next::Deadline(at) => return at,
        }
    }
}

// ===========================================================================
// Executor + pender semaphore
// ===========================================================================

/// `raw::Executor` is `!Sync` and its constructor is not `const`; we place it in
/// a `MaybeUninit` cell initialised once by [`init`] and only ever touch it
/// from the application task (single executor thread).
struct ExecutorCell(UnsafeCell<MaybeUninit<RawExecutor>>);
// SAFETY: initialised once before use by `init()`; `poll()`/`spawner()` are
// only called from the application task; `__pender` never touches the cell.
unsafe impl Sync for ExecutorCell {}

static EXECUTOR: ExecutorCell = ExecutorCell(UnsafeCell::new(MaybeUninit::uninit()));

/// ThreadX semaphore handle used as the executor's wake-up source (`0` = not
/// created yet).  Stored as `u32` for atomic access from `__pender`.
static PEND_SEM: AtomicU32 = AtomicU32::new(0);

/// Deadline (extended millisecond ticks, same coordinate as [`Driver::now`])
/// that the main loop has committed to sleep until, or `u64::MAX` when it is
/// about to wait with no timer (forever).  The main loop stores it before
/// `sem.wait()`; `TimeDriver::schedule_wake` (which may run on another
/// ThreadX thread) loads it and releases the wake-up semaphore when a newly
/// scheduled timer is earlier, so the loop recomputes its timeout instead of
/// sleeping past the new deadline.  The sentinel `u64::MAX` ("armed to wait
/// forever") is written by [`init`] before the wake-up semaphore is published;
/// the static itself is zero-initialised so it stays in `.bss` (the image
/// keeps an empty `.data`, checked by `check_image.py` L3).
static ARMED_WAIT: AtomicU64 = AtomicU64::new(0);

/// Owning handle (raw `ql_rtos_semaphore_create` handle) of the wake-up
/// semaphore for the executor loop.  Only the application task touches this
/// cell; `__pender` goes through the atomic handle mirror above and
/// `ql_rtos_semaphore_release` (ISR-safe).
struct PenderSem(UnsafeCell<Option<*mut u8>>);
// SAFETY: written once in `init()` before any `__pender`/`run` access; `run`
// only reads the handle; `__pender` never touches this cell.
unsafe impl Sync for PenderSem {}
static PEND_SEM_OBJ: PenderSem = PenderSem(UnsafeCell::new(None));

/// `__pender` — called by the embassy executor (from any context: task, or
/// synchronously inside `poll()` when a waker fires).  It only releases the
/// ThreadX semaphore; the actual `poll()` happens in [`run`] (never reentrant).
#[unsafe(export_name = "__pender")]
fn pender(_context: *mut ()) {
    let h = PEND_SEM.load(Ordering::Acquire);
    if h != 0 {
        // ISR-safe, but in task context a put may preempt immediately.
        // Callers must have released any IRQ-masking critical section.
        unsafe {
            let _ = ql_rtos_semaphore_release(h as *mut u8);
        }
    }
}

fn executor() -> &'static RawExecutor {
    // SAFETY: `init()` wrote the `Executor` into the cell before any use.
    unsafe { &*(*EXECUTOR.0.get()).as_ptr() }
}

/// Initialise the ThreadX-backed embassy runtime.
///
/// Creates the wake-up semaphore (`initial_count = 0` → maximum count is
/// effectively `0xFFFF_FFFF`-1, so repeated `__pender` releases never fail
/// with "at max"). Returns zero or the semaphore creation error.
/// # Safety
/// Call once from the application task before spawning or calling [`run`].
/// Never mix manual initialization with the `embassy_executor::main` adapter.
pub unsafe fn init() -> i32 {
    let mut handle: *mut u8 = null_mut();
    let rc = unsafe { ql_rtos_semaphore_create(&mut handle, 0) };
    if rc != 0 {
        return rc;
    }
    unsafe {
        // publish the owning handle first, then the atomic mirror used by __pender
        *PEND_SEM_OBJ.0.get() = Some(handle);
    }
    // Arm "no timer / wait forever" before `__pender` can see a live handle:
    // a timer scheduled before the first `run()` wait then compares earlier
    // than u64::MAX and wakes the loop through `pender`.
    ARMED_WAIT.store(u64::MAX, Ordering::Release);
    PEND_SEM.store(handle as u32, Ordering::Release);
    unsafe {
        (*EXECUTOR.0.get()).write(RawExecutor::new(null_mut()));
    }
    0
}

/// A `Spawner` for the application executor (use it to spawn
/// `#[embassy_executor::task]` tasks). Only on the initializing thread after
/// successful `init`. For another thread pass `Spawner::make_send()` instead.
#[inline]
pub fn spawner() -> Spawner {
    adapter::check_owner();
    executor().spawner()
}

/// # Safety
/// Run only on the owning application task after successful [`init`].
/// ```text
/// loop {
///     executor.poll();                  // run ready tasks (may schedule timers / wake pender)
///     next = next_deadline();           // wake expired timers, get next deadline (ms ticks)
///     now  = now_ticks();
///     if next <= now { continue; }      // something is due: poll again without blocking
///     wait_ms = max(next - now, 5)      // 1 ms ticks; min 5 ms = one OS tick (wait /5)
///               or WAIT_FOREVER when no timers
///     ARMED_WAIT.store(next);           // publish the deadline we are about to sleep until
///     if next_deadline() != next { continue; }   // re-check: a timer arrived/was due
///     ql_rtos_semaphore_wait(sem, wait_ms);   // blocks OUTSIDE critical section
/// }
/// ```
pub unsafe fn run() -> ! {
    // SAFETY: `init()` stored the owning semaphore handle before any call to
    // `run()`.
    let sem: *mut u8 = match unsafe { (*PEND_SEM_OBJ.0.get()).as_ref() } {
        Some(handle) => *handle,
        None => {
            // `init()` was not called / failed: do not spin, just idle.
            loop {
                let _ = unsafe { ql_rtos_task_sleep_ms(1000) };
            }
        }
    };
    loop {
        // 1) poll ready tasks
        unsafe {
            executor().poll();
        }

        // 2) let the time driver wake expired timers and get the next deadline
        let now = now_ticks();
        let next = next_deadline();
        if next != u64::MAX && next <= now {
            // Timers were due and just woken; poll again immediately.
            continue;
        }

        // 3) compute the wait in milliseconds (ql_rtos_semaphore_wait unit)
        let timeout_ms: u32 = if next == u64::MAX {
            WAIT_FOREVER_MS
        } else {
            // next - now is in 1 ms ticks; OS tick is 5 ms and the wait wrapper
            // truncates ms -> ticks (x/5), so never ask for less than 5 ms and
            // never wake early.
            let delta_ms = next - now;
            let want = if delta_ms < OS_TICK_MS {
                OS_TICK_MS
            } else {
                delta_ms
            };
            if want > (WAIT_FOREVER_MS - 1) as u64 {
                WAIT_FOREVER_MS
            } else {
                want as u32
            }
        };

        // 4) publish the deadline we are about to sleep until, then re-check
        //    the queue before blocking.  Ordering (see docs/abi/boot_abi.md §6.5):
        //    * store(Release) -> schedule_wake's load(Acquire): a timer
        //      enqueued after the store is seen by schedule_wake, which then
        //      calls pender() if it is earlier than `next`;
        //    * a timer enqueued before the store is seen by the re-check
        //      below (both take the time driver critical section), so its
        //      earlier deadline makes us `continue` instead of sleeping.
        //    `next2 != next` also catches a timer that expired in between
        //    (its waker was just woken, so polling again is due) or an earlier
        //    timer: either way recompute/re-poll rather than sleep on stale
        //    `next`.
        ARMED_WAIT.store(next, Ordering::Release);
        let next2 = next_deadline();
        if next2 != next {
            continue;
        }

        // 5) block until woken by __pender (semaphore release) or timeout.
        //    Called outside any critical section (may sleep in ThreadX).
        let _ = unsafe { ql_rtos_semaphore_wait(sem, timeout_ms) };
    }
}
