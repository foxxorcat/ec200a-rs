//! USB REPL port (UART port 3) — safe wrappers around the OSLO `ql_uart_*` API
//! and the TX gate.
//!
//! Verified semantics (see `docs/abi/usb_port3.md`):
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
use ec200a_sys::ffi::{ql_uart_get_rx_data_len, ql_uart_open, ql_uart_read, ql_uart_write};

/// UART port index of the USB REPL (virtual) COM port.
pub const PORT: u32 = UART_PORT_REPL;
/// Baud argument for `ql_uart_open` (ignored by port 3; mirrors the original app).
pub const BAUD: u32 = UART_BAUD;

/// Current value of the REPL TX gate (`*(u8*)0x06B32F54`).
///
/// # Safety
/// The BETA0905 gate address must be mapped and readable.
#[inline(always)]
pub unsafe fn tx_gate() -> u8 {
    unsafe { read_volatile(USB_TX_GATE as *const u8) }
}

/// Force the REPL TX gate to 1 (plus `dsb sy`) and return its previous value.
///
/// # Safety
/// Only call during BETA0905 startup with the gate mapped and writable.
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
///
/// # Safety
/// Call in task context after OS hand-off, before installing an RX callback.
#[inline(always)]
pub unsafe fn open() -> i32 {
    unsafe { ql_uart_open(PORT, BAUD, 0) }
}

/// Single `ql_uart_write(3, buf, len)`; returns bytes queued or a negative error.
///
/// # Safety
/// Use an open BETA0905 REPL in task context with interrupts enabled.
#[inline(always)]
pub unsafe fn write(buf: &[u8]) -> i32 {
    unsafe { ql_uart_write(PORT, buf.as_ptr(), buf.len() as u32) }
}

/// Write the whole buffer, continuing after short writes (at most 64 calls).
///
/// # Safety
/// Same requirements as [`write()`]. The result is the last OSLO status only.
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
///
/// # Safety
/// Use an open REPL and serialize access with the RX token owner.
#[inline(always)]
pub unsafe fn read(buf: &mut [u8]) -> i32 {
    unsafe { ql_uart_read(PORT, buf.as_mut_ptr(), buf.len() as u32) }
}

/// Number of bytes readable on port 3 (`0` when empty / not open).
///
/// # Safety
/// Use in task context after OS hand-off on BETA0905.
#[inline(always)]
pub unsafe fn rx_len() -> i32 {
    unsafe { ql_uart_get_rx_data_len(PORT) }
}

// ---------------------------------------------------------------------------
// Owned Port3 token and callback-driven async RX
// ---------------------------------------------------------------------------

#[cfg(feature = "periph")]
use crate::{periph::Error, peripherals::Peri, uart};

#[cfg(all(feature = "periph", feature = "embassy"))]
extern "C" fn port3_rx_cb(_port: u32, _readable_len: *const u32) {
    uart::rx_event(PORT);
}

/// Owned USB CDC service. The boot code enables TX and opens the global
/// REPL. Dropping this token does not close it. Keep raw RX users separate.
/// Writes report actual OSLO queue progress, not USB delivery. No HAL buffer
/// remains after `write`, so `flush` cannot wait for the host to consume data.
#[cfg(feature = "periph")]
pub struct Port3<'d> {
    token: Peri<'d, crate::peripherals::Port3>,
    #[cfg(feature = "embassy")]
    registered: bool,
}

#[cfg(feature = "periph")]
impl<'d> Port3<'d> {
    pub fn new(token: Peri<'d, crate::peripherals::Port3>) -> Self {
        Self {
            token,
            #[cfg(feature = "embassy")]
            registered: false,
        }
    }

    /// Register the RX notification in task context. Reading remains the
    /// future's responsibility. Repeated calls on this token are harmless.
    #[cfg(feature = "embassy")]
    pub fn enable_async(&mut self) -> Result<(), Error> {
        if !self.registered {
            let rc =
                unsafe { ec200a_sys::ffi::ql_uart_register_cb(PORT, port3_rx_cb as *const ()) };
            if rc < 0 {
                return Err(Error(rc));
            }
            self.registered = true;
        }
        Ok(())
    }

    #[cfg(feature = "embassy")]
    pub fn new_async(token: Peri<'d, crate::peripherals::Port3>) -> Result<Self, Error> {
        let mut port = Self::new(token);
        port.enable_async()?;
        Ok(port)
    }

    /// Like `embedded_io::Write::write`, a successful write can be short.
    pub fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        uart::blocking_write(PORT, buf)
    }

    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        uart::blocking_read(PORT, buf)
    }

    /// Inherent `read`/`write` are blocking. Use these explicit async methods
    /// or the async traits in executor tasks. Fall back to a timer if the
    /// callback was unavailable (e.g. the diagnostic shell).
    #[cfg(feature = "embassy")]
    pub async fn read_async(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if self.registered {
            return uart::RxFuture::new(PORT, buf).await;
        }
        loop {
            let n = uart::read_once(PORT, buf)?;
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            embassy_time::Timer::after_millis(5).await;
        }
    }

    #[cfg(feature = "embassy")]
    pub async fn write_async(&mut self, buf: &[u8]) -> Result<usize, Error> {
        uart::async_write(PORT, buf).await
    }

    #[cfg(feature = "embassy")]
    pub fn rx_event_count(&self) -> u32 {
        uart::rx_event_count(PORT)
    }

    pub fn release(self) -> Peri<'d, crate::peripherals::Port3> {
        self.token
    }
}

#[cfg(feature = "periph")]
impl embedded_io::ErrorType for Port3<'_> {
    type Error = Error;
}

#[cfg(feature = "periph")]
impl embedded_io::Read for Port3<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        Port3::read(self, buf)
    }
}

#[cfg(feature = "periph")]
impl embedded_io::Write for Port3<'_> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        Port3::write(self, buf)
    }
    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(all(feature = "periph", feature = "embassy"))]
impl embedded_io_async::Read for Port3<'_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.enable_async()?;
        self.read_async(buf).await
    }
}

#[cfg(all(feature = "periph", feature = "embassy"))]
impl embedded_io_async::Write for Port3<'_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        self.write_async(buf).await
    }
    async fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
