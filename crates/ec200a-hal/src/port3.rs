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
use ec200a_sys::ffi::{ql_uart_get_rx_data_len, ql_uart_open, ql_uart_read, ql_uart_write};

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

// ---------------------------------------------------------------------------
// Owned Port3 token and callback-driven async RX
// ---------------------------------------------------------------------------

#[cfg(feature = "periph")]
use crate::os::Task;
#[cfg(feature = "periph")]
use crate::periph::Error;
#[cfg(feature = "periph")]
use crate::peripherals::Peri;
#[cfg(all(feature = "periph", feature = "embassy"))]
use core::future::Future;
#[cfg(all(feature = "periph", feature = "embassy"))]
use core::pin::Pin;
#[cfg(all(feature = "periph", feature = "embassy"))]
use core::ptr::null;
#[cfg(all(feature = "periph", feature = "embassy"))]
use core::sync::atomic::{AtomicU32, Ordering};
#[cfg(all(feature = "periph", feature = "embassy"))]
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
#[cfg(all(feature = "periph", feature = "embassy"))]
use ec200a_sys::ffi;
#[cfg(all(feature = "periph", feature = "embassy"))]
use embassy_sync::waitqueue::AtomicWaker;

#[cfg(all(feature = "periph", feature = "embassy"))]
static P3_WAKER: AtomicWaker = AtomicWaker::new();
#[cfg(all(feature = "periph", feature = "embassy"))]
static P3_EVENTS: AtomicU32 = AtomicU32::new(0);

#[cfg(all(feature = "periph", feature = "embassy"))]
unsafe fn p3_noop_clone(_: *const ()) -> RawWaker {
    RawWaker::new(null(), &P3_NOOP_VTABLE)
}
#[cfg(all(feature = "periph", feature = "embassy"))]
unsafe fn p3_noop(_: *const ()) {}
#[cfg(all(feature = "periph", feature = "embassy"))]
static P3_NOOP_VTABLE: RawWakerVTable =
    RawWakerVTable::new(p3_noop_clone, p3_noop, p3_noop, p3_noop);
#[cfg(all(feature = "periph", feature = "embassy"))]
fn p3_noop_waker() -> Waker {
    // SAFETY: static no-op vtable.
    unsafe { Waker::from_raw(RawWaker::new(null(), &P3_NOOP_VTABLE)) }
}
#[cfg(all(feature = "periph", feature = "embassy"))]
fn clear_p3_waker() {
    P3_WAKER.register(&p3_noop_waker());
}

#[cfg(all(feature = "periph", feature = "embassy"))]
extern "C" fn port3_rx_cb(_port: u32, _readable_len: *const u32) {
    P3_EVENTS.fetch_add(1, Ordering::Release);
    P3_WAKER.wake();
}

/// Owned USB CDC service.  It does not close the global REPL port on drop:
/// the application boot code owns `port3::enable_tx()`/`open()` lifetime.
#[cfg(feature = "periph")]
pub struct Port3<'d> {
    token: Option<Peri<'d, crate::peripherals::Port3>>,
}

#[cfg(feature = "periph")]
impl<'d> Port3<'d> {
    pub fn new(token: Peri<'d, crate::peripherals::Port3>) -> Self {
        Self { token: Some(token) }
    }

    /// Attach the confirmed legacy callback `(port, &readable_len)` for async
    /// RX.  The callback only wakes a future; it never reads the RX ring.
    #[cfg(all(feature = "periph", feature = "embassy"))]
    pub fn enable_async(&mut self) -> Result<(), Error> {
        let rc = unsafe { ffi::ql_uart_register_cb(PORT, port3_rx_cb as *const ()) };
        if rc < 0 { Err(Error(rc)) } else { Ok(()) }
    }

    #[cfg(all(feature = "periph", feature = "embassy"))]
    pub fn new_async(token: Peri<'d, crate::peripherals::Port3>) -> Result<Self, Error> {
        let mut port = Self::new(token);
        port.enable_async()?;
        Ok(port)
    }

    pub fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        let rc = unsafe { write_all(buf) };
        if rc < 0 {
            Err(Error(rc))
        } else {
            Ok(buf.len())
        }
    }

    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        loop {
            let n = unsafe { read(buf) };
            if n >= 0 {
                if n > 0 || buf.is_empty() {
                    return Ok(n as usize);
                }
            } else {
                return Err(Error(n));
            }
            let _ = Task::sleep_ms(1);
        }
    }

    #[cfg(all(feature = "periph", feature = "embassy"))]
    pub fn read_async<'a>(&mut self, buf: &'a mut [u8]) -> Port3RxFuture<'a> {
        Port3RxFuture { buf }
    }

    #[cfg(all(feature = "periph", feature = "embassy"))]
    pub fn rx_event_count(&self) -> u32 {
        P3_EVENTS.load(Ordering::Acquire)
    }

    pub fn release(mut self) -> Peri<'d, crate::peripherals::Port3> {
        self.token.take().unwrap()
    }
}

#[cfg(feature = "periph")]
impl<'d> Drop for Port3<'d> {
    fn drop(&mut self) {
        #[cfg(all(feature = "periph", feature = "embassy"))]
        clear_p3_waker();
    }
}

#[cfg(all(feature = "periph", feature = "embassy"))]
pub struct Port3RxFuture<'a> {
    buf: &'a mut [u8],
}

#[cfg(all(feature = "periph", feature = "embassy"))]
impl<'a> Future for Port3RxFuture<'a> {
    type Output = Result<usize, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let first = unsafe { read(this.buf) };
        if first > 0 {
            return Poll::Ready(Ok(first as usize));
        }
        if first < 0 {
            return Poll::Ready(Err(Error(first)));
        }
        P3_WAKER.register(cx.waker());
        let second = unsafe { read(this.buf) };
        if second > 0 {
            Poll::Ready(Ok(second as usize))
        } else if second < 0 {
            Poll::Ready(Err(Error(second)))
        } else {
            Poll::Pending
        }
    }
}

#[cfg(all(feature = "periph", feature = "embassy"))]
impl<'a> Drop for Port3RxFuture<'a> {
    fn drop(&mut self) {
        clear_p3_waker();
    }
}
