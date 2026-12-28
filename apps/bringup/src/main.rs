//! `bringup` — EC200A pure-Rust bring-up application (BETA0002 / BETA0905 base).
//!
//! Behaviour (identical to the on-target-verified `4117db09…` pure_app):
//!
//! 1. force the USB REPL TX gate `*(u8*)0x06B32F54 = 1` (+ `dsb sy`), saving the
//!    old value to the retained diagnostic block,
//! 2. `ql_uart_open(3, 115200, 0)` (return code recorded),
//! 3. every 1000 ms write `pure rust alive #<n>\r\n` to port 3,
//! 4. poll the port-3 RX ring after each heartbeat; when the byte sequence
//!    `BOOT` has been received, call `ec200a_hal::download::enter_download()`
//!    (magic word + cache flush + reset → OBM download mode; never returns).
//!
//! The runtime (header, entry shims, `.bss` clear, base-version guard, panic
//! handler, task creation) lives in `ec200a-rt`; the app only provides the
//! `rust_main` task entry symbol referenced by the runtime's task stub.
//!
//! Host-side logic model: `tools/check_image.py` checks the built ELF/raw;
//! `tools/build.ps1` runs build → objcopy → LZMA → pack → verify.

#![no_std]
#![no_main]

use ec200a_hal::{download, port3};
use ec200a_sys::diag;
use ec200a_sys::ffi::ql_rtos_task_sleep_ms;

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
unsafe fn poll_rx(rx: &mut Rx) {
    unsafe {
        let mut tmp = [0u8; 32];
        let mut rounds = 0u32;
        while rounds < 8 {
            let avail = port3::rx_len();
            if avail <= 0 {
                break;
            }
            let want = if avail > 32 { 32usize } else { avail as usize };
            let got = port3::read(&mut tmp[..want]);
            if got <= 0 {
                break;
            }
            rx.push(&tmp[..got as usize]);
            rounds += 1;
        }
    }
}

// ===========================================================================
// Application task entry (`rust_main`, referenced by `ec200a-rt`'s task stub)
// ===========================================================================

/// Application task.  `_arg` is the (null) argument passed to
/// `ql_rtos_task_create`; never returns.
///
/// # Safety
/// The runtime must call this once on the APP thread after OSLO hand-off,
/// with interrupts enabled and exclusive access to Port3 initialization.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_main(_arg: usize) {
    unsafe {
        // 1) REPL TX gate: read the old value, force 1, dsb.
        let gate_before = port3::enable_tx();

        // 2) open port 3 (port 3 ignores baud; 0 = ok, -2 = already open).
        let open_rc = port3::open();

        diag::write(diag::OFF_GATE_BEFORE, gate_before as u32);
        diag::write(diag::OFF_OPEN_RC, open_rc as u32);

        let mut line = [0u8; LINE_CAP];
        let mut rx = Rx::new();
        let mut tick: u32 = 1;

        loop {
            // 3) one heartbeat per second.
            let n = fmt_alive(&mut line, tick);
            let wr = port3::write_all(&line[..n]);
            diag::write(diag::OFF_WRITE_RC, wr as u32);
            diag::write(diag::OFF_TICK, tick);
            tick = tick.wrapping_add(1);

            // 4) BOOT on the REPL RX -> soft download (never returns).
            poll_rx(&mut rx);
            if rx.has_boot() {
                download::enter_download();
            }

            ql_rtos_task_sleep_ms(1000);
        }
    }
}

/// Keep the runtime crate's header/stubs/entry shims linked in.
///
/// Cargo only pulls objects out of an rlib when a symbol is referenced; a
/// binary that only uses `ec200a-sys` / `ec200a-hal` would otherwise drop
/// `ec200a-rt`'s `.header` + `.text.stubs`.  This static lives in `.keep`
/// (kept by `crates/ec200a-rt/link.ld`) and holds the address of
/// `ec200a_rt::EC200A_RT_ANCHOR`, which forces the runtime object to be
/// linked.  It is never read at run time.
#[allow(dead_code)]
struct RtAnchor(*const u8);
// SAFETY: only an address constant, never mutated or dereferenced.
unsafe impl Sync for RtAnchor {}

#[used]
#[unsafe(link_section = ".keep")]
static RT_ANCHOR: RtAnchor = RtAnchor(core::ptr::addr_of!(ec200a_rt::EC200A_RT_ANCHOR));

// Force the crate to be considered used even if the anchor above is optimised.
use ec200a_rt as _;
