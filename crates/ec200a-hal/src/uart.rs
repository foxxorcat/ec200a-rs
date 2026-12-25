//! Typed UART1/UART2 drivers with blocking and Embassy-async modes.
//!
//! UART0 (debug console) is intentionally not represented.  UART2 is the AT
//! channel and must only be used by an application that owns that channel.
//! UART3 is the USB CDC REPL and lives in `port3`.

use core::marker::PhantomData;
use core::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "embassy")]
use core::future::Future;
#[cfg(feature = "embassy")]
use core::pin::Pin;
#[cfg(feature = "embassy")]
use core::ptr::null;
#[cfg(feature = "embassy")]
use core::sync::atomic::AtomicU32;
#[cfg(feature = "embassy")]
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use ec200a_sys::ffi;
#[cfg(feature = "embassy")]
use embassy_sync::waitqueue::AtomicWaker;
#[cfg(feature = "embassy")]
use embassy_time::Timer;

use crate::os::Task;
#[cfg(feature = "embassy")]
use crate::periph::Async;
use crate::periph::{Blocking, Error};
use crate::peripherals::{Peri, UartToken};

static PORT_REFS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
#[cfg(feature = "embassy")]
static RX_WAKERS: [AtomicWaker; 4] = [const { AtomicWaker::new() }; 4];
#[cfg(feature = "embassy")]
static RX_EVENTS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

#[cfg(feature = "embassy")]
unsafe fn noop_clone(_: *const ()) -> RawWaker {
    RawWaker::new(null(), &NOOP_VTABLE)
}
#[cfg(feature = "embassy")]
unsafe fn noop(_: *const ()) {}
#[cfg(feature = "embassy")]
static NOOP_VTABLE: RawWakerVTable = RawWakerVTable::new(noop_clone, noop, noop, noop);
#[cfg(feature = "embassy")]
fn noop_waker() -> Waker {
    // SAFETY: the vtable contains only no-op functions with a static address.
    unsafe { Waker::from_raw(RawWaker::new(null(), &NOOP_VTABLE)) }
}

#[cfg(feature = "embassy")]
fn clear_rx_waker(port: u32) {
    RX_WAKERS[port as usize].register(&noop_waker());
}
#[cfg(not(feature = "embassy"))]
fn clear_rx_waker(_port: u32) {}

#[cfg(feature = "embassy")]
fn rx_event(port: u32) {
    let i = port as usize;
    if i < RX_EVENTS.len() {
        RX_EVENTS[i].fetch_add(1, Ordering::Release);
        RX_WAKERS[i].wake();
    }
}

// ql_uart_register_cb's legacy ABI is
// `void cb(u32 port, u32 *readable_len)` and runs in QlUARTRx task context.
// We only latch the notification; the actual read is performed by the future
// in executor context, never by this callback.
#[cfg(feature = "embassy")]
extern "C" fn uart1_rx_cb(_port: u32, _readable_len: *const u32) {
    rx_event(1);
}
#[cfg(feature = "embassy")]
extern "C" fn uart2_rx_cb(_port: u32, _readable_len: *const u32) {
    rx_event(2);
}

/// Number of RX notifications observed for a port (diagnostics only).
#[cfg(feature = "embassy")]
pub fn rx_event_count(port: u32) -> u32 {
    if (port as usize) < RX_EVENTS.len() {
        RX_EVENTS[port as usize].load(Ordering::Acquire)
    } else {
        0
    }
}
#[cfg(not(feature = "embassy"))]
pub fn rx_event_count(_port: u32) -> u32 {
    0
}

fn open_port<T: UartToken>(baud: u32, flow: bool) -> Result<u32, Error> {
    let port = T::PORT;
    let idx = port as usize;
    if PORT_REFS[idx].load(Ordering::Acquire) != 0 {
        return Err(Error(-16));
    }
    let rc = unsafe { ffi::ql_uart_open(port, baud, flow as u32) };
    if rc != 0 && rc != -2 {
        return Err(Error(rc));
    }
    let dcb = [
        baud as u8,
        (baud >> 8) as u8,
        (baud >> 16) as u8,
        (baud >> 24) as u8,
        3, // 8 data bits
        0, // one stop bit
        0, // no parity
        flow as u8,
    ];
    let rc = unsafe { ffi::ql_uart_set_dcbconfig(port, dcb.as_ptr()) };
    if rc != 0 {
        let _ = unsafe { ffi::ql_uart_close(port) };
        return Err(Error(rc));
    }
    PORT_REFS[idx].store(1, Ordering::Release);
    Ok(port)
}

fn close_port(port: u32) {
    let idx = port as usize;
    if idx >= PORT_REFS.len() {
        return;
    }
    let old = PORT_REFS[idx].load(Ordering::Acquire);
    if old == 0 {
        return;
    }
    if old == 1 {
        PORT_REFS[idx].store(0, Ordering::Release);
        clear_rx_waker(port);
        let _ = unsafe { ffi::ql_uart_close(port) };
    } else {
        PORT_REFS[idx].store(old - 1, Ordering::Release);
    }
}

/// A UART owner parameterized by blocking/async mode.
pub struct Uart<'d, M> {
    port: u32,
    _mode: PhantomData<M>,
    _lifetime: PhantomData<&'d mut ()>,
}

/// Write half returned by [`Uart::split`].
pub struct UartTx<'d, M> {
    port: u32,
    _mode: PhantomData<M>,
    _lifetime: PhantomData<&'d mut ()>,
}

/// Read half returned by [`Uart::split`].
pub struct UartRx<'d, M> {
    port: u32,
    _mode: PhantomData<M>,
    _lifetime: PhantomData<&'d mut ()>,
}

impl<'d, M> Uart<'d, M> {
    pub fn port(&self) -> u32 {
        self.port
    }

    /// Split into read/write halves.  The port closes when the last half is
    /// dropped, not when the first half goes away.
    pub fn split(self) -> (UartTx<'d, M>, UartRx<'d, M>) {
        let port = self.port;
        PORT_REFS[port as usize].fetch_add(1, Ordering::AcqRel);
        core::mem::forget(self);
        (
            UartTx {
                port,
                _mode: PhantomData,
                _lifetime: PhantomData,
            },
            UartRx {
                port,
                _mode: PhantomData,
                _lifetime: PhantomData,
            },
        )
    }
}

impl<'d> Uart<'d, Blocking> {
    pub fn new_blocking<T: UartToken>(
        _token: Peri<'d, T>,
        _tx: Peri<'d, T::Tx>,
        _rx: Peri<'d, T::Rx>,
        baud: u32,
    ) -> Result<Self, Error> {
        let port = open_port::<T>(baud, false)?;
        Ok(Self {
            port,
            _mode: PhantomData,
            _lifetime: PhantomData,
        })
    }

    pub fn new_with_flow<T: UartToken>(
        token: Peri<'d, T>,
        tx: Peri<'d, T::Tx>,
        rx: Peri<'d, T::Rx>,
        baud: u32,
        flow: bool,
    ) -> Result<Self, Error> {
        let port = open_port::<T>(baud, flow)?;
        let _ = (token, tx, rx);
        Ok(Self {
            port,
            _mode: PhantomData,
            _lifetime: PhantomData,
        })
    }
}

#[cfg(feature = "embassy")]
impl<'d> Uart<'d, Async> {
    pub fn new_async<T: UartToken>(
        _token: Peri<'d, T>,
        _tx: Peri<'d, T::Tx>,
        _rx: Peri<'d, T::Rx>,
        baud: u32,
    ) -> Result<Self, Error> {
        let port = open_port::<T>(baud, false)?;
        let cb = match T::PORT {
            1 => uart1_rx_cb as *const (),
            2 => uart2_rx_cb as *const (),
            _ => null(),
        };
        let rc = unsafe { ffi::ql_uart_register_cb(port, cb) };
        if rc < 0 {
            close_port(port);
            return Err(Error(rc));
        }
        Ok(Self {
            port,
            _mode: PhantomData,
            _lifetime: PhantomData,
        })
    }
}

impl<'d, M> Drop for Uart<'d, M> {
    fn drop(&mut self) {
        close_port(self.port);
    }
}
impl<'d, M> Drop for UartTx<'d, M> {
    fn drop(&mut self) {
        close_port(self.port);
    }
}
impl<'d, M> Drop for UartRx<'d, M> {
    fn drop(&mut self) {
        close_port(self.port);
    }
}

impl<'d, M> UartTx<'d, M> {
    pub fn port(&self) -> u32 {
        self.port
    }
}
impl<'d, M> UartRx<'d, M> {
    pub fn port(&self) -> u32 {
        self.port
    }
}

fn read_once(port: u32, buf: &mut [u8]) -> Result<usize, Error> {
    if buf.is_empty() {
        return Ok(0);
    }
    let n = unsafe { ffi::ql_uart_read(port, buf.as_mut_ptr(), buf.len() as u32) };
    if n < 0 { Err(Error(n)) } else { Ok(n as usize) }
}

fn write_once(port: u32, buf: &[u8]) -> Result<usize, Error> {
    if buf.is_empty() {
        return Ok(0);
    }
    let n = unsafe { ffi::ql_uart_write(port, buf.as_ptr(), buf.len() as u32) };
    if n < 0 { Err(Error(n)) } else { Ok(n as usize) }
}

fn blocking_read(port: u32, buf: &mut [u8]) -> Result<usize, Error> {
    loop {
        let n = read_once(port, buf)?;
        if n != 0 || buf.is_empty() {
            return Ok(n);
        }
        let _ = Task::sleep_ms(1);
    }
}

fn blocking_write(port: u32, buf: &[u8]) -> Result<usize, Error> {
    loop {
        let n = write_once(port, buf)?;
        if n != 0 || buf.is_empty() {
            return Ok(n);
        }
        let _ = Task::sleep_ms(1);
    }
}

impl<'d> UartRx<'d, Blocking> {
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        blocking_read(self.port, buf)
    }
}
impl<'d> UartTx<'d, Blocking> {
    pub fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        blocking_write(self.port, buf)
    }
    pub fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(feature = "embassy")]
pub struct RxFuture<'a> {
    port: u32,
    buf: &'a mut [u8],
}

#[cfg(feature = "embassy")]
impl<'a> Future for RxFuture<'a> {
    type Output = Result<usize, Error>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        match read_once(this.port, this.buf) {
            Ok(0) => {}
            Ok(n) => return Poll::Ready(Ok(n)),
            Err(e) => return Poll::Ready(Err(e)),
        }
        RX_WAKERS[this.port as usize].register(cx.waker());
        // Close the registration race: the callback may have arrived between
        // the first read and register().
        match read_once(this.port, this.buf) {
            Ok(0) => Poll::Pending,
            Ok(n) => Poll::Ready(Ok(n)),
            Err(e) => Poll::Ready(Err(e)),
        }
    }
}
#[cfg(feature = "embassy")]
impl<'a> Drop for RxFuture<'a> {
    fn drop(&mut self) {
        // AtomicWaker retains its registered waker by design.  Replace it with
        // a no-op so a later ISR cannot touch a completed block_on stack frame.
        clear_rx_waker(self.port);
    }
}

#[cfg(feature = "embassy")]
impl<'d> UartRx<'d, Async> {
    pub fn read<'a>(&mut self, buf: &'a mut [u8]) -> RxFuture<'a> {
        RxFuture {
            port: self.port,
            buf,
        }
    }
}

#[cfg(feature = "embassy")]
async fn async_write(port: u32, buf: &[u8]) -> Result<usize, Error> {
    loop {
        let n = write_once(port, buf)?;
        if n != 0 || buf.is_empty() {
            return Ok(n);
        }
        // No verified TX callback exists in the ql_uart_register_cb ABI;
        // a timer wait is preferable to spinning in the executor.
        Timer::after_millis(1).await;
    }
}

#[cfg(feature = "embassy")]
impl<'d> UartTx<'d, Async> {
    pub async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        async_write(self.port, buf).await
    }
    pub async fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

impl<'d> Uart<'d, Blocking> {
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        blocking_read(self.port, buf)
    }
    pub fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        blocking_write(self.port, buf)
    }
    pub fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
#[cfg(feature = "embassy")]
impl<'d> Uart<'d, Async> {
    pub async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        RxFuture {
            port: self.port,
            buf,
        }
        .await
    }
    pub async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        async_write(self.port, buf).await
    }
    pub async fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

impl<'d> embedded_io::ErrorType for Uart<'d, Blocking> {
    type Error = Error;
}
impl<'d> embedded_io::ErrorType for UartTx<'d, Blocking> {
    type Error = Error;
}
impl<'d> embedded_io::ErrorType for UartRx<'d, Blocking> {
    type Error = Error;
}
impl<'d> embedded_io::Read for Uart<'d, Blocking> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        Uart::<'d, Blocking>::read(self, buf)
    }
}
impl<'d> embedded_io::Write for Uart<'d, Blocking> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        Uart::<'d, Blocking>::write(self, buf)
    }
    fn flush(&mut self) -> Result<(), Error> {
        Uart::<'d, Blocking>::flush(self)
    }
}
impl<'d> embedded_io::Read for UartRx<'d, Blocking> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        UartRx::<'d, Blocking>::read(self, buf)
    }
}
impl<'d> embedded_io::Write for UartTx<'d, Blocking> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        UartTx::<'d, Blocking>::write(self, buf)
    }
    fn flush(&mut self) -> Result<(), Error> {
        UartTx::<'d, Blocking>::flush(self)
    }
}

#[cfg(feature = "embassy")]
impl<'d> embedded_io::ErrorType for Uart<'d, Async> {
    type Error = Error;
}
#[cfg(feature = "embassy")]
impl<'d> embedded_io::ErrorType for UartTx<'d, Async> {
    type Error = Error;
}
#[cfg(feature = "embassy")]
impl<'d> embedded_io::ErrorType for UartRx<'d, Async> {
    type Error = Error;
}
#[cfg(feature = "embassy")]
impl<'d> embedded_io_async::Read for Uart<'d, Async> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        Uart::<'d, Async>::read(self, buf).await
    }
}
#[cfg(feature = "embassy")]
impl<'d> embedded_io_async::Write for Uart<'d, Async> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        Uart::<'d, Async>::write(self, buf).await
    }
    async fn flush(&mut self) -> Result<(), Error> {
        Uart::<'d, Async>::flush(self).await
    }
}
#[cfg(feature = "embassy")]
impl<'d> embedded_io_async::Read for UartRx<'d, Async> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        UartRx::<'d, Async>::read(self, buf).await
    }
}
#[cfg(feature = "embassy")]
impl<'d> embedded_io_async::Write for UartTx<'d, Async> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        UartTx::<'d, Async>::write(self, buf).await
    }
    async fn flush(&mut self) -> Result<(), Error> {
        UartTx::<'d, Async>::flush(self).await
    }
}
