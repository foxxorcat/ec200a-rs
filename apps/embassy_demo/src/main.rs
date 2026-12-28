//! `embassy_demo` — EC200A `no_std + alloc` + embassy runtime demo
//! (BETA0002 / BETA0905 base).
//!
//! ThreadX-backed embassy executor (`ec200a_rt::embassy`, feature `embassy`):
//! two concurrent async tasks run on the raw executor; the pender releases a
//! ThreadX semaphore and the main loop blocks in `ql_rtos_semaphore_wait`.
//! Time base: `ql_rtos_get_systicks()` (ThreadX tick = 5 ms, 200 Hz) extended
//! to 64 bits and scaled to 1 ms embassy ticks -> timers have 5 ms granularity.
//!
//! * [`heartbeat_task`] — every 1 s (`Timer::after_secs(1)`; actual period
//!   1000..1005 ms because the OS tick is 5 ms) prints the tick, the measured
//!   elapsed time and a dynamic-allocation self-test (`alloc::format!`) on the
//!   USB REPL port 3.
//! * [`command_task`] — asynchronously polls port-3 RX: `PING` -> `PONG`,
//!   `MEM` -> heap start/end/total/used/free bytes, `BOOT` -> soft download
//!   mode (`ec200a_hal::download::enter_download`).
//!
//! The heap is owned **only** by this application: `#[global_allocator]`
//! `LlffHeap` over `ec200a_rt::heap_region()` = `[__heap_start, 0x07470000)`.

#![no_std]
#![no_main]

extern crate alloc;

use core::sync::atomic::{AtomicUsize, Ordering};

use alloc::format;
use alloc::string::String;

use ec200a_hal::{download, port3};
use ec200a_rt::embassy;
use ec200a_sys::diag;
use ec200a_sys::ffi::ql_rtos_task_sleep_ms;

use embassy_time::{Instant, Timer};
use embedded_alloc::LlffHeap;

// ===========================================================================
// Heap: application-owned `#[global_allocator]` over the runtime heap region
// ===========================================================================

#[global_allocator]
static HEAP: LlffHeap = LlffHeap::empty();

static HEAP_START: AtomicUsize = AtomicUsize::new(0);
static HEAP_TOTAL: AtomicUsize = AtomicUsize::new(0);

// ===========================================================================
// Port-3 helpers / command line buffer
// ===========================================================================

const CMD_CAP: usize = 48;

#[inline]
unsafe fn put(s: &str) {
    let _ = unsafe { port3::write_all(s.as_bytes()) };
}

fn is_token(c: &[u8]) -> bool {
    c == b"PING" || c == b"MEM" || c == b"BOOT"
}

/// Handle one REPL command (already stripped of CR/LF).
unsafe fn dispatch(cmd: &[u8]) {
    // trim trailing spaces/tabs/CR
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
        } else if c == b"MEM" {
            let start = HEAP_START.load(Ordering::Relaxed);
            let total = HEAP_TOTAL.load(Ordering::Relaxed);
            let used = HEAP.used();
            let free = HEAP.free();
            let msg = format!(
                "MEM start={:#010x} end={:#010x} total={} used={} free={}\r\n",
                start,
                start + total,
                total,
                used,
                free
            );
            put(msg.as_str());
        } else if c == b"BOOT" {
            download::enter_download();
        } else {
            put("ERR unknown command (PING|MEM|BOOT)\r\n");
        }
    }
}

// ===========================================================================
// Task A: heartbeat every second + dynamic allocation test
// ===========================================================================

#[embassy_executor::task]
async fn heartbeat_task() {
    let start = Instant::now();
    let mut tick: u32 = 1;
    loop {
        Timer::after_secs(1).await;

        // measured elapsed time since the task started (1 ms ticks; 5 ms granularity)
        let elapsed_ms = start.elapsed().as_millis();

        // dynamic allocation self-test: build a String on the heap, verify it, free it
        let probe: String = format!("heap-probe-#{}", tick);
        let probe_ok = probe.starts_with("heap-probe-#") && probe.len() > "heap-probe-#".len();
        let probe_len = probe.len();
        drop(probe);

        let line = format!(
            "pure rust alive #{} tick={} elapsed_ms={} alloc_len={} probe_ok={} heap_used={} heap_free={}\r\n",
            tick,
            tick,
            elapsed_ms,
            probe_len,
            probe_ok,
            HEAP.used(),
            HEAP.free()
        );
        unsafe {
            put(line.as_str());
        }
        tick = tick.wrapping_add(1);
    }
}

// ===========================================================================
// Task B: command shell (async RX polling on port 3)
// ===========================================================================

#[embassy_executor::task]
async fn command_task() {
    let mut cmd = [0u8; CMD_CAP];
    let mut n = 0usize;
    let mut tmp = [0u8; 32];

    loop {
        // async yield: let the executor run other tasks / sleep until the next
        // timer; RX is polled at ~10 ms intervals.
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
                if n < CMD_CAP {
                    cmd[n] = b;
                    n += 1;
                }
                // Also accept a bare token without CR/LF (e.g. host sends "PING").
                if is_token(&cmd[..n]) {
                    unsafe { dispatch(&cmd[..n]) };
                    n = 0;
                } else if n == CMD_CAP {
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

/// # Safety
/// The runtime must call this once on the APP thread after OSLO hand-off,
/// with interrupts enabled and exclusive access to Port3 initialization.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_main(_arg: usize) {
    unsafe {
        // 1) USB REPL port 3: force TX gate, open (gate0/open rc -> retained diag)
        let gate_before = port3::enable_tx();
        let open_rc = port3::open();
        diag::write(diag::OFF_GATE_BEFORE, gate_before as u32);
        diag::write(diag::OFF_OPEN_RC, open_rc as u32);

        // 2) heap: take the whole runtime-exported region
        //    [__heap_start, 0x07470000) (8-byte aligned, below OSLO data @0x07480000)
        let (start, size) = ec200a_rt::heap_region();
        HEAP_START.store(start as usize, Ordering::Relaxed);
        HEAP_TOTAL.store(size, Ordering::Relaxed);
        HEAP.init(start as usize, size);

        // 3) ThreadX-backed embassy runtime: semaphore + raw executor + 5 ms tick time driver
        let rc = embassy::init();
        if rc != 0 {
            // Never reset on failure: record the error code and idle (OSLO/AT stay alive).
            diag::write(diag::OFF_TASK_RC, rc as u32);
            loop {
                let _ = ql_rtos_task_sleep_ms(1000);
            }
        }
        let spawner = embassy::spawner();
        match heartbeat_task() {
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

        // 4) executor main loop (never returns)
        embassy::run();
    }
}
