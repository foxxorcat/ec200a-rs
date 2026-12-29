//! `bringup` — EC200A pure-Rust bring-up application (BETA0002 / BETA0905 base).
//!
//! Behaviour (identical to the on-target-verified `4117db09…` pure_app):
//!
//! 1. force the USB REPL TX gate `*(u8*)0x06B32F54 = 1` (+ `dsb sy`), saving the
//!    old value to the retained diagnostic block,
//! 2. `ql_uart_open(3, 115200, 0)` (return code recorded),
//! 3. every 1000 ms write `pure rust alive #<n>\r\n` to port 3,
//! 4. poll the port-3 RX ring after each heartbeat; when the byte sequence
//!    `BOOT` has been received, call `Console::enter_download()`
//!    (magic word + cache flush + reset → OBM download mode; never returns).
//!
//! The entry macro supplies the runtime anchor and the OSLO task shim.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ec200a_hal::{
    console::{self, Console},
    os::Task,
    peripherals::Peripherals,
    port3::Port3,
};

/// One heartbeat line: `"pure rust alive #"` + decimal tick + `"\r\n"` (max 32 B).
const LINE_CAP: usize = 32;
/// RX history window (bytes are dropped oldest-first when full).
const RX_CAP: usize = 64;

// ===========================================================================
// Heartbeat formatting (no `core::fmt`, no `alloc`)
// ===========================================================================

fn push_bytes(out: &mut [u8; LINE_CAP], at: &mut usize, s: &[u8]) {
    let mut i = 0;
    while i < s.len() && *at < LINE_CAP {
        out[*at] = s[i];
        *at += 1;
        i += 1;
    }
}

fn push_u32(out: &mut [u8; LINE_CAP], at: &mut usize, mut v: u32) {
    let mut digits = [0u8; 10];
    let mut n = 0usize;
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    while n > 0 {
        n -= 1;
        if *at < LINE_CAP {
            out[*at] = digits[n];
            *at += 1;
        }
    }
}

fn fmt_alive(out: &mut [u8; LINE_CAP], tick: u32) -> usize {
    let mut at = 0usize;
    push_bytes(out, &mut at, b"pure rust alive #");
    push_u32(out, &mut at, tick);
    push_bytes(out, &mut at, b"\r\n");
    at
}

// ===========================================================================
// RX history + "BOOT" detection
// ===========================================================================

struct Rx {
    buf: [u8; RX_CAP],
    len: usize,
}

impl Rx {
    const fn new() -> Self {
        Rx {
            buf: [0u8; RX_CAP],
            len: 0,
        }
    }

    /// Append bytes; when full drop the oldest byte (keeps substring matching
    /// working across chunk boundaries).
    fn push(&mut self, data: &[u8]) {
        let mut i = 0;
        while i < data.len() {
            if self.len == RX_CAP {
                let mut j = 1usize;
                while j < RX_CAP {
                    self.buf[j - 1] = self.buf[j];
                    j += 1;
                }
                self.len -= 1;
            }
            self.buf[self.len] = data[i];
            self.len += 1;
            i += 1;
        }
    }

    fn has_boot(&self) -> bool {
        if self.len < 4 {
            return false;
        }
        let mut i = 0usize;
        while i + 4 <= self.len {
            if self.buf[i] == b'B'
                && self.buf[i + 1] == b'O'
                && self.buf[i + 2] == b'O'
                && self.buf[i + 3] == b'T'
            {
                return true;
            }
            i += 1;
        }
        false
    }
}

/// Drain the port-3 RX ring into `rx` (at most 8 rounds x 32 bytes).
fn poll_rx(repl: &mut Console<'_>, rx: &mut Rx) {
    let mut tmp = [0u8; 32];
    for _ in 0..8 {
        match repl.try_read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => rx.push(&tmp[..n]),
        }
    }
}

#[ec200a_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let Ok(mut repl) = Port3::open(p.port3) else {
        loop {
            let _ = Task::sleep_ms(1000);
        }
    };
    let mut line = [0u8; LINE_CAP];
    let mut rx = Rx::new();
    let mut tick: u32 = 1;
    loop {
        let n = fmt_alive(&mut line, tick);
        ec200a_rt::record_heartbeat(console::write_all(&line[..n]), tick);
        tick = tick.wrapping_add(1);
        poll_rx(&mut repl, &mut rx);
        if rx.has_boot() {
            repl.enter_download();
        }
        let _ = Task::sleep_ms(1000);
    }
}
