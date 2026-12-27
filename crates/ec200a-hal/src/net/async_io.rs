//! Asynchronous sockets (feature `embassy`): one `net_reactor` ThreadX thread
//! + fixed 8-slot table, `O_NONBLOCK=1` + `lwip_select` 20 ms polling window.
//!
//! ## Design (zero allocation)
//! * [`init`] creates a static `Mutex<SlotTable>` (8 slots) and spawns the
//!   `net_reactor` ThreadX thread (`crate::os::Task::spawn`, 12 KiB stack).
//! * Each socket uses one slot and one direction at a time. Listeners arm
//!   for read readiness. Each accepted stream gets its own slot.
//! * The reactor loop snapshots the armed slots into `fd_set` bitmaps, calls
//!   `lwip_select` with a 20 ms `timeval` (releasing the global lwIP lock
//!   between slices), and for every ready fd marks the slot ready and wakes
//!   the registered waker(s) outside the slot lock.  If no slot is armed, it
//!   sleeps 10 ms in the OS instead of polling.
//! * A socket operation first tries the non-blocking lwIP call; only on
//!   `EAGAIN` does it await `ReadyFuture` (then retries).  This "try then
//!   wait" loop cannot lose a readiness event.
//! * `AsyncTcpStream::connect` uses a non-blocking connect (`EINPROGRESS`)
//!   + write-readiness; `ReadyFuture` carries an optional `embassy_time::
//!   Timer` deadline for the connect timeout.
//! * Cancellation disarms the slot. The reactor checks the registration
//!   generation so it can discard snapshots taken before cancellation,
//!   close, or fd reuse. The socket owner closes its fd on drop.
//!
//! ## Coexistence with the sync API
//! Every lwIP call (reactor's `select`, socket ops, sync API) goes through
//! the same global lwIP lock, held only for the call or one 20 ms select
//! slice — so a background ThreadX thread using [`crate::net::sync::TcpStream`]
//! and embassy tasks using [`AsyncTcpStream`] run concurrently.
//!
//! ## Waker lifetime
//! Socket operations require exclusive access. ReadyFuture::drop removes
//! its registration. An executor may see one spurious wake if the reactor
//! has already collected its Waker. All waker vtable calls run unlocked.
//! Use an executor supporting delayed wakes, such as Embassy. The stack
//! waker of [`crate::os::block_on()`] cannot outlive that call.
//! Persistent workers may also use [`crate::os::block_on::block_on_static`]
//! with a dedicated static semaphore for delayed wakes.

use core::cell::UnsafeCell;
use core::future::Future;
use core::marker::PhantomData;
use core::mem::MaybeUninit;
use core::net::SocketAddrV4;
use core::pin::Pin;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use core::task::{Context, Poll, Waker};

use crate::os::{Mutex, MutexGuard, Task, WAIT_FOREVER_MS};
use embassy_time::Timer;

use super::error::Error;
use super::lwip;
use super::lwip::{MASK_READ, MASK_WRITE};
use super::sync::{DEFAULT_CONNECT_TIMEOUT_MS, TcpListener};

/// Fixed number of concurrent async sockets (read + write share one slot per
/// socket; a socket has at most one active wait at a time).
pub const MAX_SLOTS: usize = 8;
/// Reactor ThreadX thread stack size (bytes).
const REACTOR_STACK: u32 = 0x3000;
/// Reactor thread priority.  `rust_main` runs at 100; 101 is deliberately
/// lower so a continuously-ready socket cannot starve the main executor.
const REACTOR_PRIO: u32 = 101;
/// OS sleep when no slot is armed (10 ms).
const REACTOR_IDLE_MS: u32 = 10;
/// `lwip_select` polling window while slots are armed (20 ms).
const REACTOR_SELECT_MS: u32 = 20;
/// Explicit yield after every reactor pass.  ThreadX does not guarantee
/// round-robin between equal-priority threads; without this sleep a pass that
/// completes immediately (timeout, empty snapshot, or an lwIP error) can
/// starve the executor thread forever.
const REACTOR_YIELD_MS: u32 = 5;

/// Number of reactor loop passes, for on-device liveness diagnostics.
static REACTOR_TICKS: AtomicU32 = AtomicU32::new(0);

/// Monotonically increasing reactor pass counter (wrapping).
///
/// A changing value in the `net alive` heartbeat proves that the reactor is
/// still making progress even when no async socket is active.
pub fn reactor_ticks() -> u32 {
    REACTOR_TICKS.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Fixed slot table
// ---------------------------------------------------------------------------

struct Slot {
    fd: i32,
    generation: u32,
    armed: u8,
    ready: bool,
    waker: Option<Waker>,
}

impl Slot {
    const fn empty() -> Self {
        Self {
            fd: -1,
            generation: 0,
            armed: 0,
            ready: false,
            waker: None,
        }
    }

    // Invalidate any select snapshot still in flight. Drop the returned
    // waker only after releasing the slot table lock.
    fn disarm(&mut self) -> Option<Waker> {
        self.generation = self.generation.wrapping_add(1);
        self.armed = 0;
        self.ready = false;
        self.waker.take()
    }
}

struct SlotTable {
    slots: [Slot; MAX_SLOTS],
}

impl SlotTable {
    fn new() -> Self {
        Self {
            slots: core::array::from_fn(|_| Slot::empty()),
        }
    }
}

struct ReactorCell(UnsafeCell<MaybeUninit<Mutex<SlotTable>>>);
// SAFETY: written once in `init()` by the claim winner before `REACTOR_READY`
// is set; afterwards only shared `&Mutex<SlotTable>` references.
unsafe impl Sync for ReactorCell {}
static REACTOR: ReactorCell = ReactorCell(UnsafeCell::new(MaybeUninit::uninit()));
static REACTOR_READY: AtomicBool = AtomicBool::new(false);
static REACTOR_CLAIM: AtomicBool = AtomicBool::new(false);

fn lock_slots() -> Result<MutexGuard<'static, SlotTable>, Error> {
    if !REACTOR_READY.load(Ordering::Acquire) {
        return Err(Error::NotInitialized);
    }
    // SAFETY: initialized before `REACTOR_READY` was set with Release.
    let m = unsafe { (*REACTOR.0.get()).assume_init_ref() };
    m.lock_timeout(WAIT_FOREVER_MS)
        .map_err(|e| Error::Os(e.code()))
}

/// Initialize the async reactor: create the slot table and spawn the
/// `net_reactor` ThreadX thread.  Also calls [`super::init`] for the lwIP
/// lock.  Idempotent; zero allocation.
///
/// Call once from a task context after the OS hand-off and before spawning
/// embassy tasks that use async sockets.
pub fn init() -> Result<(), Error> {
    super::init()?;
    if REACTOR_READY.load(Ordering::Acquire) {
        return Ok(());
    }
    if REACTOR_CLAIM
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let table = match Mutex::new(SlotTable::new()) {
            Ok(m) => m,
            Err(e) => {
                REACTOR_CLAIM.store(false, Ordering::Release);
                return Err(Error::Os(e.code()));
            }
        };
        // SAFETY: only the claim winner writes; readers wait for READY.
        unsafe {
            (*REACTOR.0.get()).write(table);
        }
        // Spawn the reactor thread once; it runs forever, so the handle is
        // intentionally never dropped (dropping would request task deletion).
        match Task::spawn(
            net_reactor_entry,
            0,
            REACTOR_STACK,
            REACTOR_PRIO,
            b"net_reactor\0",
        ) {
            Ok(task) => core::mem::forget(task),
            Err(e) => {
                // SAFETY: this attempt initialized the table but never
                // published it. Release its OS mutex before allowing retry.
                unsafe { (*REACTOR.0.get()).assume_init_drop() };
                REACTOR_CLAIM.store(false, Ordering::Release);
                return Err(Error::Os(e.code()));
            }
        }
        // A listener must never reserve a slot before spawn succeeds. If the
        // reactor runs first, its uninitialized-table path sleeps one slice.
        REACTOR_READY.store(true, Ordering::Release);
        Ok(())
    } else {
        while !REACTOR_READY.load(Ordering::Acquire) {
            if !REACTOR_CLAIM.load(Ordering::Acquire) {
                return Err(Error::NotInitialized);
            }
            Task::sleep_ms(REACTOR_YIELD_MS).map_err(|e| Error::Os(e.code()))?;
        }
        Ok(())
    }
}

/// True once [`init`] succeeded.
#[inline]
pub fn is_initialized() -> bool {
    REACTOR_READY.load(Ordering::Acquire)
}

fn alloc_slot(fd: i32) -> Result<usize, Error> {
    let mut t = lock_slots()?;
    for (i, s) in t.slots.iter_mut().enumerate() {
        if s.fd == -1 {
            s.fd = fd;
            return Ok(i);
        }
    }
    Err(Error::NoSlot)
}

fn release_slot(slot: usize, fd: i32) {
    let old = {
        let Ok(mut t) = lock_slots() else { return };
        let s = &mut t.slots[slot];
        if s.fd != fd {
            return;
        }
        s.fd = -1;
        s.disarm()
    };
    drop(old);
}

// ---------------------------------------------------------------------------
// ReadyFuture: wait until a slot is readable/writable (optional timeout)
// ---------------------------------------------------------------------------

struct ReadyFuture {
    slot: usize,
    direction: u8,
    timeout_ms: Option<u32>,
    timer: Option<Timer>,
    registered: bool,
}

impl ReadyFuture {
    fn new(slot: usize, direction: u8, timeout_ms: Option<u32>) -> Self {
        Self {
            slot,
            direction,
            timeout_ms,
            timer: None,
            registered: false,
        }
    }

    fn unregister(&mut self) {
        if !self.registered {
            return;
        }
        if let Ok(mut t) = lock_slots() {
            let old = t.slots[self.slot].disarm();
            self.registered = false;
            drop(t);
            drop(old);
        }
    }
}

impl Future for ReadyFuture {
    type Output = Result<(), Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();

        // 1) An already-created timeout timer.
        if this.timeout_ms == Some(0)
            || this
                .timer
                .as_mut()
                .is_some_and(|t| Pin::new(t).poll(cx).is_ready())
        {
            this.unregister();
            return Poll::Ready(Err(Error::Timeout));
        }

        // 2) Move wakers only while locked. In particular neither cloning a
        // caller's waker nor dropping a replaced one may re-enter the lock.
        let next = cx.waker().clone();
        let old = {
            let mut t = lock_slots()?;
            let s = &mut t.slots[this.slot];
            if s.fd < 0 {
                this.registered = false;
                return Poll::Ready(Err(Error::InvalidArg));
            }
            if s.ready {
                // The reactor took the waker and disarmed the slot when it
                // published readiness. Consume it before the next operation.
                s.ready = false;
                this.registered = false;
                return Poll::Ready(Ok(()));
            }
            s.armed = this.direction;
            this.registered = true;
            s.waker.replace(next)
        };
        drop(old);

        // 3) Lazily create + poll the timeout timer so the time driver wakes
        //    this task when the deadline expires.
        if let (None, Some(ms)) = (&this.timer, this.timeout_ms) {
            let mut timer = Timer::after_millis(ms as u64);
            if Pin::new(&mut timer).poll(cx).is_ready() {
                this.unregister();
                return Poll::Ready(Err(Error::Timeout));
            }
            this.timer = Some(timer);
        }
        Poll::Pending
    }
}

impl Drop for ReadyFuture {
    fn drop(&mut self) {
        self.unregister();
    }
}

// ---------------------------------------------------------------------------
// Reactor thread
// ---------------------------------------------------------------------------

#[derive(Copy, Clone)]
struct Snap {
    fd: i32,
    generation: u32,
}

impl Snap {
    const NONE: Snap = Snap {
        fd: -1,
        generation: 0,
    };
}

/// `net_reactor` ThreadX thread entry: poll armed slots with `lwip_select`
/// (20 ms slices) and wake the registered wakers.
///
/// One `select` call covers read-armers (`readfds`), write-armers
/// (`writefds`) and — for write-armers — the exceptional set, because lwIP
/// reports a failed connect through `errevent` and reports write-readiness as
/// `sendevent != 0` (`docs/net/net_abi.md` §5.4); waiting on all three means a
/// failed or completed connect always wakes the async connect loop.
#[unsafe(no_mangle)]
unsafe extern "C" fn net_reactor_entry(_arg: usize) {
    let mut fds = [-1i32; MAX_SLOTS * 2];
    let mut masks = [0u8; MAX_SLOTS];
    let mut snaps = [Snap::NONE; MAX_SLOTS];
    loop {
        REACTOR_TICKS.fetch_add(1, Ordering::Relaxed);

        // Lock hierarchy: SLOTS_LOCK is only used for these short snapshot /
        // publish sections.  It is never held while calling lwIP (including
        // `lwip_select`) or while invoking a Waker.  The lwIP lock is acquired
        // independently inside `select_fds`, after SLOTS_LOCK has been dropped.
        // 1) Snapshot armed slots (short slot-lock section).
        let mut any = false;
        for x in fds.iter_mut() {
            *x = -1;
        }
        for (i, s) in masks.iter_mut().enumerate() {
            *s = 0;
            snaps[i] = Snap::NONE;
        }
        match lock_slots() {
            Ok(t) => {
                for (i, s) in t.slots.iter().enumerate() {
                    if s.fd < 0 || s.armed == 0 {
                        continue;
                    }
                    any = true;
                    // Fixed positions even when a socket only waits to write.
                    if s.armed == MASK_READ {
                        fds[2 * i] = s.fd;
                    } else {
                        fds[2 * i + 1] = s.fd;
                    }
                    masks[i] = s.armed;
                    snaps[i] = Snap {
                        fd: s.fd,
                        generation: s.generation,
                    };
                }
            }
            Err(_) => {
                let _ = Task::sleep_ms(REACTOR_IDLE_MS);
                continue;
            }
        }

        if !any {
            // No async waiter: sleep in the OS so a later registration is seen
            // within REACTOR_IDLE_MS.
            let _ = Task::sleep_ms(REACTOR_IDLE_MS);
            continue;
        }

        // 2) One 20 ms slice. The lwIP lock is held inside select_fds only.
        if lwip::select_fds(&fds, REACTOR_SELECT_MS, &mut masks).is_err() {
            // A failed select must not become a tight retry loop.
            let _ = Task::sleep_ms(REACTOR_YIELD_MS);
            continue;
        }

        // 3) Re-check each armed slot under the slot lock and collect wakers.
        let mut wake_items: [Option<Waker>; MAX_SLOTS] = core::array::from_fn(|_| None);
        if let Ok(mut t) = lock_slots() {
            for (i, s) in t.slots.iter_mut().enumerate() {
                let sn = snaps[i];
                if sn.fd < 0 || s.fd != sn.fd || s.generation != sn.generation {
                    continue;
                }
                if s.armed & masks[i] != 0 {
                    s.armed = 0;
                    s.ready = true;
                    wake_items[i] = s.waker.take();
                }
            }
        }
        // Both the slot lock and the lwIP lock have been released.
        for w in wake_items.into_iter().flatten() {
            w.wake();
        }

        // Always yield after the select slice, including timeout/zero-ready
        // passes.  This is required even though select_fds itself releases
        // LWIP_LOCK before returning.
        let _ = Task::sleep_ms(REACTOR_YIELD_MS);
    }
}

// ---------------------------------------------------------------------------
// AsyncTcpListener and AsyncTcpStream
// ---------------------------------------------------------------------------

/// IPv4 TCP listener sharing the reactor with all other async sockets.
/// The listener owns one slot and each accepted stream needs another.
pub struct AsyncTcpListener {
    listener: TcpListener,
    slot: usize,
}

impl AsyncTcpListener {
    /// Bind an explicit local address. Call listen once before accepting.
    pub fn bind(addr: SocketAddrV4) -> Result<Self, Error> {
        let listener = TcpListener::bind(addr)?;
        let slot = alloc_slot(listener.fd())?;
        Ok(Self { listener, slot })
    }

    /// Start listening with the requested OSLO backlog.
    pub fn listen(&mut self, backlog: u8) -> Result<(), Error> {
        self.listener.listen(backlog)
    }

    /// Raw lwIP socket descriptor (diagnostics only).
    pub fn fd(&self) -> i32 {
        self.listener.fd()
    }

    /// The child exclusively borrows this listener through its final close.
    /// BETA0905 clears child local ports on listener close (`0x0663AC54`).
    /// Drop the child before accepting again. Cancelling a pending accept
    /// leaves the listener open. Slot exhaustion closes the new fd.
    pub async fn accept(&mut self) -> Result<(AsyncTcpStream<'_>, SocketAddrV4), Error> {
        loop {
            match self.listener.try_accept_fd() {
                Ok((fd, peer)) => return Ok((AsyncTcpStream::from_fd(fd)?, peer)),
                Err(Error::WouldBlock) => ReadyFuture::new(self.slot, MASK_READ, None).await?,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for AsyncTcpListener {
    fn drop(&mut self) {
        release_slot(self.slot, self.fd());
        // The listener field closes the fd after the slot lock is released.
    }
}

/// Asynchronous TCP stream driven by the `net_reactor` thread.
///
/// * `connect(addr, timeout_ms)` — non-blocking connect + write-readiness
///   wait (20 ms select window) + `lwip_getTcpState == 4` / `SO_ERROR` check;
///   `timeout_ms == 0` uses [`DEFAULT_CONNECT_TIMEOUT_MS`].
/// * `embedded_io_async::{Read, Write}` — each read/write first tries the
///   non-blocking lwIP call; on `EAGAIN` it registers a slot waker and waits
///   for the reactor (no busy loop, no timeout: writes/reads wait until
///   ready/EOF/error).
/// * The reactor thread is independent of the embassy executor; awaiting a
///   read/write only suspends this task — the executor keeps polling other
///   tasks (heartbeats, timers) while the feed waits.
/// * `Drop` clears the slot and closes the fd (`lwip_close`).
pub struct AsyncTcpStream<'listener> {
    _parent: PhantomData<&'listener mut AsyncTcpListener>,
    fd: i32,
    slot: usize,
}

impl AsyncTcpStream<'_> {
    /// Connect to `addr:port` (non-blocking) with a timeout in milliseconds.
    pub async fn connect(addr: SocketAddrV4, timeout_ms: u32) -> Result<Self, Error> {
        let timeout = if timeout_ms == 0 {
            DEFAULT_CONNECT_TIMEOUT_MS
        } else {
            timeout_ms
        };
        // Own both resources before the first await. Cancelling the connect
        // future now runs the same cleanup as dropping an established stream.
        let stream = Self::from_fd(lwip::socket(lwip::SOCK_STREAM)?)?;
        Self::connect_inner(stream.fd, stream.slot, addr, timeout).await?;
        Ok(stream)
    }

    fn from_fd(fd: i32) -> Result<Self, Error> {
        match alloc_slot(fd) {
            Ok(slot) => Ok(Self {
                fd,
                slot,
                _parent: PhantomData,
            }),
            Err(e) => {
                lwip::close_fd(fd);
                Err(e)
            }
        }
    }

    async fn connect_inner(
        fd: i32,
        slot: usize,
        addr: SocketAddrV4,
        timeout_ms: u32,
    ) -> Result<(), Error> {
        lwip::set_nonblocking(fd)?;
        match lwip::connect_start(fd, addr)? {
            lwip::ConnectStart::Connected => Ok(()),
            lwip::ConnectStart::InProgress => {
                let start = crate::os::systicks();
                loop {
                    let elapsed = lwip::elapsed_ms_since(start);
                    if elapsed >= timeout_ms {
                        return Err(Error::Timeout);
                    }
                    let remain = timeout_ms - elapsed;
                    ReadyFuture::new(slot, MASK_WRITE, Some(remain)).await?;
                    if lwip::connect_check(fd)? {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Raw lwIP socket descriptor (diagnostics only).
    #[inline]
    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// Local endpoint selected by OSLO, including the ephemeral source port.
    pub fn local_addr(&self) -> Result<SocketAddrV4, Error> {
        lwip::local_addr(self.fd)
    }

    /// Queue a FIN after pending writes, preserving the read half. Like
    /// close, this call may wait for OSLO's internal TCP/IP task.
    pub fn shutdown_write(&mut self) -> Result<(), Error> {
        lwip::shutdown_write(self.fd)
    }

    /// Suspend a TLS BIO retry using the existing socket's reactor slot.
    #[cfg(feature = "tls")]
    pub(super) async fn wait_ready(
        &mut self,
        for_write: bool,
        timeout_ms: Option<u32>,
    ) -> Result<(), Error> {
        let direction = if for_write { MASK_WRITE } else { MASK_READ };
        ReadyFuture::new(self.slot, direction, timeout_ms).await
    }

    /// Read up to `buf.len()` bytes; `Ok(0)` = peer closed (EOF).
    /// Waits (asynchronously) until readable.
    pub async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            match lwip::recv_nonblock(self.fd, buf) {
                Ok(n) => return Ok(n),
                Err(e) if lwip::is_eagain(&e) => {
                    ReadyFuture::new(self.slot, MASK_READ, None).await?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Write up to `buf.len()` bytes; waits (asynchronously) until writable.
    pub async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            match lwip::send_nonblock(self.fd, buf) {
                Ok(n) => return Ok(n),
                Err(e) if lwip::is_eagain(&e) => {
                    ReadyFuture::new(self.slot, MASK_WRITE, None).await?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// No-op for TCP (`lwip_send` already queued the data).
    pub async fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

impl Drop for AsyncTcpStream<'_> {
    fn drop(&mut self) {
        release_slot(self.slot, self.fd);
        lwip::close_fd(self.fd);
    }
}

impl embedded_io::ErrorType for AsyncTcpStream<'_> {
    type Error = Error;
}

impl embedded_io_async::Read for AsyncTcpStream<'_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        AsyncTcpStream::read(self, buf).await
    }
}

impl embedded_io_async::Write for AsyncTcpStream<'_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        AsyncTcpStream::write(self, buf).await
    }

    async fn flush(&mut self) -> Result<(), Error> {
        AsyncTcpStream::flush(self).await
    }
}

// ---------------------------------------------------------------------------
// AsyncUdpSocket
// ---------------------------------------------------------------------------

/// Asynchronous IPv4 UDP socket driven by the `net_reactor` thread.
/// `bind`/`bind_addr` are synchronous setters (they only create/bind the
/// socket); `send_to`/`recv_from` are async and wait via the reactor slot.
/// `Drop` clears the slot and closes the fd.
pub struct AsyncUdpSocket {
    rx: super::datagram::Receiver,
    fd: i32,
    slot: usize,
}

impl AsyncUdpSocket {
    /// Bind to `0.0.0.0:port` and allocate an async slot.
    pub fn bind(port: u16) -> Result<Self, Error> {
        Self::bind_addr(SocketAddrV4::new(core::net::Ipv4Addr::UNSPECIFIED, port))
    }

    /// Bind to an explicit IPv4 endpoint and allocate an async slot.
    pub fn bind_addr(addr: SocketAddrV4) -> Result<Self, Error> {
        let fd = lwip::socket(lwip::SOCK_DGRAM)?;
        let res = (|| -> Result<(), Error> {
            lwip::set_nonblocking(fd)?;
            lwip::bind_fd(fd, addr)
        })();
        if let Err(e) = res {
            lwip::close_fd(fd);
            return Err(e);
        }
        let slot = match alloc_slot(fd) {
            Ok(s) => s,
            Err(e) => {
                lwip::close_fd(fd);
                return Err(e);
            }
        };
        Ok(Self {
            fd,
            slot,
            rx: Default::default(),
        })
    }

    /// Raw lwIP socket descriptor (diagnostics only).
    #[inline]
    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// At most 65,507 bytes. Start with 1,200 bytes until the path MTU is known.
    /// Send one datagram to `remote` (waits asynchronously for writability).
    pub async fn send_to(&mut self, buf: &[u8], remote: SocketAddrV4) -> Result<usize, Error> {
        loop {
            match super::datagram::send(self.fd, buf, remote) {
                Ok(n) => return Ok(n),
                Err(e) if lwip::is_eagain(&e) => {
                    ReadyFuture::new(self.slot, MASK_WRITE, None).await?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Receive exactly one datagram, including empty packets. Only use the
    /// buffer on success. [`Error::DatagramTooLarge`] means one whole packet
    /// was discarded. [`Error::DatagramDesync`] requires drop and rebind.
    /// Never mix raw descriptor reads with this API. Cancellation while
    /// waiting for readiness consumes nothing.
    pub async fn recv_from(&mut self, buf: &mut [u8]) -> Result<(usize, SocketAddrV4), Error> {
        loop {
            match self.rx.receive(self.fd, buf) {
                Ok(v) => return Ok(v),
                Err(e) if lwip::is_eagain(&e) => {
                    ReadyFuture::new(self.slot, MASK_READ, None).await?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for AsyncUdpSocket {
    fn drop(&mut self) {
        release_slot(self.slot, self.fd);
        lwip::close_fd(self.fd);
    }
}
