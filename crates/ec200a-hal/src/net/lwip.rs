//! Internal low-level helpers for OSLO's lwIP socket API.
//!
//! ## Threading model
//! The lwIP socket layer is NOT safe for arbitrary concurrent callers on this
//! firmware (see `docs/net_abi.md` §5.1: the original APP wraps socket calls
//! in its own mutex).  Every lwIP call in this crate therefore goes through
//! one global `crate::os::Mutex<()>` created by [`super::init`].  Blocking
//! waits never hold that lock: they use `lwip_select` in **20 ms slices**
//! (lock held only for the slice), so the sync API and the async reactor can
//! interleave on different threads.  `errno` (`ql_get_soc_errno`) is read
//! inside the same locked region as the failing call, since it is global.
//!
//! All sockets owned by this crate are switched to non-blocking mode
//! (`lwip_fcntl(F_SETFL, O_NONBLOCK=1)`) and use select-based waits for
//! timeouts; this keeps both APIs on the same verified primitives.

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::net::{Ipv4Addr, SocketAddrV4};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::os::{Mutex, MutexGuard, WAIT_FOREVER_MS};
use ec200a_sys::ffi::{
    lwip_accept, lwip_bind, lwip_close, lwip_connect, lwip_fcntl, lwip_freeaddrinfo,
    lwip_getTcpState, lwip_getaddrinfo, lwip_getaddrinfo_with_pcid, lwip_getsockname,
    lwip_getsockopt, lwip_listen, lwip_recv, lwip_recvfrom, lwip_select, lwip_send, lwip_sendto,
    lwip_shutdown, lwip_socket, netif_get_default_nw, ql_get_soc_errno,
};

use super::error::Error;

// ---------------------------------------------------------------------------
// Constants (verified in docs/net_abi.md §3.5 + §2; [推] items marked below)
// ---------------------------------------------------------------------------

pub(crate) const AF_INET: i32 = 2;
pub(crate) const SOCK_STREAM: i32 = 1;
pub(crate) const SOCK_DGRAM: i32 = 2;
pub(crate) const SOL_SOCKET: i32 = 0xFFF;
/// Read-and-clear socket error (BETA0905, docs/net_abi.md §4.2).
pub(crate) const SO_ERROR: i32 = 0x1007;
pub(crate) const F_SETFL: i32 = 4;
pub(crate) const O_NONBLOCK: i32 = 1;

pub(crate) const EINTR: i32 = 4;
pub(crate) const EBADF: i32 = 9;
pub(crate) const EAGAIN: i32 = 11;
pub(crate) const ENOTCONN: i32 = 107;
pub(crate) const EINPROGRESS: i32 = 115;

/// lwIP `getTcpState()` value for ESTABLISHED (`docs/net_abi.md` §3.5/§5).
pub(crate) const TCP_STATE_SYN_SENT: i32 = 2;
pub(crate) const TCP_STATE_SYN_RECEIVED: i32 = 3;
pub(crate) const TCP_STATE_ESTABLISHED: i32 = 4;

/// `fd_set` size in bytes (32 B = 256 bits; `docs/net_abi.md` §3.5).
pub(crate) const FD_SET_BYTES: usize = 32;
/// Read direction bit of a reactor request/ready mask (async reactor only).
#[cfg(feature = "embassy")]
pub(crate) const MASK_READ: u8 = 0b01;
/// Write direction bit of a reactor request/ready mask (async reactor only).
#[cfg(feature = "embassy")]
pub(crate) const MASK_WRITE: u8 = 0b10;
/// `lwip_socket()` fd base (0 unless the OSLO lwIP adds `LWIP_SOCKET_OFFSET`;
/// verified value in `docs/net_abi.md` §5 / §2).
pub(crate) const LWIP_SOCKET_OFFSET: i32 = 0;
/// `lwip_select` polling slice: bounds how long the global lwIP lock is held
/// by any blocking operation and bounds async wake latency when the reactor
/// is already inside `select`.
pub(crate) const SELECT_SLICE_MS: u32 = 20;

// ---------------------------------------------------------------------------
// Global lwIP lock
// ---------------------------------------------------------------------------

struct LwipMutexCell(UnsafeCell<MaybeUninit<Mutex<()>>>);
// SAFETY: written once in `init()` under `INIT_CLAIM` before any other thread
// can observe `LWIP_LOCK_READY`; afterwards only shared `&Mutex<()>` access.
unsafe impl Sync for LwipMutexCell {}
static LWIP_MUTEX: LwipMutexCell = LwipMutexCell(UnsafeCell::new(MaybeUninit::uninit()));
static LWIP_LOCK_READY: AtomicBool = AtomicBool::new(false);
static INIT_CLAIM: AtomicBool = AtomicBool::new(false);

/// Create the global lwIP lock (`crate::os::Mutex<()>`).  Zero allocation.
///
/// Must be called once from a thread context after the OS hand-off; it is
/// idempotent and thread-safe. Concurrent callers yield to the initializer.
pub fn init() -> Result<(), Error> {
    if LWIP_LOCK_READY.load(Ordering::Acquire) {
        return Ok(());
    }
    if INIT_CLAIM
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let m = match Mutex::new(()) {
            Ok(m) => m,
            Err(e) => {
                INIT_CLAIM.store(false, Ordering::Release);
                return Err(Error::Os(e.code()));
            }
        };
        // SAFETY: only the INIT_CLAIM winner writes; no reader proceeds until
        // `LWIP_LOCK_READY` is stored with Release.
        unsafe {
            (*LWIP_MUTEX.0.get()).write(m);
        }
        LWIP_LOCK_READY.store(true, Ordering::Release);
        Ok(())
    } else {
        while !LWIP_LOCK_READY.load(Ordering::Acquire) {
            if !INIT_CLAIM.load(Ordering::Acquire) {
                return Err(Error::NotInitialized);
            }
            crate::os::Task::sleep_ms(5).map_err(|e| Error::Os(e.code()))?;
        }
        Ok(())
    }
}

/// True after [`init`] succeeded.
#[inline]
pub fn is_initialized() -> bool {
    LWIP_LOCK_READY.load(Ordering::Acquire)
}

/// Acquire the global lwIP lock.  Never hold across an `.await` or a blocking
/// wait (waits use `select` slices that release it between slices).
#[inline]
pub(crate) fn guard() -> Result<MutexGuard<'static, ()>, Error> {
    if !LWIP_LOCK_READY.load(Ordering::Acquire) {
        return Err(Error::NotInitialized);
    }
    // SAFETY: initialized (Release/Acquire above) before any guard call.
    let m = unsafe { (*LWIP_MUTEX.0.get()).assume_init_ref() };
    m.lock_timeout(WAIT_FOREVER_MS)
        .map_err(|e| Error::Os(e.code()))
}

/// Global socket errno.  Must be called while holding [`guard`], immediately
/// after the failing lwIP call.
#[inline]
pub(crate) fn errno() -> i32 {
    unsafe { ql_get_soc_errno() }
}

#[inline]
pub(crate) fn is_eagain(e: &Error) -> bool {
    matches!(e, Error::Socket(v) if *v == EAGAIN)
}

#[inline]
pub(crate) fn is_eintr(e: &Error) -> bool {
    matches!(e, Error::Socket(v) if *v == EINTR)
}

// ---------------------------------------------------------------------------
// fd_set / timeval helpers
// ---------------------------------------------------------------------------

/// `fd_set` bit index for a socket fd: `fd` (or `fd - LWIP_SOCKET_OFFSET`).
#[inline]
pub(crate) fn fdset_index(fd: i32) -> i32 {
    fd - LWIP_SOCKET_OFFSET
}

/// `maxfdp1` argument for `lwip_select`: one past the highest fd-set index.
#[inline]
pub(crate) fn maxfdp1(fd: i32) -> i32 {
    fdset_index(fd) + 1
}

#[inline]
pub(crate) fn fdset_set(set: &mut [u8; FD_SET_BYTES], fd: i32) {
    let idx = fdset_index(fd);
    if idx >= 0 && (idx as usize) < FD_SET_BYTES * 8 {
        set[(idx as usize) >> 3] |= 1u8 << ((idx as u8) & 7);
    }
}

#[inline]
#[cfg(feature = "embassy")]
pub(crate) fn fdset_isset(set: &[u8; FD_SET_BYTES], fd: i32) -> bool {
    let idx = fdset_index(fd);
    if idx >= 0 && (idx as usize) < FD_SET_BYTES * 8 {
        set[(idx as usize) >> 3] & (1u8 << ((idx as u8) & 7)) != 0
    } else {
        false
    }
}

/// `struct timeval` as passed to `lwip_select` (two 32-bit words on ARM).
#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct Timeval {
    pub sec: i32,
    pub usec: i32,
}

impl Timeval {
    pub(crate) fn from_ms(ms: u32) -> Self {
        Self {
            sec: (ms / 1000) as i32,
            usec: ((ms % 1000) * 1000) as i32,
        }
    }
}

/// Milliseconds elapsed since `start` (`systicks` tick = 5 ms, wrapping u32).
#[inline]
pub(crate) fn elapsed_ms_since(start: u32) -> u32 {
    crate::os::systicks().wrapping_sub(start).wrapping_mul(5)
}

// ---------------------------------------------------------------------------
// sockaddr_in codec (16 bytes; BSD layout with sin_len at +0, family at +1)
// ---------------------------------------------------------------------------

/// Encode an IPv4 endpoint as a 16-byte `sockaddr_in`.
pub(crate) fn encode_sockaddr(addr: SocketAddrV4) -> [u8; 16] {
    let mut sa = [0u8; 16];
    sa[0] = 16; // sin_len (lwIP ignores it; BSD convention)
    sa[1] = AF_INET as u8; // sin_family is at +1 in this firmware's lwIP
    sa[2..4].copy_from_slice(&addr.port().to_be_bytes());
    sa[4..8].copy_from_slice(&addr.ip().octets());
    sa
}

/// Decode a 16-byte `sockaddr_in`; `None` when it is not AF_INET.
pub(crate) fn decode_sockaddr(sa: &[u8; 16]) -> Option<SocketAddrV4> {
    if sa[1] != AF_INET as u8 {
        return None;
    }
    let port = u16::from_be_bytes([sa[2], sa[3]]);
    let ip = Ipv4Addr::new(sa[4], sa[5], sa[6], sa[7]);
    Some(SocketAddrV4::new(ip, port))
}

// ---------------------------------------------------------------------------
// Socket primitives (each call takes the global lock and captures errno)
// ---------------------------------------------------------------------------

/// `lwip_socket(AF_INET, ty, 0)`.
pub(crate) fn socket(ty: i32) -> Result<i32, Error> {
    let _g = guard()?;
    let fd = unsafe { lwip_socket(AF_INET, ty, 0) };
    if fd < 0 {
        let e = errno();
        Err(Error::Socket(if e != 0 { e } else { EBADF }))
    } else {
        Ok(fd)
    }
}

/// Switch the socket to non-blocking (`lwip_fcntl(F_SETFL, O_NONBLOCK=1)`).
pub(crate) fn set_nonblocking(fd: i32) -> Result<(), Error> {
    let _g = guard()?;
    let rc = unsafe { lwip_fcntl(fd, F_SETFL, O_NONBLOCK) };
    if rc < 0 {
        let e = errno();
        Err(Error::Socket(e))
    } else {
        Ok(())
    }
}

/// Close a socket (`lwip_close`), ignoring errors (used by `Drop`/cleanup).
pub(crate) fn close_fd(fd: i32) {
    if fd >= 0 {
        if let Ok(_g) = guard() {
            unsafe {
                let _ = lwip_close(fd);
            }
        }
    }
}

/// Bind a socket to a local IPv4 endpoint with `addrlen = 16`.
pub(crate) fn bind_fd(fd: i32, addr: SocketAddrV4) -> Result<(), Error> {
    let sa = encode_sockaddr(addr);
    let _g = guard()?;
    let rc = unsafe { lwip_bind(fd, sa.as_ptr(), 16) };
    if rc < 0 {
        let e = errno();
        Err(Error::Socket(e))
    } else {
        Ok(())
    }
}

/// Enable incoming connections. BETA0905 narrows the backlog to a byte.
pub(crate) fn listen_fd(fd: i32, backlog: u8) -> Result<(), Error> {
    let _g = guard()?;
    match unsafe { lwip_listen(fd, i32::from(backlog)) } {
        0 => Ok(()),
        rc if rc < 0 => Err(Error::Socket(errno())),
        rc => Err(Error::Socket(rc)),
    }
}

/// One accept attempt on a non-blocking IPv4 listener. Only a retryable
/// failure of accept itself should arm the listener for another read event.
pub(crate) fn accept_nonblock(fd: i32) -> Result<(i32, SocketAddrV4), Error> {
    let mut addr = [0u8; 16];
    let mut len = addr.len() as u32;
    let child = {
        let _g = guard()?;
        // SAFETY: OSLO copies at most *len bytes, returning a BSD sockaddr
        // with a one-byte length and family. Both outputs live until return.
        let child = unsafe { lwip_accept(fd, addr.as_mut_ptr(), &mut len) };
        if child < 0 {
            return Err(match errno() {
                EAGAIN | EINTR => Error::WouldBlock,
                e => Error::Socket(e),
            });
        }
        child
    };

    // Both helpers acquire the same non-recursive lock. A child owns a new
    // netconn, so set O_NONBLOCK explicitly before giving it to either API.
    let Some(peer) = decode_sockaddr(&addr).filter(|_| len == 16 && addr[0] == 16) else {
        close_fd(child);
        return Err(Error::InvalidArg);
    };
    if let Err(e) = set_nonblocking(child) {
        close_fd(child);
        return Err(e);
    }
    Ok((child, peer))
}

/// Result of starting a non-blocking connect.
pub(crate) enum ConnectStart {
    /// `lwip_connect` returned 0: connection established immediately.
    Connected,
    /// `errno == EINPROGRESS (115)`: wait for write-readiness, then call
    /// [`connect_check`].
    InProgress,
}

/// Start a non-blocking connect (`lwip_connect` with `addrlen = 16`).
pub(crate) fn connect_start(fd: i32, addr: SocketAddrV4) -> Result<ConnectStart, Error> {
    let sa = encode_sockaddr(addr);
    let _g = guard()?;
    let rc = unsafe { lwip_connect(fd, sa.as_ptr(), 16) };
    if rc == 0 {
        return Ok(ConnectStart::Connected);
    }
    let e = errno();
    if e == EINPROGRESS {
        Ok(ConnectStart::InProgress)
    } else {
        Err(Error::Socket(e))
    }
}

/// Writable/exceptional is a hint. Read SO_ERROR once after the SYN states:
/// OSLO consumes sock->err and translates netconn->last_err for 0/115.
/// A failed connect may already have lost its PCB (getTcpState returns -1).
pub(crate) fn connect_check(fd: i32) -> Result<bool, Error> {
    let _g = guard()?;
    let state = unsafe { lwip_getTcpState(fd) };
    if matches!(state, TCP_STATE_SYN_SENT | TCP_STATE_SYN_RECEIVED) {
        return Ok(false);
    }
    match so_error(fd)? {
        0 if state == TCP_STATE_ESTABLISHED => Ok(true),
        EINPROGRESS if state == TCP_STATE_ESTABLISHED => Ok(false),
        0 | EINPROGRESS => Err(Error::Socket(ENOTCONN)),
        e => Err(Error::Socket(e)),
    }
}

/// Caller holds the global lwIP lock.
#[inline(never)]
fn so_error(fd: i32) -> Result<i32, Error> {
    let mut val: i32 = 0;
    let mut len: u32 = 4;
    let rc = unsafe {
        lwip_getsockopt(
            fd,
            SOL_SOCKET,
            SO_ERROR,
            (&mut val as *mut i32).cast::<u8>(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(Error::Socket(errno()));
    }
    if len != 4 {
        return Err(Error::InvalidArg);
    }
    Ok(val)
}

#[cfg(feature = "embassy")]
pub(crate) fn local_addr(fd: i32) -> Result<SocketAddrV4, Error> {
    let mut addr = [0u8; 16];
    let mut len = addr.len() as u32;
    let _g = guard()?;
    // SAFETY: #242 copies at most the supplied nonzero capacity.
    if unsafe { lwip_getsockname(fd, addr.as_mut_ptr(), &mut len) } != 0 {
        return Err(Error::Socket(errno()));
    }
    decode_sockaddr(&addr)
        .filter(|_| len == 16 && addr[0] == 16)
        .ok_or(Error::InvalidArg)
}

#[cfg(feature = "embassy")]
pub(crate) fn shutdown_write(fd: i32) -> Result<(), Error> {
    const SHUT_WR: i32 = 1;
    let _g = guard()?;
    match unsafe { lwip_shutdown(fd, SHUT_WR) } {
        0 => Ok(()),
        rc if rc < 0 => Err(Error::Socket(errno())),
        rc => Err(Error::Socket(rc)),
    }
}

pub(crate) fn recv_nonblock(fd: i32, buf: &mut [u8]) -> Result<usize, Error> {
    if buf.is_empty() {
        return Ok(0);
    }
    let _g = guard()?;
    let n = unsafe { lwip_recv(fd, buf.as_mut_ptr(), buf.len() as u32, 0) };
    if n >= 0 {
        Ok(n as usize)
    } else {
        let e = errno();
        Err(Error::Socket(e))
    }
}

/// Non-blocking `lwip_send(fd, buf, len, 0)`.
pub(crate) fn send_nonblock(fd: i32, buf: &[u8]) -> Result<usize, Error> {
    if buf.is_empty() {
        return Ok(0);
    }
    let _g = guard()?;
    let n = unsafe { lwip_send(fd, buf.as_ptr(), buf.len() as u32, 0) };
    if n >= 0 {
        Ok(n as usize)
    } else {
        let e = errno();
        Err(Error::Socket(e))
    }
}

/// Non-blocking `lwip_sendto(fd, buf, len, 0, sa, 16)`.
pub(crate) fn sendto_nonblock(fd: i32, buf: &[u8], remote: SocketAddrV4) -> Result<usize, Error> {
    let sa = encode_sockaddr(remote);
    let _g = guard()?;
    let n = unsafe { lwip_sendto(fd, buf.as_ptr(), buf.len() as u32, 0, sa.as_ptr(), 16) };
    if n >= 0 {
        Ok(n as usize)
    } else {
        let e = errno();
        Err(Error::Socket(e))
    }
}

/// Non-blocking `lwip_recvfrom(fd, buf, len, 0, &from, &fromlen=16)`.
pub(crate) fn recvfrom_nonblock(fd: i32, buf: &mut [u8]) -> Result<(usize, SocketAddrV4), Error> {
    let mut from = [0u8; 16];
    let mut fromlen: u32 = 16;
    let _g = guard()?;
    let n = unsafe {
        lwip_recvfrom(
            fd,
            buf.as_mut_ptr(),
            buf.len() as u32,
            0,
            from.as_mut_ptr(),
            &mut fromlen,
        )
    };
    if n < 0 {
        let e = errno();
        return Err(Error::Socket(e));
    }
    let addr = decode_sockaddr(&from).unwrap_or(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0));
    Ok((n as usize, addr))
}

/// Wait until `fd` is readable (`for_write == false`) or writable
/// (`for_write == true`), using `lwip_select` in [`SELECT_SLICE_MS`] slices.
///
/// * Holds the global lwIP lock only for each slice.
/// * `timeout_ms = None` waits forever; `Some(ms)` measures from `start`
///   (`systicks` at the beginning of the operation, so retries after spurious
///   wake-ups share one deadline).
/// * Returns `Err(Error::Timeout)` when the deadline expires, or
///   `Err(Error::Socket(errno))` on a real select error.
pub(crate) fn wait_ready_since(
    fd: i32,
    for_write: bool,
    timeout_ms: Option<u32>,
    start: u32,
) -> Result<(), Error> {
    loop {
        let slice = match timeout_ms {
            None => SELECT_SLICE_MS,
            Some(total) => {
                let elapsed = elapsed_ms_since(start);
                if elapsed >= total {
                    return Err(Error::Timeout);
                }
                let remain = total - elapsed;
                if remain < SELECT_SLICE_MS {
                    if remain == 0 {
                        return Err(Error::Timeout);
                    }
                    remain
                } else {
                    SELECT_SLICE_MS
                }
            }
        };
        let mut tv = Timeval::from_ms(slice);
        let (n, err) = {
            let _g = guard()?;
            let mut rset = [0u8; FD_SET_BYTES];
            let mut wset = [0u8; FD_SET_BYTES];
            let (rp, wp): (*mut u8, *mut u8) = if for_write {
                fdset_set(&mut wset, fd);
                (null_mut(), wset.as_mut_ptr())
            } else {
                fdset_set(&mut rset, fd);
                (rset.as_mut_ptr(), null_mut())
            };
            let n = unsafe {
                lwip_select(
                    maxfdp1(fd),
                    rp,
                    wp,
                    null_mut(),
                    &mut tv as *mut Timeval as *mut u8,
                )
            };
            let err = if n < 0 { errno() } else { 0 };
            (n, err)
        };
        if n > 0 {
            return Ok(());
        }
        if n == 0 {
            if let Some(total) = timeout_ms {
                if elapsed_ms_since(start) >= total {
                    return Err(Error::Timeout);
                }
            }
            continue;
        }
        if err == EINTR {
            continue;
        }
        return Err(Error::Socket(err));
    }
}

/// One bounded `lwip_select` over the reactor's slot table.
///
/// `fds[2*i]` is slot `i`'s read fd, `fds[2*i + 1]` its write fd (`-1` =
/// unused).  `masks[i]` holds the requested direction bits on entry
/// ([`MASK_READ`]/[`MASK_WRITE`]) and the ready bits on return.  Write-armers
/// also go into the *exceptional* set: lwIP reports a failed connect through
/// `errevent` (`docs/net_abi.md` §5.4), so that is what wakes a failing async
/// connect.
///
/// Returns the number of slots with at least one ready bit.
#[cfg(feature = "embassy")]
pub(crate) fn select_fds(fds: &[i32], slice_ms: u32, masks: &mut [u8]) -> Result<usize, Error> {
    let mut rset = [0u8; FD_SET_BYTES];
    let mut wset = [0u8; FD_SET_BYTES];
    let mut eset = [0u8; FD_SET_BYTES];
    let mut maxfd = -1i32;
    for (slot, m) in masks.iter().enumerate() {
        for d in 0..2usize {
            let fd = match fds.get(2 * slot + d) {
                Some(&v) => v,
                None => continue,
            };
            let bit = if d == 0 { MASK_READ } else { MASK_WRITE };
            if fd < 0 || (*m & bit) == 0 {
                continue;
            }
            if d == 0 {
                fdset_set(&mut rset, fd);
            } else {
                fdset_set(&mut wset, fd);
                fdset_set(&mut eset, fd);
            }
            if fd > maxfd {
                maxfd = fd;
            }
        }
    }
    if maxfd < 0 {
        // No valid descriptor: do not call OSLO lwip_select with maxfdp1 == 0.
        // The reactor treats this as an empty pass and sleeps before retrying.
        for m in masks.iter_mut() {
            *m = 0;
        }
        return Ok(0);
    }
    let mut tv = Timeval::from_ms(slice_ms);
    let (n, err) = {
        let _g = match guard() {
            Ok(g) => g,
            Err(e) => {
                for m in masks.iter_mut() {
                    *m = 0;
                }
                return Err(e);
            }
        };
        let n = unsafe {
            lwip_select(
                maxfdp1(maxfd),
                rset.as_mut_ptr(),
                wset.as_mut_ptr(),
                eset.as_mut_ptr(),
                (&mut tv as *mut Timeval).cast::<u8>(),
            )
        };
        // errno is global: capture it while LWIP_LOCK is still held.
        let err = if n < 0 { errno() } else { 0 };
        (n, err)
    };
    if n < 0 {
        for m in masks.iter_mut() {
            *m = 0;
        }
        if err == EINTR {
            return Ok(0);
        }
        return Err(Error::Socket(err));
    }
    if n == 0 {
        for m in masks.iter_mut() {
            *m = 0;
        }
        return Ok(0);
    }
    let mut slots = 0usize;
    for (slot, m) in masks.iter_mut().enumerate() {
        let mut ready = 0u8;
        for d in 0..2usize {
            let fd = match fds.get(2 * slot + d) {
                Some(&v) => v,
                None => continue,
            };
            let bit = if d == 0 { MASK_READ } else { MASK_WRITE };
            if fd < 0 || (*m & bit) == 0 {
                continue;
            }
            let hit = if d == 0 {
                fdset_isset(&rset, fd)
            } else {
                fdset_isset(&wset, fd) || fdset_isset(&eset, fd)
            };
            if hit {
                ready |= bit;
            }
        }
        *m = ready;
        if ready != 0 {
            slots += 1;
        }
    }
    Ok(slots)
}

/// Non-blocking `lwip_getaddrinfo` for `host` (IPv4, SOCK_STREAM hints).
///
/// Uses `lwip_getaddrinfo` when `netif_get_default_nw() != NULL`, otherwise
/// `lwip_getaddrinfo_with_pcid(..., 1)` (the original APP's selection, see
/// `docs/net_abi.md` §3.4).  Returns the first AF_INET result's address.
pub(crate) fn resolve_v4_raw(host: &str) -> Result<Ipv4Addr, Error> {
    // NUL-terminated host copy (stack, zero heap).
    let mut hbuf = [0u8; 256];
    let hb = host.as_bytes();
    if hb.is_empty() || hb.len() >= hbuf.len() {
        return Err(Error::InvalidArg);
    }
    hbuf[..hb.len()].copy_from_slice(hb);

    // struct addrinfo hints (32 B): zeroed, ai_socktype = SOCK_STREAM (1).
    let mut hints = [0u8; 32];
    hints[8..12].copy_from_slice(&SOCK_STREAM.to_ne_bytes());

    let mut res: *mut u8 = null_mut();
    let (rc, err) = {
        let _g = guard()?;
        let have_default = !unsafe { netif_get_default_nw() }.is_null();
        let rc = if have_default {
            unsafe { lwip_getaddrinfo(hbuf.as_ptr(), null_mut(), hints.as_ptr(), &mut res) }
        } else {
            unsafe {
                lwip_getaddrinfo_with_pcid(hbuf.as_ptr(), null_mut(), hints.as_ptr(), &mut res, 1)
            }
        };
        let err = if rc != 0 { errno() } else { 0 };
        (rc, err)
    };

    // addrinfo layout (docs/net_abi.md §3.4): +4 family, +16 addrlen,
    // +20 ai_addr (pointer to sockaddr_in), +28 ai_next.
    const AI_FAMILY: usize = 4;
    const AI_ADDR: usize = 20;
    const AI_NEXT: usize = 28;
    let mut found: Option<Ipv4Addr> = None;
    let mut node = res;
    let mut guard_count = 0u32;
    while !node.is_null() && guard_count < 8 {
        guard_count += 1;
        unsafe {
            let family = core::ptr::read(node.add(AI_FAMILY).cast::<u32>());
            let sa = core::ptr::read(node.add(AI_ADDR).cast::<*const u8>());
            if family == AF_INET as u32 && !sa.is_null() {
                let ip = Ipv4Addr::new(
                    core::ptr::read(sa.add(4)),
                    core::ptr::read(sa.add(5)),
                    core::ptr::read(sa.add(6)),
                    core::ptr::read(sa.add(7)),
                );
                found = Some(ip);
                break;
            }
            node = core::ptr::read(node.add(AI_NEXT).cast::<*mut u8>());
        }
    }
    if !res.is_null() {
        if let Ok(_g) = guard() {
            unsafe {
                lwip_freeaddrinfo(res);
            }
        }
    }
    match found {
        Some(ip) => Ok(ip),
        None => Err(Error::Resolve(if rc != 0 { rc } else { err })),
    }
}
