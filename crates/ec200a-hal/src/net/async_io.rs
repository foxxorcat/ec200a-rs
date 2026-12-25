//! Asynchronous sockets (feature `embassy`): one `net_reactor` ThreadX thread
//! + fixed 8-slot table, `O_NONBLOCK=1` + `lwip_select` 20 ms polling window.
//!
//! ## Design (zero allocation)
//! * [`init`] creates a static `Mutex<SlotTable>` (8 slots) and spawns the
//!   `net_reactor` ThreadX thread (`crate::os::Task::spawn`, 12 KiB stack).
//! * Each async socket owns one slot (`fd` + read/write `Waker`s + armed
//!   flags).  A [`ReadyFuture`] registers the current task's waker in the
//!   slot for the wanted direction and returns `Pending`.
//! * The reactor loop snapshots the armed slots into `fd_set` bitmaps, calls
//!   `lwip_select` with a 20 ms `timeval` (releasing the global lwIP lock
//!   between slices), and for every ready fd marks the slot ready and wakes
//!   the registered waker(s) outside the slot lock.  If no slot is armed, it
//!   sleeps 10 ms in the OS instead of polling.
//! * A socket operation first tries the non-blocking lwIP call; only on
//!   `EAGAIN` does it await [`ReadyFuture`] (then retries).  This "try then
//!   wait" loop cannot lose a readiness event.
//! * `AsyncTcpStream::connect` uses a non-blocking connect (`EINPROGRESS`)
//!   + write-readiness; [`ReadyFuture`] carries an optional `embassy_time::
//!   Timer` deadline for the connect timeout.
//! * `Drop` clears the slot's wakers/flags and closes the fd (`lwip_close`);
//!   the reactor tolerates concurrent close (`EBADF` / fd-reuse guarded by
//!   the snapshot `fd` comparison) and never blocks on a dead slot.
//!
//! ## Coexistence with the sync API
//! Every lwIP call (reactor's `select`, socket ops, sync API) goes through
//! the same global lwIP lock, held only for the call or one 20 ms select
//! slice — so a background ThreadX thread using [`crate::net::sync::TcpStream`]
//! and embassy tasks using [`AsyncTcpStream`] run concurrently.
//!
//! ## Waker lifetime
//! The reactor only wakes wakers registered by a currently awaited
//! [`ReadyFuture`]; `ReadyFuture::drop` unregisters them, so stale wakes are
//! avoided.  One socket slot must only be awaited by one operation at a time
//! (enforced by `&mut self` on socket methods).

use core::cell::UnsafeCell;
use core::future::Future;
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
use super::sync::DEFAULT_CONNECT_TIMEOUT_MS;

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
    used: bool,
    fd: i32,
    armed_read: bool,
    armed_write: bool,
    ready_read: bool,
    ready_write: bool,
    read_waker: Option<Waker>,
    write_waker: Option<Waker>,
}

impl Slot {
    const fn empty() -> Self {
        Self {
            used: false,
            fd: -1,
            armed_read: false,
            armed_write: false,
            ready_read: false,
            ready_write: false,
            read_waker: None,
            write_waker: None,
        }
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
        REACTOR_READY.store(true, Ordering::Release);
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
                REACTOR_READY.store(false, Ordering::Release);
                REACTOR_CLAIM.store(false, Ordering::Release);
                return Err(Error::Os(e.code()));
            }
        }
        Ok(())
    } else {
        while !REACTOR_READY.load(Ordering::Acquire) {
            core::hint::spin_loop();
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
        if !s.used {
            *s = Slot {
                used: true,
                fd,
                ..Slot::empty()
            };
            return Ok(i);
        }
    }
    Err(Error::NoSlot)
}

fn release_slot(slot: usize, fd: i32) {
    if let Ok(mut t) = lock_slots() {
        if let Some(s) = t.slots.get_mut(slot) {
            if s.used && s.fd == fd {
                *s = Slot::empty();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// ReadyFuture: wait until a slot is readable/writable (optional timeout)
// ---------------------------------------------------------------------------

struct ReadyFuture {
    slot: usize,
    read: bool,
    write: bool,
    timeout_ms: Option<u32>,
    timer: Option<Timer>,
    registered: bool,
}

impl ReadyFuture {
    fn new(slot: usize, read: bool, write: bool, timeout_ms: Option<u32>) -> Self {
        Self {
            slot,
            read,
            write,
            timeout_ms,
            timer: None,
            registered: false,
        }
    }

    /// Clear this future's waker/armed/ready state in its slot.
    fn unregister(&mut self) {
        if !self.registered {
            return;
        }
        self.registered = false;
        if let Ok(mut t) = lock_slots() {
            if let Some(s) = t.slots.get_mut(self.slot) {
                if self.read {
                    s.armed_read = false;
                    s.read_waker = None;
                    s.ready_read = false;
                }
                if self.write {
                    s.armed_write = false;
                    s.write_waker = None;
                    s.ready_write = false;
                }
            }
        }
    }
}

impl Future for ReadyFuture {
    type Output = Result<(), Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();

        // 1) An already-created timeout timer.
        if let Some(t) = this.timer.as_mut() {
            if Pin::new(t).poll(cx).is_ready() {
                this.unregister();
                return Poll::Ready(Err(Error::Timeout));
            }
        }

        // 2) Check the slot for readiness / register the waker.
        {
            let mut t = match lock_slots() {
                Ok(t) => t,
                Err(e) => return Poll::Ready(Err(e)),
            };
            let Some(s) = t.slots.get_mut(this.slot) else {
                this.registered = false;
                return Poll::Ready(Err(Error::InvalidArg));
            };
            if !s.used {
                this.registered = false;
                return Poll::Ready(Err(Error::InvalidArg));
            }
            let ready = (this.read && s.ready_read) || (this.write && s.ready_write);
            if ready {
                if this.read {
                    s.armed_read = false;
                    s.read_waker = None;
                    s.ready_read = false;
                }
                if this.write {
                    s.armed_write = false;
                    s.write_waker = None;
                    s.ready_write = false;
                }
                this.registered = false;
                return Poll::Ready(Ok(()));
            }
            if this.timeout_ms == Some(0) {
                this.registered = false;
                return Poll::Ready(Err(Error::Timeout));
            }
            if this.read {
                s.armed_read = true;
                s.read_waker = Some(cx.waker().clone());
            }
            if this.write {
                s.armed_write = true;
                s.write_waker = Some(cx.waker().clone());
            }
            this.registered = true;
        }

        // 3) Lazily create + poll the timeout timer so the time driver wakes
        //    this task when the deadline expires.
        if this.timer.is_none() {
            if let Some(ms) = this.timeout_ms {
                let mut timer = Timer::after_millis(ms as u64);
                if Pin::new(&mut timer).poll(cx).is_ready() {
                    this.unregister();
                    return Poll::Ready(Err(Error::Timeout));
                }
                this.timer = Some(timer);
            }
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
    rd: bool,
    wr: bool,
}

impl Snap {
    const NONE: Snap = Snap {
        fd: -1,
        rd: false,
        wr: false,
    };
}

/// `net_reactor` ThreadX thread entry: poll armed slots with `lwip_select`
/// (20 ms slices) and wake the registered wakers.
///
/// One `select` call covers read-armers (`readfds`), write-armers
/// (`writefds`) and — for write-armers — the exceptional set, because lwIP
/// reports a failed connect through `errevent` and reports write-readiness as
/// `sendevent != 0` (`docs/net_abi.md` §5.4); waiting on all three means a
/// failed or completed connect always wakes the async connect loop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn net_reactor_entry(_arg: usize) {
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
                    if !s.used || s.fd < 0 || (!s.armed_read && !s.armed_write) {
                        continue;
                    }
                    any = true;
                    let mut mask = 0u8;
                    // `fds[2*i]` is the read entry and `fds[2*i+1]` the
                    // write entry; keep both indices fixed even when only one
                    // direction is armed.  The old `k` offset put a write-only
                    // fd in the read entry, so select_fds discarded it and the
                    // reactor spun without ever waking the connect waiter.
                    if s.armed_read {
                        mask |= MASK_READ;
                        fds[2 * i] = s.fd;
                    }
                    if s.armed_write {
                        mask |= MASK_WRITE;
                        fds[2 * i + 1] = s.fd;
                    }
                    masks[i] = mask;
                    snaps[i] = Snap {
                        fd: s.fd,
                        rd: s.armed_read,
                        wr: s.armed_write,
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

        // 2) One pass over the armed fds (single 20 ms select slice, lock held
        //    only inside `select_any`).
        let res = match lwip::select_fds(&fds, REACTOR_SELECT_MS, &mut masks) {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        match res {
            Ok(()) => {}
            Err(_) => {
                // A failed select must not become a tight retry loop.
                let _ = Task::sleep_ms(REACTOR_YIELD_MS);
                continue;
            }
        }

        // 3) Re-check each armed slot under the slot lock and collect wakers.
        let mut wake_items: [Option<Waker>; MAX_SLOTS * 2] = core::array::from_fn(|_| None);
        match lock_slots() {
            Ok(mut t) => {
                for (i, s) in t.slots.iter_mut().enumerate() {
                    let sn = snaps[i];
                    if sn.fd < 0 || !s.used || s.fd != sn.fd {
                        continue;
                    }
                    let mask = masks[i];
                    let fd = s.fd;
                    if sn.rd && (mask & MASK_READ) != 0 {
                        s.armed_read = false;
                        s.ready_read = true;
                        wake_items[2 * i] = s.read_waker.take();
                    }
                    if sn.wr && (mask & MASK_WRITE) != 0 {
                        s.armed_write = false;
                        s.ready_write = true;
                        wake_items[2 * i + 1] = s.write_waker.take();
                    }
                    let _ = fd;
                }
            }
            Err(_) => {}
        }
        for item in wake_items {
            if let Some(w) = item {
                // Wakers are invoked only after SLOTS_LOCK and LWIP_LOCK have
                // both been released; waking an executor task must never
                // re-enter either lock from this thread.
                w.wake();
            }
        }

        // Always yield after the select slice, including timeout/zero-ready
        // passes.  This is required even though select_fds itself releases
        // LWIP_LOCK before returning.
        let _ = Task::sleep_ms(REACTOR_YIELD_MS);
    }
}

// ---------------------------------------------------------------------------
// AsyncTcpStream
// ---------------------------------------------------------------------------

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
pub struct AsyncTcpStream {
    fd: i32,
    slot: usize,
}

impl AsyncTcpStream {
    /// Connect to `addr:port` (non-blocking) with a timeout in milliseconds.
    pub async fn connect(addr: SocketAddrV4, timeout_ms: u32) -> Result<Self, Error> {
        let timeout = if timeout_ms == 0 {
            DEFAULT_CONNECT_TIMEOUT_MS
        } else {
            timeout_ms
        };
        let fd = lwip::socket(lwip::SOCK_STREAM)?;
        let slot = match alloc_slot(fd) {
            Ok(s) => s,
            Err(e) => {
                lwip::close_fd(fd);
                return Err(e);
            }
        };
        let res = Self::connect_inner(fd, slot, addr, timeout).await;
        match res {
            Ok(()) => Ok(Self { fd, slot }),
            Err(e) => {
                release_slot(slot, fd);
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
                    ReadyFuture::new(slot, false, true, Some(remain)).await?;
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
                    ReadyFuture::new(self.slot, true, false, None).await?;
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
                    ReadyFuture::new(self.slot, false, true, None).await?;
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

impl Drop for AsyncTcpStream {
    fn drop(&mut self) {
        release_slot(self.slot, self.fd);
        lwip::close_fd(self.fd);
    }
}

impl embedded_io::ErrorType for AsyncTcpStream {
    type Error = Error;
}

impl embedded_io_async::Read for AsyncTcpStream {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        AsyncTcpStream::read(self, buf).await
    }
}

impl embedded_io_async::Write for AsyncTcpStream {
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
        Ok(Self { fd, slot })
    }

    /// Raw lwIP socket descriptor (diagnostics only).
    #[inline]
    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// Send one datagram to `remote` (waits asynchronously for writability).
    pub async fn send_to(&mut self, buf: &[u8], remote: SocketAddrV4) -> Result<usize, Error> {
        loop {
            match lwip::sendto_nonblock(self.fd, buf, remote) {
                Ok(n) => return Ok(n),
                Err(e) if lwip::is_eagain(&e) => {
                    ReadyFuture::new(self.slot, false, true, None).await?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Receive one datagram, returning `(length, source address)`.
    pub async fn recv_from(&mut self, buf: &mut [u8]) -> Result<(usize, SocketAddrV4), Error> {
        loop {
            match lwip::recvfrom_nonblock(self.fd, buf) {
                Ok(v) => return Ok(v),
                Err(e) if lwip::is_eagain(&e) => {
                    ReadyFuture::new(self.slot, true, false, None).await?;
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
