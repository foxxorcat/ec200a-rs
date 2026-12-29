//! Typed UART1/UART2 drivers with blocking and Embassy-async modes.
//!
//! UART0 (debug console) is intentionally not represented.  UART2 is the AT
//! channel and must only be used by an application that owns that channel.
//! Use [`Uart::new_with_rts_cts`] for hardware flow control. BETA0905
//! switches the two additional pads only on the first successful open.
//! Closing does not guarantee restoration of their previous pin functions.
//! See `docs/abi/audio_pcm_abi.md` for the hardware verification limits.
//! Writes report bytes queued to OSLO. No HAL buffer remains for `flush`.
//! OSLO exposes no reliable wire-drained event (docs/abi/usb_port3.md section 2.1).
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
use core::task::{Context, Poll};
use ec200a_sys::ffi;
#[cfg(feature = "embassy")]
use embassy_time::Timer;

use crate::os::Task;
#[cfg(feature = "embassy")]
use crate::periph::Async;
use crate::periph::{Blocking, Error};
use crate::peripherals::{Gpio8, Gpio14, Gpio18, Gpio19, Peri, Uart2, UartToken};
#[cfg(feature = "embassy")]
use crate::waker::WakerSlot;

static PORT_REFS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
#[cfg(feature = "embassy")]
static RX_WAKERS: [WakerSlot; 4] = [const { WakerSlot::new() }; 4];
#[cfg(feature = "embassy")]
static RX_EVENTS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

#[cfg(feature = "embassy")]
pub(crate) fn rx_event(port: u32) {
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
    // Already-open (-2) skips RTS/CTS muxing. DCB alone cannot fix it.
    // Do not reconfigure or close another user's port in that case.
    if rc != 0 && (flow || rc != -2) {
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
    // The two halves may be dropped simultaneously on different tasks.
    if PORT_REFS[idx].fetch_sub(1, Ordering::AcqRel) == 1 {
        #[cfg(feature = "embassy")]
        RX_WAKERS[idx].clear();
        let _ = unsafe { ffi::ql_uart_close(port) };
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
    /// Borrow the port for one blocking exchange. Short reads and writes share
    /// the same deadline. A single OSLO call cannot be interrupted. A zero
    /// budget permits no non-empty I/O. Resolution is one OS tick (5 ms).
    pub fn with_timeout_ms(&mut self, ms: u32) -> TimedUart<'_, 'd> {
        TimedUart {
            uart: self,
            start: crate::os::systicks(),
            budget: ms.div_ceil(5),
        }
    }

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

    /// UART2 only, with TX 67, RX 68, RTS 65 (input), CTS 64 (output).
    /// Requires exclusive AT-channel handover and a fresh OSLO open. An
    /// already open port returns `Error(-2)` without DCB changes or close.
    /// Ownership lasts until the UART or both split halves are dropped.
    pub fn new_with_rts_cts(
        _token: Peri<'d, Uart2>,
        _tx: Peri<'d, Gpio14>,
        _rx: Peri<'d, Gpio8>,
        _rts: Peri<'d, Gpio18>,
        _cts: Peri<'d, Gpio19>,
        baud: u32,
    ) -> Result<Self, Error> {
        let port = open_port::<Uart2>(baud, true)?;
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
        Self::open_async::<T>(baud, false)
    }

    /// Async counterpart to [`Uart::new_with_rts_cts`], with the same pin
    /// order, exclusive handover and first-open requirement.
    pub fn new_async_with_rts_cts(
        _token: Peri<'d, Uart2>,
        _tx: Peri<'d, Gpio14>,
        _rx: Peri<'d, Gpio8>,
        _rts: Peri<'d, Gpio18>,
        _cts: Peri<'d, Gpio19>,
        baud: u32,
    ) -> Result<Self, Error> {
        Self::open_async::<Uart2>(baud, true)
    }

    fn open_async<T: UartToken>(baud: u32, flow: bool) -> Result<Self, Error> {
        let port = open_port::<T>(baud, flow)?;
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

pub(crate) fn read_once(port: u32, buf: &mut [u8]) -> Result<usize, Error> {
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

/// Exclusive blocking UART borrow with a shared exchange deadline.
pub struct TimedUart<'a, 'd> {
    uart: &'a mut Uart<'d, Blocking>,
    start: u32,
    budget: u32,
}

impl TimedUart<'_, '_> {
    fn until_progress(
        &self,
        mut op: impl FnMut(u32) -> Result<usize, Error>,
    ) -> Result<usize, Error> {
        while crate::os::systicks().wrapping_sub(self.start) < self.budget {
            let n = op(self.uart.port)?;
            if n != 0 {
                return Ok(n);
            }
            Task::sleep_ms(5).map_err(|e| Error(e.code()))?;
        }
        Err(Error::TIMED_OUT)
    }
}

impl embedded_io::ErrorType for TimedUart<'_, '_> {
    type Error = Error;
}
impl embedded_io::Read for TimedUart<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.until_progress(|port| read_once(port, buf))
    }
}
impl embedded_io::Write for TimedUart<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.until_progress(|port| write_once(port, buf))
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.uart.flush()
    }
}

pub(crate) fn blocking_read(port: u32, buf: &mut [u8]) -> Result<usize, Error> {
    loop {
        let n = read_once(port, buf)?;
        if n != 0 || buf.is_empty() {
            return Ok(n);
        }
        Task::sleep_ms(1).map_err(|e| Error(e.code()))?;
    }
}

pub(crate) fn blocking_write(port: u32, buf: &[u8]) -> Result<usize, Error> {
    loop {
        let n = write_once(port, buf)?;
        if n != 0 || buf.is_empty() {
            return Ok(n);
        }
        Task::sleep_ms(1).map_err(|e| Error(e.code()))?;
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
impl<'a> RxFuture<'a> {
    pub(crate) fn new(port: u32, buf: &'a mut [u8]) -> Self {
        Self { port, buf }
    }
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
        RX_WAKERS[self.port as usize].clear();
    }
}

#[cfg(feature = "embassy")]
impl<'d> UartRx<'d, Async> {
    pub fn read<'a>(&'a mut self, buf: &'a mut [u8]) -> RxFuture<'a> {
        RxFuture::new(self.port, buf)
    }
}

#[cfg(feature = "embassy")]
pub(crate) async fn async_write(port: u32, buf: &[u8]) -> Result<usize, Error> {
    loop {
        let n = write_once(port, buf)?;
        if n != 0 || buf.is_empty() {
            return Ok(n);
        }
        // OSLO's TX task re-reads the callback after a hardware wait. Close
        // may clear it in between, and events have no write ID or length.
        // Keep the zero-progress timer fallback (docs/abi/usb_port3.md §2.1).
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
        RxFuture::new(self.port, buf).await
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

mod compat_io06 {
    use crate::io06::*;
    use crate::{
        periph::{Blocking, Error},
        port3::Port3,
        uart::{TimedUart, Uart, UartRx, UartTx},
    };
    impl old::Error for Error {
        fn kind(&self) -> old::ErrorKind {
            kind(self)
        }
    }
    error_types!(
        Port3<'_>,
        TimedUart<'_, '_>,
        Uart<'_, Blocking>,
        UartRx<'_, Blocking>,
        UartTx<'_, Blocking>
    );
    sync_io!(read Port3<'_>, TimedUart<'_, '_>, Uart<'_, Blocking>, UartRx<'_, Blocking>;
             write Port3<'_>, TimedUart<'_, '_>, Uart<'_, Blocking>, UartTx<'_, Blocking>);

    #[cfg(feature = "embassy")]
    use crate::periph::Async;
    #[cfg(feature = "embassy")]
    error_types!(Uart<'_, Async>, UartRx<'_, Async>, UartTx<'_, Async>);
    #[cfg(feature = "embassy")]
    async_io!(read Port3<'_>, Uart<'_, Async>, UartRx<'_, Async>;
              write Port3<'_>, Uart<'_, Async>, UartTx<'_, Async>);
}
