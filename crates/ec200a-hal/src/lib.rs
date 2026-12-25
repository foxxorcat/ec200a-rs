//! `ec200a-hal` — hardware / OS / network abstraction for the EC200A firmware.
//!
//! * [`port3`]    — the USB REPL virtual COM port (UART port 3): TX gate, open,
//!                  write, read, RX-length polling.
//! * [`download`] — soft download entry: write the OBM magic word, flush the
//!                  caches and reset the module.
//! * [`os`]       — zero-allocation OS primitives (`Semaphore`, `Mutex`,
//!                  `Queue`, `Task`, `block_on`, `systicks`) over OSLO's
//!                  ThreadX / `ql_rtos_*` exports.
//! * [`net`] (feature `net`) — EC200A cellular management (`Modem`/`DataCall`,
//!                  SIM/registration/PDP/IPv4+DNS) and lwIP sockets (blocking
//!                  [`net::sync`] +, with feature `embassy`,
//!                  [`net::async_io`]); zero-allocation, sync/async coexist.
//!
//! Everything here is a thin wrapper over `ec200a-sys` FFI (plus the optional
//! `embedded-io`/`embedded-io-async` traits on feature `net`/`embassy`).  The
//! crate is `#![no_std]`, zero-alloc and never declares a global allocator.
//! See `docs/usb_port3.md`, `docs/boot_abi.md` and `docs/net_abi.md`.

#![no_std]

pub mod download;
#[cfg(feature = "net")]
pub mod net;
pub mod os;
pub mod port3;
