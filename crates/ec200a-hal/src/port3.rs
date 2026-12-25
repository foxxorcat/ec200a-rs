//! USB REPL port (UART port 3) — safe wrappers around the OSLO `ql_uart_*` API
//! and the TX gate.
//!
//! Verified semantics (see `docs/usb_port3.md`):
//!
//! * `ql_uart_open(3, 115200, 0)` — port 3 ignores the baud/config arguments;
//!   returns `0` (ok), `-2` (already open), `-4` (port out of range),
//!   `-5` (4 KiB ring allocation failed).
//! * `ql_uart_write(3, buf, len)` only enqueues into the 4 KiB TX ring
//!   (`>0` = bytes queued, `-8` = ring full / internal error, `-9` = not open,
//!   `-4` = bad port, `-12` = other).
//! * `QlUARTTx` then forwards the ring over USB **only when**
//!   `*(u8*)0x06B32F54 != 0`; while the gate is 0 the data is freed and
//!   dropped.  On this firmware the only writer of the gate is the modem4
//!   RX-data callback, so the app forces it to 1 once at start-up
//!   ([`enable_tx`]).
//! * `ql_uart_read(3, buf, len)` is non-blocking: bytes read (`0` = empty,
//!   `-11` = not open).  `ql_uart_get_rx_data_len(3)` gives the readable count.

use core::arch::asm;
use core::ptr::{read_volatile, write_volatile};

use ec200a_sys::addr::{UART_BAUD, UART_PORT_REPL, USB_TX_GATE};
use ec200a_sys::ffi::{
    ql_uart_get_rx_data_len, ql_uart_open, ql_uart_read, ql_uart_write,
};

/// UART port index of the USB REPL (virtual) COM port.
pub const PORT: u32 = UART_PORT_REPL;
/// Baud argument for `ql_uart_open` (ignored by port 3; mirrors the original app).
pub const BAUD: u32 = UART_BAUD;

/// Current value of the REPL TX gate (`*(u8*)0x06B32F54`).
#[inline(always)]
pub unsafe fn tx_gate() -> u8 {
    unsafe { read_volatile(USB_TX_GATE as *const u8) }
}

/// Force the REPL TX gate to 1 (plus `dsb sy`) and return its previous value.
///
/// Forcing the gate makes the heartbeat flow without the host having to send
/// any byte to the REPL port first; without it `QlUARTTx` drops every write
/// (the gate is only set by the modem4 RX-data callback).
#[inline(always)]
pub unsafe fn enable_tx() -> u8 {
    unsafe {
        let before = read_volatile(USB_TX_GATE as *const u8);
        write_volatile(USB_TX_GATE as *mut u8, 1u8);
        asm!("dsb sy", options(nostack, preserves_flags));
        before
    }
}

/// Open UART port 3 (`ql_uart_open(3, 115200, 0)`).
/// `0` = ok, `-2` = already open (harmless), `-4` / `-5` = error.
#[inline(always)]
pub unsafe fn open() -> i32 {
    unsafe { ql_uart_open(PORT, BAUD, 0) }
}

/// Single `ql_uart_write(3, buf, len)`; returns bytes queued or a negative error.
#[inline(always)]
pub unsafe fn write(buf: &[u8]) -> i32 {
    unsafe { ql_uart_write(PORT, buf.as_ptr(), buf.len() as u32) }
}

/// Write the whole buffer, continuing after short writes (at most 64 calls).
/// Returns the last `ql_uart_write` result: `> 0` = all bytes queued,
/// `< 0` = error code.
#[inline(never)]
pub unsafe fn write_all(buf: &[u8]) -> i32 {
    let mut off = 0usize;
    let mut last = 0i32;
    let mut tries = 0u32;
    while off < buf.len() && tries < 64 {
        let r = unsafe { write(&buf[off..]) };
        last = r;
        if r <= 0 {
            break;
        }
        off += r as usize;
        tries += 1;
    }
    last
}

/// Single non-blocking `ql_uart_read(3, buf, len)`; returns bytes read or `< 0`.
#[inline(always)]
pub unsafe fn read(buf: &mut [u8]) -> i32 {
    unsafe { ql_uart_read(PORT, buf.as_mut_ptr(), buf.len() as u32) }
}

/// Number of bytes readable on port 3 (`0` when empty / not open).
#[inline(always)]
pub unsafe fn rx_len() -> i32 {
    unsafe { ql_uart_get_rx_data_len(PORT) }
}
