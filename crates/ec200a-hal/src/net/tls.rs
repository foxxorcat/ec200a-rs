//! OSLO TLS 1.2 client. See docs/net/tls_abi.md for firmware-specific evidence.
//!
//! Wrap a connected nonblocking socket and lend a stable workspace to the
//! session. No Rust heap. OSLO still needs >33 KiB per connection plus
//! handshake/certificates. Use only in tasks with interrupts enabled.
//! A deadline bounds network waits, not CPU time spent inside the library.

#[cfg(feature = "embassy")]
use super::async_io::AsyncTcpStream;
use super::{Error, lwip, sync::TcpStream};
use core::{ffi::CStr, marker::PhantomData, ptr, slice};
use ec200a_sys::ffi::tls as ffi;

const WANT_READ: i32 = -0x6900;
const WANT_WRITE: i32 = -0x6880;
const PEER_CLOSE_NOTIFY: i32 = -0x7880;
const X509_CERT_VERIFY_FAILED: i32 = -0x2700;
const SEND_FAILED: i32 = -78;
const RECV_FAILED: i32 = -76;

/// BETA0905 opaque slots. Each has 64 guard bytes above its rounded span.
#[repr(C, align(8))]
struct Slot<const N: usize>([u8; N]);

/// Exclusive caller-owned storage. It can be reused after the stream drops.
/// Prefer a static slot or a dedicated worker stack for the TLS client.
#[repr(C, align(8))]
pub struct TlsWorkspace {
    entropy: Slot<{ 632 + 64 }>,
    drbg: Slot<{ 320 + 64 }>,
    ca: Slot<{ 312 + 64 }>,
    config: Slot<{ 184 + 64 }>,
    ssl: Slot<{ 272 + 64 }>,
    fd: i32,
}

const _: () = assert!(core::mem::size_of::<TlsWorkspace>() == 2048);

impl TlsWorkspace {
    pub const fn new() -> Self {
        Self {
            entropy: Slot([0; 696]),
            drbg: Slot([0; 384]),
            ca: Slot([0; 376]),
            config: Slot([0; 248]),
            ssl: Slot([0; 336]),
            fd: -1,
        }
    }
}

impl Default for TlsWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

/// Authentication is an explicit choice. CA modes require a valid RTC and
/// exact DNS name. A PEM bundle must include its single trailing NUL.
#[derive(Clone, Copy)]
pub enum Verification<'a> {
    Pem(&'a CStr),
    Der(&'a [u8]),
    /// Lab use only. An unauthenticated peer can impersonate the server.
    InsecureSkipVerification,
}

/// Raw OSLO heap telemetry for repeated connection tests. It includes other
/// users of the OS heap, and does not measure the Rust APP heap.
pub fn oslo_free_heap() -> u32 {
    unsafe { ec200a_sys::ffi::ql_rtos_get_free_heap_size() }
}

fn bio_result(r: Result<usize, Error>, want: i32, failed: i32) -> i32 {
    match r {
        Ok(n) => n as i32,
        Err(e) if lwip::is_eagain(&e) || lwip::is_eintr(&e) => want,
        Err(_) => failed,
    }
}

// SAFETY: ssl_set_bio calls these synchronously with a stable fd word and
// OSLO's own live record buffer. The socket stays owned by the outer stream.
unsafe extern "C" fn bio_send(ctx: *mut u8, data: *const u8, len: u32) -> i32 {
    if len == 0 {
        return 0;
    }
    if ctx.is_null() || data.is_null() || len > isize::MAX as u32 {
        return SEND_FAILED;
    }
    let (fd, buf) = unsafe {
        (
            *ctx.cast::<i32>(),
            slice::from_raw_parts(data, len as usize),
        )
    };
    bio_result(lwip::send_nonblock(fd, buf), WANT_WRITE, SEND_FAILED)
}

unsafe extern "C" fn bio_recv(ctx: *mut u8, data: *mut u8, len: u32) -> i32 {
    if len == 0 {
        return 0;
    }
    if ctx.is_null() || data.is_null() || len > isize::MAX as u32 {
        return RECV_FAILED;
    }
    let (fd, buf) = unsafe {
        (
            *ctx.cast::<i32>(),
            slice::from_raw_parts_mut(data, len as usize),
        )
    };
    bio_result(lwip::recv_nonblock(fd, buf), WANT_READ, RECV_FAILED)
}

fn checked(rc: i32) -> Result<(), Error> {
    if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
}

// Raw pointers are derived once from disjoint fields. Do not reborrow the
// entire workspace while OSLO retains these pointers between calls.
struct Session<'a> {
    ssl: *mut u8,
    conf: *mut u8,
    ca: *mut u8,
    drbg: *mut u8,
    entropy: *mut u8,
    authenticated: bool,
    ready: bool,
    timeout_ms: u32,
    _borrow: PhantomData<&'a mut TlsWorkspace>,
}

enum Op<'b> {
    Handshake,
    Read(&'b mut [u8]),
    Write(&'b [u8]),
}
enum Step {
    Done(usize),
    WantRead,
    WantWrite,
}

impl<'a> Session<'a> {
    fn new(
        ws: &'a mut TlsWorkspace,
        fd: i32,
        host: &str,
        verify: Verification<'_>,
        timeout_ms: u32,
    ) -> Result<Self, Error> {
        if timeout_ms == 0
            || host.len() > 253
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || label
                        .bytes()
                        .any(|b| !(b.is_ascii_alphanumeric() || b == b'-'))
            })
        {
            return Err(Error::InvalidArg);
        }
        let mut name = [0u8; 254];
        name[..host.len()].copy_from_slice(host.as_bytes());
        ws.fd = fd;
        let session = Self {
            ssl: ws.ssl.0.as_mut_ptr(),
            conf: ws.config.0.as_mut_ptr(),
            ca: ws.ca.0.as_mut_ptr(),
            drbg: ws.drbg.0.as_mut_ptr(),
            entropy: ws.entropy.0.as_mut_ptr(),
            authenticated: !matches!(verify, Verification::InsecureSkipVerification),
            timeout_ms,
            ready: false,
            _borrow: PhantomData,
        };
        // SAFETY: all five init routines are infallible, all run before the
        // first early return. The guard owns subsequent partial allocations.
        unsafe {
            ffi::mbedtls_entropy_init(session.entropy);
            ffi::mbedtls_ctr_drbg_init(session.drbg);
            ffi::mbedtls_x509_crt_init(session.ca);
            ffi::mbedtls_ssl_config_init(session.conf);
            ffi::mbedtls_ssl_init(session.ssl);
            let tag = b"ec200a-rs/client";
            checked(ffi::mbedtls_ctr_drbg_seed(
                session.drbg,
                ffi::mbedtls_entropy_func,
                session.entropy,
                tag.as_ptr(),
                tag.len() as u32,
            ))?;
            checked(ffi::mbedtls_ssl_config_defaults(session.conf, 0, 0, 0))?;
            ffi::mbedtls_ssl_conf_min_version(session.conf, 3, 3);
            ffi::mbedtls_ssl_conf_max_version(session.conf, 3, 3);
            ffi::mbedtls_ssl_conf_rng(session.conf, ffi::mbedtls_ctr_drbg_random, session.drbg);
            match verify {
                Verification::Pem(pem) => {
                    let bytes = pem.to_bytes_with_nul();
                    if bytes.len() < 2 {
                        return Err(Error::InvalidArg);
                    }
                    checked(ffi::mbedtls_x509_crt_parse(
                        session.ca,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                    ))?;
                }
                Verification::Der(bytes) => {
                    if bytes.is_empty() {
                        return Err(Error::InvalidArg);
                    }
                    checked(ffi::mbedtls_x509_crt_parse_der(
                        session.ca,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                    ))?;
                }
                Verification::InsecureSkipVerification => {}
            }
            if session.authenticated {
                ffi::mbedtls_ssl_conf_ca_chain(session.conf, session.ca, ptr::null_mut());
                ffi::mbedtls_ssl_conf_authmode(session.conf, 2);
            } else {
                ffi::mbedtls_ssl_conf_authmode(session.conf, 0);
            }
            checked(ffi::mbedtls_ssl_setup(session.ssl, session.conf))?;
            checked(ffi::mbedtls_ssl_set_hostname(session.ssl, name.as_ptr()))?;
            ffi::mbedtls_ssl_set_bio(
                session.ssl,
                ptr::addr_of_mut!(ws.fd).cast(),
                bio_send,
                bio_recv,
                None,
            );
        }
        Ok(session)
    }

    // Mark unusable BEFORE the first try. A timeout, fatal error, or dropped
    // async future must never retry a pending write with another buffer.
    fn begin(&mut self, op: &Op<'_>) -> Result<u32, Error> {
        if !self.ready && !matches!(op, Op::Handshake) {
            return Err(Error::Socket(107));
        }
        self.ready = false;
        Ok(crate::os::systicks())
    }

    fn step(&mut self, op: &mut Op<'_>) -> Result<Step, Error> {
        // SAFETY: input and output borrows are held by op across all WANTs.
        let rc = unsafe {
            match op {
                Op::Handshake => ffi::mbedtls_ssl_handshake(self.ssl),
                Op::Read(b) => ffi::mbedtls_ssl_read(self.ssl, b.as_mut_ptr(), b.len() as u32),
                Op::Write(b) => ffi::mbedtls_ssl_write(self.ssl, b.as_ptr(), b.len() as u32),
            }
        };
        // A failed required handshake still owns the negotiating session.
        // #374 can read its flags only until the guard frees it. Never fall
        // back to a different auth mode, even for an empty/unavailable mask.
        if matches!(op, Op::Handshake)
            && (rc == X509_CERT_VERIFY_FAILED || (rc == 0 && self.authenticated))
        {
            let flags = unsafe { ffi::mbedtls_ssl_get_verify_result(self.ssl) };
            if rc != 0 || flags != 0 {
                return Err(Error::TlsVerify(flags));
            }
        }
        match rc {
            WANT_READ => return Ok(Step::WantRead),
            WANT_WRITE => return Ok(Step::WantWrite),
            PEER_CLOSE_NOTIFY if matches!(op, Op::Read(_)) => return Ok(Step::Done(0)),
            n if n < 0 => return Err(Error::Os(n)),
            _ => {}
        }
        if matches!(op, Op::Handshake) {
            checked(rc)?;
        }
        if matches!(op, Op::Write(_)) && rc == 0 {
            return Err(Error::Socket(104));
        }
        self.ready = true;
        Ok(Step::Done(rc as usize))
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // SAFETY: the owner drops this guard before its socket. Even an
        // unsuccessful close_notify must not delay or skip any free.
        unsafe {
            if self.ready {
                let _ = ffi::mbedtls_ssl_close_notify(self.ssl);
            }
            ffi::mbedtls_ssl_free(self.ssl);
            ffi::mbedtls_ssl_config_free(self.conf);
            ffi::mbedtls_x509_crt_free(self.ca);
            ffi::mbedtls_ctr_drbg_free(self.drbg);
            ffi::mbedtls_entropy_free(self.entropy);
        }
    }
}

/// Blocking TLS stream over an owned nonblocking TCP socket. An I/O error
/// retires the connection. Drop it before reusing its workspace.
pub struct TlsStream<'a> {
    session: Session<'a>,
    socket: TcpStream<'a>,
}

impl<'a> TlsStream<'a> {
    /// Perform the handshake, with a nonzero budget per operation in ms.
    pub fn connect(
        socket: TcpStream<'a>,
        workspace: &'a mut TlsWorkspace,
        host: &str,
        verify: Verification<'_>,
        timeout_ms: u32,
    ) -> Result<Self, Error> {
        let session = Session::new(workspace, socket.fd(), host, verify, timeout_ms)?;
        let mut this = Self { session, socket };
        this.drive(Op::Handshake)?;
        Ok(this)
    }

    /// Change the budget for subsequent read and write operations. Callers
    /// reading a fragmented message can pass its remaining time before each read.
    pub fn set_timeout_ms(&mut self, timeout_ms: u32) -> Result<(), Error> {
        if timeout_ms == 0 {
            return Err(Error::InvalidArg);
        }
        self.session.timeout_ms = timeout_ms;
        Ok(())
    }

    fn drive(&mut self, mut op: Op<'_>) -> Result<usize, Error> {
        let start = self.session.begin(&op)?;
        loop {
            let write = match self.session.step(&mut op)? {
                Step::Done(n) => return Ok(n),
                Step::WantWrite => true,
                Step::WantRead => false,
            };
            lwip::wait_ready_since(
                self.socket.fd(),
                write,
                Some(self.session.timeout_ms),
                start,
            )?;
        }
    }
}

impl embedded_io::ErrorType for TlsStream<'_> {
    type Error = Error;
}
impl embedded_io::Read for TlsStream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.drive(Op::Read(buf))
    }
}
impl embedded_io::Write for TlsStream<'_> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.drive(Op::Write(buf))
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.socket.flush()
    }
}

/// Network waits yield via the TCP stream's existing reactor slot. Crypto is
/// synchronous on the polling task. After cancellation drop the stream.
#[cfg(feature = "embassy")]
pub struct AsyncTlsStream<'a> {
    session: Session<'a>,
    socket: AsyncTcpStream<'a>,
}

#[cfg(feature = "embassy")]
impl<'a> AsyncTlsStream<'a> {
    pub async fn connect(
        socket: AsyncTcpStream<'a>,
        workspace: &'a mut TlsWorkspace,
        host: &str,
        verify: Verification<'_>,
        timeout_ms: u32,
    ) -> Result<Self, Error> {
        let session = Session::new(workspace, socket.fd(), host, verify, timeout_ms)?;
        let mut this = Self { session, socket };
        this.drive(Op::Handshake).await?;
        Ok(this)
    }

    async fn drive(&mut self, mut op: Op<'_>) -> Result<usize, Error> {
        let start = self.session.begin(&op)?;
        loop {
            let write = match self.session.step(&mut op)? {
                Step::Done(n) => return Ok(n),
                Step::WantWrite => true,
                Step::WantRead => false,
            };
            let remaining = self
                .session
                .timeout_ms
                .saturating_sub(lwip::elapsed_ms_since(start));
            if remaining == 0 {
                return Err(Error::Timeout);
            }
            self.socket.wait_ready(write, Some(remaining)).await?;
        }
    }
}

#[cfg(feature = "embassy")]
impl embedded_io_async::ErrorType for AsyncTlsStream<'_> {
    type Error = Error;
}
#[cfg(feature = "embassy")]
impl embedded_io_async::Read for AsyncTlsStream<'_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.drive(Op::Read(buf)).await
    }
}
#[cfg(feature = "embassy")]
impl embedded_io_async::Write for AsyncTlsStream<'_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.drive(Op::Write(buf)).await
    }
    async fn flush(&mut self) -> Result<(), Error> {
        self.socket.flush().await
    }
}
