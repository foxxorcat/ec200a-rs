//! Error type shared by cellular and socket APIs.

/// Failure of a cellular management or lwIP socket operation.
///
/// Socket calls return `-1` with the error in `ql_get_soc_errno()`; OSLO
/// management calls return their own negative codes (see `docs/net/net_abi.md`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Caller passed an invalid argument (NULL/host too long/non-IPv4, ...).
    InvalidArg,
    /// Caller-provided destination is too short. No data copied.
    BufferTooSmall,
    /// UDP payload exceeds IPv4 limits (send) or was discarded in full
    /// (receive). The value is the datagram length in bytes.
    DatagramTooLarge(usize),
    /// An unexpected short transfer or inconsistent UDP boundary. After a
    /// receive error of this kind drop and rebind before receiving again.
    DatagramDesync,
    /// `ec200a_hal::net::init()` was not called before using the shared lwIP lock.
    NotInitialized,
    /// OSLO management call returned `rc` (negative; e.g. `-1` data call fail).
    Os(i32),
    /// X.509 validation failed. Contains OSLO's raw verify flags captured
    /// before session teardown. u32::MAX means no result was available.
    TlsVerify(u32),
    /// lwIP socket call failed with `errno` (positive: 115 EINPROGRESS,
    /// 11 EAGAIN, 111 ECONNREFUSED, ...).  Also used for `EBADF` (9).
    Socket(i32),
    /// Name resolution failed (`lwip_getaddrinfo` return / errno).
    Resolve(i32),
    /// Operation timed out (socket wait / connect timeout).
    Timeout,
    /// Non-blocking try on a socket that would block (`set_*_timeout(Some(0))`).
    WouldBlock,
    /// All async reactor slots are in use (fixed table of 8).
    NoSlot,
    /// TCP accepted no bytes from a nonempty write. No errno was reported.
    WriteZero,
}

impl Error {
    /// Underlying code (positive errno, negative OS code, or getaddrinfo rc).
    #[inline]
    pub const fn code(self) -> i32 {
        match self {
            Error::InvalidArg => -22,
            Error::BufferTooSmall => -105,
            Error::DatagramTooLarge(_) => -90,
            Error::DatagramDesync => -5,
            Error::NotInitialized => -19,
            Error::Os(rc) => rc,
            Error::TlsVerify(_) => -0x2700,
            Error::Socket(e) => e,
            Error::Resolve(rc) => rc,
            Error::Timeout => -110,
            Error::WouldBlock => 11,
            Error::NoSlot => -105,
            Error::WriteZero => -5, // HAL I/O error, not a sampled lwIP errno
        }
    }

    /// True when the error is a timeout / would-block condition.
    #[inline]
    pub const fn is_timeout(self) -> bool {
        matches!(self, Error::Timeout | Error::WouldBlock | Error::Socket(11))
    }

    /// True when the error is the "try again" errno (`EAGAIN`/`EWOULDBLOCK=11`).
    #[inline]
    pub const fn is_would_block(self) -> bool {
        matches!(self, Error::WouldBlock | Error::Socket(11))
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::InvalidArg => f.write_str("invalid argument"),
            Error::BufferTooSmall => f.write_str("buffer too small"),
            Error::DatagramTooLarge(n) => write!(f, "datagram too large ({n} bytes)"),
            Error::DatagramDesync => f.write_str("UDP boundary lost; rebind socket"),
            Error::NotInitialized => f.write_str("ec200a_hal::net not initialized"),
            Error::NoSlot => f.write_str("no free async socket slot"),
            Error::WriteZero => f.write_str("TCP write made no progress"),
            Error::Os(rc) => write!(f, "os error {}", rc),
            Error::TlsVerify(flags) => write!(
                f,
                "TLS certificate verification failed, flags={flags:#010x}"
            ),
            Error::Socket(e) => write!(f, "socket errno {}", e),
            Error::Resolve(rc) => write!(f, "resolve error {}", rc),
            Error::Timeout => f.write_str("timeout"),
            Error::WouldBlock => f.write_str("would block"),
        }
    }
}

impl core::error::Error for Error {}

/// `embedded-io` 0.7 has no `WouldBlock` kind: would-block conditions map to
/// `Other` (use [`Error::is_would_block`] to test them).
impl embedded_io::Error for Error {
    fn kind(&self) -> embedded_io::ErrorKind {
        match self {
            Error::WriteZero => embedded_io::ErrorKind::WriteZero,
            Error::Timeout => embedded_io::ErrorKind::TimedOut,
            Error::Socket(111) => embedded_io::ErrorKind::ConnectionRefused,
            Error::Socket(104) => embedded_io::ErrorKind::ConnectionReset,
            Error::Socket(9) => embedded_io::ErrorKind::NotConnected,
            Error::InvalidArg => embedded_io::ErrorKind::InvalidInput,
            Error::NotInitialized => embedded_io::ErrorKind::NotConnected,
            Error::Os(16) | Error::Os(22) => embedded_io::ErrorKind::InvalidInput,
            Error::Os(12) => embedded_io::ErrorKind::OutOfMemory,
            _ => embedded_io::ErrorKind::Other,
        }
    }
}
