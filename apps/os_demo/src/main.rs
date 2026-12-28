//! `os_demo` — EC200A OS-primitives demo (BETA0002 / BETA0905).
//!
//! **Zero-alloc** (`no_std`, no `#[global_allocator]`, no `alloc` crate):
//! exercises the `ec200a_hal::os` wrappers over OSLO's ThreadX/`ql_rtos_*` exports
//! while the main thread keeps running the embassy executor.
//!
//! * Background ThreadX thread ([`os_bg_entry`], spawned with
//!   [`ec200a_hal::os::Task::spawn`]):
//!   - contends with the main thread on `Mutex<u32>` (lock → increment → unlock),
//!     then sends the new value through `Queue<u32>` (value-copy, 16 slots);
//!   - calls [`ec200a_hal::os::block_on`] on `embassy_time::Timer::after_millis(200)`
//!     to prove cross-thread `block_on` with the embassy time driver (the waker
//!     is a stack-local semaphore released by the time driver);
//!   - counts completed `block_on` iterations in `block_on_cnt`.
//! * Main thread: embassy executor with two async tasks:
//!   - [`stats_task`]: every 100 ms takes the mutex, increments and sends a
//!     value through the queue, drains the queue (counting `queue_rx`), and
//!     every second prints `os stats: mutex_val=.. queue_rx=.. block_on_cnt=..`
//!     on the USB REPL port 3;
//!   - [`command_task`]: async port-3 RX poll — `PING` → `PONG`,
//!     `STATS` → print stats now, `BOOT` → soft download mode
//!     (`ec200a_hal::download::enter_download`).
//!
//! Invariants checked on the wire: every increment is followed by one queue
//! send, so `mutex_val >= queue_rx` (difference = messages still queued),
//! `block_on_cnt` grows ≈5/s, `mutex_val` grows ≈15/s (10 main + 5 background).

#![no_std]
#![no_main]

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU32, Ordering};

use ec200a_hal::os::{Mutex, Queue, Task, block_on};
use ec200a_hal::{download, port3};
use ec200a_rt::embassy;
use ec200a_sys::diag;

use embassy_time::Timer;

/// Queue capacity (messages); 16 slots is plenty for ~15 msg/s + 10 Hz drain.
const QUEUE_CAP: usize = 16;
/// Background thread stack: 8 KiB (ThreadX/OSA allocates it; app heap untouched).
const BG_STACK: u32 = 0x2000;
/// Background thread priority: same level as the main application task (100),
/// so both threads run and genuinely contend on the mutex.
const BG_PRIO: u32 = 100;
/// Background loop period (`block_on(Timer::after_millis(200))`).
const BG_BLOCK_MS: u64 = 200;

// ===========================================================================
// Shared state (created once in rust_main before any thread/task touches it)
// ===========================================================================

struct Shared {
    /// Contended counter (main thread + background thread).
    mutex: Mutex<u32>,
    /// Values handed from producers to the main-thread consumer.
    queue: Queue<u32>,
    /// Increments done by the main thread.
    main_adds: AtomicU32,
    /// Increments done by the background thread.
    bg_adds: AtomicU32,
    /// Successful queue sends (both producers).
    queue_tx: AtomicU32,
    /// Messages received by the main-thread consumer.
    queue_rx: AtomicU32,
    /// Completed `block_on(Timer::after_millis(200))` calls in the background thread.
    block_on_cnt: AtomicU32,
    /// Last received value (diagnostic).
    last_rx: AtomicU32,
}

struct SharedCell(UnsafeCell<MaybeUninit<Shared>>);
// SAFETY: written exactly once by `rust_main` before spawning the background
// thread / executor tasks; afterwards only accessed through `&Shared` (interior
// mutability is provided by `Mutex`/`Queue`/atomics).
unsafe impl Sync for SharedCell {}
static SHARED: SharedCell = SharedCell(UnsafeCell::new(MaybeUninit::uninit()));

/// Access the initialised shared state.
///
/// # Safety
/// Only call after `rust_main` wrote `SHARED` (background thread and executor
/// tasks start after that).
fn shared() -> &'static Shared {
    unsafe { (*SHARED.0.get()).assume_init_ref() }
}

// ===========================================================================
// Tiny no-alloc line builder (decimal u32 + ASCII chunks)
// ===========================================================================

fn push_str(buf: &mut [u8], n: &mut usize, s: &[u8]) {
    let take = core::cmp::min(s.len(), buf.len() - *n);
    buf[*n..*n + take].copy_from_slice(&s[..take]);
    *n += take;
}

fn push_u32(buf: &mut [u8], n: &mut usize, mut v: u32) {
    let mut tmp = [0u8; 10];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    push_str(buf, n, &tmp[i..]);
}

// ===========================================================================
// Statistics line / command dispatch (port 3)
// ===========================================================================

/// Print one stats line on port 3 (also used by the `STATS` command).
///
/// Fields: `mutex_val` (contended counter), `queue_rx` (messages consumed by
/// the main thread), `block_on_cnt` (completed background `block_on(Timer)`
/// calls), plus `queue_tx`, `main_adds`, `bg_adds`, `pending` (= queue len) and
/// `last_rx`.
fn print_stats() {
    let sh = shared();
    let mutex_val = {
        let g = sh.mutex.lock();
        *g
    };
    let queue_rx = sh.queue_rx.load(Ordering::Relaxed);
    let block_on_cnt = sh.block_on_cnt.load(Ordering::Relaxed);
    let queue_tx = sh.queue_tx.load(Ordering::Relaxed);
    let main_adds = sh.main_adds.load(Ordering::Relaxed);
    let bg_adds = sh.bg_adds.load(Ordering::Relaxed);
    let pending = sh.queue.len();
    let last_rx = sh.last_rx.load(Ordering::Relaxed);

    let mut buf = [0u8; 192];
    let mut n = 0usize;
    push_str(&mut buf, &mut n, b"os stats: mutex_val=");
    push_u32(&mut buf, &mut n, mutex_val);
    push_str(&mut buf, &mut n, b" queue_rx=");
    push_u32(&mut buf, &mut n, queue_rx);
    push_str(&mut buf, &mut n, b" block_on_cnt=");
    push_u32(&mut buf, &mut n, block_on_cnt);
    push_str(&mut buf, &mut n, b" queue_tx=");
    push_u32(&mut buf, &mut n, queue_tx);
    push_str(&mut buf, &mut n, b" main_adds=");
    push_u32(&mut buf, &mut n, main_adds);
    push_str(&mut buf, &mut n, b" bg_adds=");
    push_u32(&mut buf, &mut n, bg_adds);
    push_str(&mut buf, &mut n, b" pending=");
    push_u32(&mut buf, &mut n, pending as u32);
    push_str(&mut buf, &mut n, b" last_rx=");
    push_u32(&mut buf, &mut n, last_rx);
    push_str(&mut buf, &mut n, b"\r\n");
    unsafe {
        let _ = port3::write_all(&buf[..n]);
    }
}

#[inline]
unsafe fn put(s: &str) {
    let _ = unsafe { port3::write_all(s.as_bytes()) };
}

fn is_token(c: &[u8]) -> bool {
    c == b"PING" || c == b"STATS" || c == b"BOOT"
}

/// Handle one REPL command (already stripped of CR/LF).
unsafe fn dispatch(cmd: &[u8]) {
    let mut c = cmd;
    while let Some((&last, rest)) = c.split_last() {
        if last == b' ' || last == b'\t' || last == b'\r' {
            c = rest;
        } else {
            break;
        }
    }
    if c.is_empty() {
        return;
    }
    unsafe {
        if c == b"PING" {
            put("PONG\r\n");
        } else if c == b"STATS" {
            print_stats();
        } else if c == b"BOOT" {
            download::enter_download();
        } else {
            put("ERR unknown command (PING|STATS|BOOT)\r\n");
        }
    }
}

// ===========================================================================
// Background ThreadX thread: mutex + queue producer, cross-thread block_on
// ===========================================================================

/// # Safety
/// Start one background producer after publishing SHARED and initializing
/// the Embassy time driver. The shared queue and mutex must outlive the task.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_bg_entry(_arg: usize) {
    let sh = shared();
    loop {
        // (a) contend on the mutex with the main thread, then hand the new
        //     value to the main-thread consumer through the value-copy queue
        //     (unlock before the queue send so a full queue never blocks the
        //     mutex).
        let value = {
            let mut g = sh.mutex.lock();
            *g = g.wrapping_add(1);
            *g
        };
        sh.bg_adds.fetch_add(1, Ordering::Relaxed);
        if sh.queue.send(value).is_ok() {
            sh.queue_tx.fetch_add(1, Ordering::Relaxed);
        }

        // (b) cross-thread block_on: a local semaphore + RawWaker drive the
        //     embassy-time Timer; the time driver (main-thread executor loop)
        //     wakes it after 200 ms.
        block_on(Timer::after_millis(BG_BLOCK_MS));
        sh.block_on_cnt.fetch_add(1, Ordering::Relaxed);
    }
}

// ===========================================================================
// Main-thread embassy tasks
// ===========================================================================

#[embassy_executor::task]
async fn stats_task() {
    let mut tick: u32 = 0;
    loop {
        Timer::after_millis(100).await;

        // Main-thread side of the mutex contention: lock → increment → unlock.
        let value = {
            let mut g = shared().mutex.lock();
            *g = g.wrapping_add(1);
            *g
        };
        shared().main_adds.fetch_add(1, Ordering::Relaxed);
        if shared().queue.send(value).is_ok() {
            shared().queue_tx.fetch_add(1, Ordering::Relaxed);
        }

        // Drain what the background thread (and this task) produced.
        let mut drained = 0u32;
        while drained < QUEUE_CAP as u32 {
            match shared().queue.try_recv() {
                Ok(x) => {
                    shared().last_rx.store(x, Ordering::Relaxed);
                    shared().queue_rx.fetch_add(1, Ordering::Relaxed);
                    drained += 1;
                }
                Err(_) => break,
            }
        }

        tick = tick.wrapping_add(1);
        if tick.is_multiple_of(10) {
            print_stats();
        }
    }
}

#[embassy_executor::task]
async fn command_task() {
    let mut cmd = [0u8; 48];
    let mut n = 0usize;
    let mut tmp = [0u8; 32];

    loop {
        Timer::after_millis(10).await;

        let mut rounds = 0u32;
        while rounds < 8 {
            let avail = unsafe { port3::rx_len() };
            if avail <= 0 {
                break;
            }
            let want = if avail > 32 { 32usize } else { avail as usize };
            let got = unsafe { port3::read(&mut tmp[..want]) };
            if got <= 0 {
                break;
            }
            let mut i = 0usize;
            while i < got as usize {
                let b = tmp[i];
                i += 1;
                if b == b'\r' || b == b'\n' {
                    if n > 0 {
                        unsafe { dispatch(&cmd[..n]) };
                        n = 0;
                    }
                    continue;
                }
                if n < cmd.len() {
                    cmd[n] = b;
                    n += 1;
                }
                // Also accept a bare token without CR/LF.
                if is_token(&cmd[..n]) {
                    unsafe { dispatch(&cmd[..n]) };
                    n = 0;
                } else if n == cmd.len() {
                    n = 0;
                    unsafe { put("ERR command too long\r\n") };
                }
            }
            rounds += 1;
        }
    }
}

// ===========================================================================
// Application task entry (called by ec200a-rt's `[app+8]` task creation)
// ===========================================================================

/// Never-reset idle loop for init failures (records the error in diag first).
fn idle() -> ! {
    loop {
        let _ = Task::sleep_ms(1000);
    }
}

/// # Safety
/// The runtime must call this once on the APP thread after OSLO hand-off,
/// with interrupts enabled and exclusive access to Port3 initialization.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_main(_arg: usize) {
    unsafe {
        // 1) USB REPL port 3: force TX gate, open
        let gate_before = port3::enable_tx();
        let open_rc = port3::open();
        diag::write(diag::OFF_GATE_BEFORE, gate_before as u32);
        diag::write(diag::OFF_OPEN_RC, open_rc as u32);

        // 2) OS primitives (must be created after the hand-off — we are in the
        //    `[app+8]` ThreadX task context here).
        let mutex = match Mutex::new(0u32) {
            Ok(m) => m,
            Err(e) => {
                diag::write(diag::OFF_TASK_RC, e.code() as u32);
                idle();
            }
        };
        let queue = match Queue::<u32>::new(QUEUE_CAP) {
            Ok(q) => q,
            Err(e) => {
                diag::write(diag::OFF_TASK_RC, e.code() as u32);
                idle();
            }
        };
        SHARED.0.get().write(MaybeUninit::new(Shared {
            mutex,
            queue,
            main_adds: AtomicU32::new(0),
            bg_adds: AtomicU32::new(0),
            queue_tx: AtomicU32::new(0),
            queue_rx: AtomicU32::new(0),
            block_on_cnt: AtomicU32::new(0),
            last_rx: AtomicU32::new(0),
        }));

        // 3) ThreadX-backed embassy runtime for the main-thread executor
        let rc = embassy::init();
        if rc != 0 {
            diag::write(diag::OFF_TASK_RC, rc as u32);
            idle();
        }

        // 4) Background ThreadX thread: mutex/queue producer + block_on(Timer)
        let bg = match Task::spawn(os_bg_entry, 0, BG_STACK, BG_PRIO, b"os_bg\0") {
            Ok(t) => t,
            Err(e) => {
                diag::write(diag::OFF_TASK_RC, e.code() as u32);
                idle();
            }
        };

        // 5) Main-thread async tasks
        let spawner = embassy::spawner();
        match stats_task() {
            Ok(token) => spawner.spawn(token),
            Err(_) => {
                diag::write(diag::OFF_TASK_RC, 0xE001);
            }
        }
        match command_task() {
            Ok(token) => spawner.spawn(token),
            Err(_) => {
                diag::write(diag::OFF_TASK_RC, 0xE002);
            }
        }

        // 6) Executor main loop (never returns); `bg` stays alive for the
        //    lifetime of the program (its handle is intentionally never dropped).
        let _bg = bg;
        embassy::run();
    }
}
