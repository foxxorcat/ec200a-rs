//! Synchronous (select-with-timeout) sockets over lwIP + IPv4 DNS resolution.
//!
//! All sockets are non-blocking at the lwIP layer; blocking waits are
//! `lwip_select` 20 ms slices (see `super::lwip`).  Safe to call from a
//! background ThreadX thread while the async reactor runs on another thread:
//! the global lwIP lock is only held per lwIP call / per 20 ms select slice.

use core::marker::PhantomData;
use core::net::{Ipv4Addr, SocketAddrV4};

use super::error::Error;
use super::lwip;

/// Default connect timeout when [`TcpStream::connect`] is passed `0` ms.
pub const DEFAULT_CONNECT_TIMEOUT_MS: u32 = 10_000;

/// IPv4 TCP listener. Bind an explicit local address, call [`listen`](Self::listen)
/// once and then [`accept`](Self::accept) as many connections as needed.
/// Use [`Ipv4Addr::UNSPECIFIED`] only to listen on every local interface.
pub struct TcpListener {
    fd: i32,
    listening: bool,
    accept_timeout: Option<u32>,
}

impl TcpListener {
    /// Create a non-blocking socket and bind it without starting the listener.
    pub fn bind(addr: SocketAddrV4) -> Result<Self, Error> {
        let listener = Self {
            fd: lwip::socket(lwip::SOCK_STREAM)?,
            listening: false,
            accept_timeout: None,
        };
        lwip::set_nonblocking(listener.fd)?;
        lwip::bind_fd(listener.fd, addr)?;
        Ok(listener)
    }

    /// Request an OSLO backlog. Actual capacity depends on OSLO resources.
    pub fn listen(&mut self, backlog: u8) -> Result<(), Error> {
        if self.listening {
            return Err(Error::InvalidArg);
        }
        lwip::listen_fd(self.fd, backlog)?;
        self.listening = true;
        Ok(())
    }

    /// Set the accept timeout. None waits indefinitely, Some(0) tries once.
    pub fn set_accept_timeout(&mut self, timeout_ms: Option<u32>) {
        self.accept_timeout = timeout_ms;
    }

    /// Raw lwIP socket descriptor (diagnostics only).
    pub fn fd(&self) -> i32 {
        self.fd
    }

    pub(super) fn try_accept_fd(&mut self) -> Result<(i32, SocketAddrV4), Error> {
        if !self.listening {
            return Err(Error::InvalidArg);
        }
        lwip::accept_nonblock(self.fd)
    }

    /// The child exclusively borrows this listener through its final close.
    /// BETA0905 clears child local ports on listener close (`0x0663AC54`).
    /// Drop the child before accepting again. New streams have no timeout.
    pub fn accept(&mut self) -> Result<(TcpStream<'_>, SocketAddrV4), Error> {
        let start = crate::os::systicks();
        loop {
            match self.try_accept_fd() {
                Ok((fd, peer)) => return Ok((TcpStream::from_connected(fd), peer)),
                Err(Error::WouldBlock) if self.accept_timeout != Some(0) => {
                    lwip::wait_ready_since(self.fd, false, self.accept_timeout, start)?;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for TcpListener {
    fn drop(&mut self) {
        lwip::close_fd(self.fd);
    }
}

/// Synchronous TCP stream (`embedded_io::Read` + `embedded_io::Write`).
///
/// * `connect(addr, timeout_ms)` uses a non-blocking connect + select on
///   write-readiness and validates the result via `lwip_getTcpState` /
///   `SO_ERROR`; `timeout_ms == 0` selects [`DEFAULT_CONNECT_TIMEOUT_MS`].
/// * `read`/`write` default to **no timeout** (wait forever); use
///   [`set_read_timeout`](Self::set_read_timeout) /
///   [`set_write_timeout`](Self::set_write_timeout):
///   `None` = wait forever, `Some(0)` = single try (`Error::WouldBlock`),
///   `Some(ms)` = bounded wait (`Error::Timeout`).
/// * `Drop` closes the socket (`lwip_close`).
pub struct TcpStream<'listener> {
    _parent: PhantomData<&'listener mut TcpListener>,
    fd: i32,
    read_timeout: Option<u32>,
    write_timeout: Option<u32>,
}

impl TcpStream<'_> {
    fn from_connected(fd: i32) -> Self {
        Self {
            fd,
            _parent: PhantomData,
            read_timeout: None,
            write_timeout: None,
        }
    }

    /// Connect to `addr:port` over IPv4 TCP.
    pub fn connect(addr: SocketAddrV4, timeout_ms: u32) -> Result<Self, Error> {
        let timeout = if timeout_ms == 0 {
            DEFAULT_CONNECT_TIMEOUT_MS
        } else {
            timeout_ms
        };
        let fd = lwip::socket(lwip::SOCK_STREAM)?;
        let res = (|| -> Result<(), Error> {
            lwip::set_nonblocking(fd)?;
            match lwip::connect_start(fd, addr)? {
                lwip::ConnectStart::Connected => Ok(()),
                lwip::ConnectStart::InProgress => {
                    let start = crate::os::systicks();
                    loop {
                        // Every iteration spends one bounded select slice (or
                        // sleeps 20 ms), so a spurious "writable" indication
                        // while the handshake is still running can never turn
                        // this into a busy loop.
                        if let Err(e) = lwip::wait_ready_since(fd, true, Some(timeout), start) {
                            break Err(e);
                        }
                        match lwip::connect_check(fd) {
                            Ok(true) => break Ok(()),
                            Ok(false) => {}
                            Err(e) => break Err(e),
                        }
                        if lwip::elapsed_ms_since(start) >= timeout {
                            break Err(Error::Timeout);
                        }
                    }
                }
            }
        })();
        match res {
            Ok(()) => Ok(Self::from_connected(fd)),
            Err(e) => {
                lwip::close_fd(fd);
                Err(e)
            }
        }
    }

    /// Set the read timeout (`None` = wait forever, `Some(0)` = non-blocking try).
    #[inline]
    pub fn set_read_timeout(&mut self, timeout_ms: Option<u32>) {
        self.read_timeout = timeout_ms;
    }

    /// Set the write timeout (`None` = wait forever, `Some(0)` = non-blocking try).
    #[inline]
    pub fn set_write_timeout(&mut self, timeout_ms: Option<u32>) {
        self.write_timeout = timeout_ms;
    }

    /// Current read timeout.
    #[inline]
    pub fn read_timeout(&self) -> Option<u32> {
        self.read_timeout
    }

    /// Current write timeout.
    #[inline]
    pub fn write_timeout(&self) -> Option<u32> {
        self.write_timeout
    }

    /// Raw lwIP socket descriptor (diagnostics only).
    #[inline]
    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// Read up to `buf.len()` bytes.  `Ok(0)` = peer closed (EOF).
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        let start = crate::os::systicks();
        loop {
            match lwip::recv_nonblock(self.fd, buf) {
                Ok(n) => return Ok(n),
                Err(e) if lwip::is_eagain(&e) => {
                    if self.read_timeout == Some(0) {
                        return Err(Error::WouldBlock);
                    }
                    lwip::wait_ready_since(self.fd, false, self.read_timeout, start)?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Write up to `buf.len()` bytes; returns the number accepted.
    pub fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        let start = crate::os::systicks();
        loop {
            match lwip::send_nonblock(self.fd, buf) {
                Ok(n) => return Ok(n),
                Err(e) if lwip::is_eagain(&e) => {
                    if self.write_timeout == Some(0) {
                        return Err(Error::WouldBlock);
                    }
                    lwip::wait_ready_since(self.fd, true, self.write_timeout, start)?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// No-op for TCP (lwIP `send` already copies into the TCP send buffer).
    #[inline]
    pub fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

impl Drop for TcpStream<'_> {
    fn drop(&mut self) {
        lwip::close_fd(self.fd);
    }
}

impl embedded_io::ErrorType for TcpStream<'_> {
    type Error = Error;
}

impl embedded_io::Read for TcpStream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        TcpStream::read(self, buf)
    }
}

impl embedded_io::Write for TcpStream<'_> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        TcpStream::write(self, buf)
    }

    fn flush(&mut self) -> Result<(), Error> {
        TcpStream::flush(self)
    }
}

/// Synchronous IPv4 UDP socket.
///
/// `bind(port)` binds `0.0.0.0:port`; `send_to`/`recv_from` use the same
/// non-blocking lwIP calls + select timeouts as [`TcpStream`]
/// (`set_read_timeout`/`set_write_timeout`; default wait forever).
/// `Drop` closes the socket.
pub struct UdpSocket {
    rx: super::datagram::Receiver,
    fd: i32,
    read_timeout: Option<u32>,
    write_timeout: Option<u32>,
}

impl UdpSocket {
    /// Bind to `0.0.0.0:port`.
    pub fn bind(port: u16) -> Result<Self, Error> {
        Self::bind_addr(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))
    }

    /// Bind to an explicit IPv4 endpoint.
    pub fn bind_addr(addr: SocketAddrV4) -> Result<Self, Error> {
        let fd = lwip::socket(lwip::SOCK_DGRAM)?;
        let res = (|| -> Result<(), Error> {
            lwip::set_nonblocking(fd)?;
            lwip::bind_fd(fd, addr)
        })();
        match res {
            Ok(()) => Ok(Self {
                rx: Default::default(),
                fd,
                read_timeout: None,
                write_timeout: None,
            }),
            Err(e) => {
                lwip::close_fd(fd);
                Err(e)
            }
        }
    }

    /// Set the receive timeout (`None` = forever, `Some(0)` = try).
    #[inline]
    pub fn set_read_timeout(&mut self, timeout_ms: Option<u32>) {
        self.read_timeout = timeout_ms;
    }

    /// Set the send timeout (`None` = forever, `Some(0)` = try).
    #[inline]
    pub fn set_write_timeout(&mut self, timeout_ms: Option<u32>) {
        self.write_timeout = timeout_ms;
    }

    /// Raw lwIP socket descriptor (diagnostics only).
    #[inline]
    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// At most 65,507 bytes. Start with 1,200 bytes until the path MTU is known.
    /// Send one datagram to `remote`.
    pub fn send_to(&mut self, buf: &[u8], remote: SocketAddrV4) -> Result<usize, Error> {
        let start = crate::os::systicks();
        loop {
            match super::datagram::send(self.fd, buf, remote) {
                Ok(n) => return Ok(n),
                Err(e) if lwip::is_eagain(&e) => {
                    if self.write_timeout == Some(0) {
                        return Err(Error::WouldBlock);
                    }
                    lwip::wait_ready_since(self.fd, true, self.write_timeout, start)?;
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
    pub fn recv_from(&mut self, buf: &mut [u8]) -> Result<(usize, SocketAddrV4), Error> {
        let start = crate::os::systicks();
        loop {
            match self.rx.receive(self.fd, buf) {
                Ok(v) => return Ok(v),
                Err(e) if lwip::is_eagain(&e) => {
                    if self.read_timeout == Some(0) {
                        return Err(Error::WouldBlock);
                    }
                    lwip::wait_ready_since(self.fd, false, self.read_timeout, start)?;
                }
                Err(e) if lwip::is_eintr(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for UdpSocket {
    fn drop(&mut self) {
        lwip::close_fd(self.fd);
    }
}

/// Resolve `host` to its first IPv4 address (`lwip_getaddrinfo` with
/// `SOCK_STREAM` hints, default netif selection as in `docs/net/net_abi.md` §3.4).
///
/// Blocking: may wait for a DNS response; call from a background thread or a
/// task where blocking is acceptable.  Zero allocation (stack buffers only).
pub fn resolve_v4(host: &str) -> Result<Ipv4Addr, Error> {
    lwip::resolve_v4_raw(host)
}

mod compat_io06 {
    use crate::io06::*;
    use crate::net::{Error, sync::TcpStream};
    impl old::Error for Error {
        fn kind(&self) -> old::ErrorKind {
            kind(self)
        }
    }
    error_types!(TcpStream<'_>);
    sync_io!(read TcpStream<'_>; write TcpStream<'_>);

    #[cfg(feature = "embassy")]
    use crate::net::async_io::AsyncTcpStream;
    #[cfg(feature = "embassy")]
    error_types!(AsyncTcpStream<'_>);
    #[cfg(feature = "embassy")]
    async_io!(read AsyncTcpStream<'_>; write AsyncTcpStream<'_>);
}
