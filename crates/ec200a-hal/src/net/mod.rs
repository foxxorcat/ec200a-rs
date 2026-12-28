//! `ec200a_hal::net` — EC200A cellular management + lwIP sockets, **zero-allocation**
//! (feature `net` of `ec200a-hal`).
//!
//! Uses `ec200a-sys` (OSLO exports), [`crate::os`] (global lwIP mutex, reactor
//! thread, clock) and `embedded-io` (sync traits); the optional `embassy`
//! feature adds `embedded-io-async` + `embassy-time` for the async API.  No
//! `alloc` or global allocator in Rust. OSLO owns the internal TLS buffers.
//!
//! | module | role |
//! |---|---|
//! | [`cellular`] | [`cellular::Modem`] / [`cellular::DataCall`]: SIM card status, network registration status, explicit PDP activation (`ql_start_data_call`), IPv4 / primary+secondary DNS as `Ipv4Addr` |
//! | [`events`] and [`sms`] | SMS arrivals, storage usage, explicit read and single-segment send. No automatic reply or deletion. |
//! | [`usbnet`] | Running mode and CID status. Persistent or disruptive changes require `cellular-control`. |
//! | `eth` (feature `eth`) | Experimental BETA0905 RMII snapshot, bounded MDIO reads, explicit YT8512H control and NV provisioning. Control calls bypass the socket lock. Quiesce other users first. |
//! | [`sync`] | [`sync::TcpStream`] (connect, timeouts, `embedded-io::{Read, Write}`), [`sync::TcpListener`] (bind/listen/accept), [`sync::UdpSocket`], [`sync::resolve_v4`] |
//! | `async_io` (`feature = "embassy"`) | One ThreadX `net_reactor` with 8 slots shared by `async_io::AsyncTcpStream`, `async_io::AsyncTcpListener` and `async_io::AsyncUdpSocket` |
//!
//! ## Threading and coexistence
//! * Call [`init`] once (after the OS hand-off) before any network/socket API;
//!   it creates the global lwIP lock (`crate::os::Mutex<()>`).  Every lwIP
//!   call is serialized by that lock, and blocking waits only hold it for
//!   20 ms `lwip_select` slices — so **sync sockets** (e.g. a background
//!   ThreadX thread using [`sync::TcpStream`]) and **async sockets** (embassy
//!   tasks driven by the reactor) work concurrently without blocking each
//!   other for long.
//! * Async setup: call `async_io::init` before using async sockets (it
//!   initializes the slot table and spawns the `net_reactor` ThreadX thread).
//! * The original APP's dial/activation facts (attach is automatic; PDP is
//!   NOT auto-activated unless `ql_set_auto_connect` was called, which the
//!   original C startup never did) are documented in `docs/net/net_abi.md` §1;
//!   [`cellular::Modem::start_data_call`] performs the explicit activation.
pub mod cellular;
mod datagram;
mod error;
/// Single-owner, fixed-size PDP, registration, SIM and SMS event stream.
pub mod events;
mod lwip;
pub mod netmgr;
/// SMSC, CPMS and explicit per-message operations in task context.
pub mod sms;
pub mod sync;
#[cfg(feature = "tls")]
pub mod tls;
pub mod usbnet;

// OSLO serializes individual AT commands, but QCELL also uses a shared
// completion flag/cache after the AT call. Don't overlap these transactions
// even across distinct Modem/UsbNet handles. Never mask IRQs or spin here.
fn at_transaction<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    use core::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    BUSY.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .map_err(|_| Error::WouldBlock)?;
    let result = f();
    BUSY.store(false, Ordering::Release);
    result
}

#[cfg(feature = "embassy")]
pub mod async_io;

// Re-export the trait crates so applications need no extra dependency:
// `use ec200a_hal::net::embedded_io::{Read, Write};` (sync) and, with feature
// `embassy`, `use ec200a_hal::net::embedded_io_async::{Read, Write};` (async).
pub use embedded_io;
#[cfg(feature = "embassy")]
pub use embedded_io_async;
pub use error::Error;

/// Initialize the global lwIP lock (`crate::os::Mutex<()>`).  Zero allocation.
///
/// Call once after the OS hand-off (before any [`cellular`], [`sync`] or
/// `async_io` operation).  Idempotent.  Does not touch the network itself.
pub fn init() -> Result<(), Error> {
    lwip::init()
}

/// True once [`init`] succeeded.
#[inline]
pub fn is_initialized() -> bool {
    lwip::is_initialized()
}

#[cfg(feature = "eth")]
pub mod eth;
