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
//!   mode (`Console::enter_download`).
//!
//! The heap is owned **only** by this application: `#[global_allocator]`
//! `LlffHeap` over `ec200a_rt::heap_region()` = `[__heap_start, 0x07470000)`.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

mod alloc_setup;
use alloc::{format, string::String};
use alloc_setup::HEAP;
use ec200a_hal::{
    console::{self, Console},
    peripherals::Peripherals,
    port3::Port3,
};
use ec200a_rt::record_task_error;
use embassy_time::{Instant, Timer};

const CMD_CAP: usize = 48;

#[inline]
fn put(s: &str) {
    let _ = console::write_all(s.as_bytes());
}

fn is_token(c: &[u8]) -> bool {
    c == b"PING" || c == b"MEM" || c == b"BOOT"
}

/// Handle one REPL command (already stripped of CR/LF).
fn dispatch(repl: Console<'static>, cmd: &[u8]) -> Console<'static> {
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
        return repl;
    }
    if c == b"PING" {
        put("PONG\r\n");
    } else if c == b"MEM" {
        let (ptr, total) = ec200a_rt::heap_region();
        let start = ptr as usize;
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
        repl.enter_download();
    } else {
        put("ERR unknown command (PING|MEM|BOOT)\r\n");
    }
    repl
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
        put(line.as_str());
        tick = tick.wrapping_add(1);
    }
}

// ===========================================================================
// Task B: command shell (async RX polling on port 3)
// ===========================================================================

#[embassy_executor::task]
async fn command_task(mut repl: Console<'static>) {
    let mut cmd = [0u8; CMD_CAP];
    let mut n = 0usize;
    let mut tmp = [0u8; 32];

    loop {
        // async yield: let the executor run other tasks / sleep until the next
        // timer; RX is polled at ~10 ms intervals.
        Timer::after_millis(10).await;

        let mut rounds = 0u32;
        while rounds < 8 {
            let got = match repl.try_read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let mut i = 0usize;
            while i < got {
                let b = tmp[i];
                i += 1;
                if b == b'\r' || b == b'\n' {
                    if n > 0 {
                        repl = dispatch(repl, &cmd[..n]);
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
                    repl = dispatch(repl, &cmd[..n]);
                    n = 0;
                } else if n == CMD_CAP {
                    n = 0;
                    put("ERR command too long\r\n");
                }
            }
            rounds += 1;
        }
    }
}

// ===========================================================================
// Application task entry (called by ec200a-rt's `[app+8]` task creation)
// ===========================================================================

fn idle() -> ! {
    loop {
        let _ = ec200a_hal::os::Task::sleep_ms(1000);
    }
}

#[embassy_executor::main(entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor")]
async fn main(spawner: embassy_executor::Spawner) {
    let p = Peripherals::take().unwrap();
    let Ok(repl) = Port3::open(p.port3) else {
        idle()
    };
    alloc_setup::init();
    match heartbeat_task() {
        Ok(token) => spawner.spawn(token),
        Err(_) => {
            record_task_error(0xE001);
        }
    }
    match command_task(repl) {
        Ok(token) => spawner.spawn(token),
        Err(_) => {
            record_task_error(0xE002);
        }
    }
}
