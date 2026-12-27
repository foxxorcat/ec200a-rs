//! `ec200a-hal` — hardware / OS / network abstraction for the EC200A firmware.
//!
//! * [`port3`]    — the USB REPL virtual COM port (UART port 3): TX gate, open,
//!   write, read, RX-length polling.
//! * [`download`] — soft download entry: write the OBM magic word, flush the
//!   caches and reset the module.
//! * [`os`]       — zero-allocation OS primitives (`Semaphore`, `Mutex`,
//!   `Queue`, `Task`, `block_on`, `systicks`) over OSLO's
//!   ThreadX / `ql_rtos_*` exports.
//! * `peripherals` — singleton `Peripherals` + `Peri<'d, T>` ownership tokens
//!   (30 typed pins, UART/SPI/I2C pin-consumption constraints).
//! * `adc`, `rtc`, `wdt` (feature `periph`) — voltage sampling, calendar
//!   time and the OSLO software task watchdog.
//! * `pwm` (optional) — pin-exclusive PWM0/1 with shared gate management.
//! * `delay` — task-context `DelayNs` with a 5 ms ThreadX clock.
//! * `gpio`, `uart`, `spi`, `i2c`, `fs`, `pm` (feature `periph`) —
//!   typed blocking drivers; with feature `embassy`, async
//!   GPIO/EXTI, UART, SPI and I2C use HISR callbacks or the
//!   single semaphore-driven offload worker (priority 101).
//!   `embedded-hal` v1.0 + `embedded-io` traits and their async
//!   counterparts, still zero-alloc.
//! * `net` (feature `net`) — EC200A cellular management (`Modem`/`DataCall`,
//!   SIM/registration/PDP/IPv4+DNS) and lwIP sockets (blocking
//!   `net::sync` +, with feature `embassy`,
//!   `net::async_io`); zero-allocation, sync/async coexist.
//!
//! * `eh02` — legacy GPIO, delay, blocking SPI and I²C drivers.
//! * `eio06` — embedded-io 0.6 on enabled UART, Port3 and TCP streams.
//! * `rng` — explicitly seeded, non-cryptographic software PRNG.
//!
//! Hardware access wraps `ec200a-sys` FFI (plus the optional
//! `embedded-io`/`embedded-hal`/`embedded-io-async` traits on feature
//! `periph`/`net`/`embassy`).  The crate is `#![no_std]`, zero-alloc and never
//! declares a global allocator.  See `docs/abi/usb_port3.md`, `docs/abi/boot_abi.md`,
//! `docs/net/net_abi.md`, `docs/hal/pinout_periph.md` and `docs/abi/eth_pm_abi.md`.

#![no_std]

// Export the exact trait versions used here, including when only periph is on.
#[cfg(feature = "periph")]
pub use embedded_hal;
#[cfg(feature = "eh02")]
pub use embedded_hal_02;
#[cfg(all(feature = "periph", feature = "embassy"))]
pub use embedded_hal_async;
#[cfg(any(feature = "periph", feature = "net"))]
pub use embedded_io;
#[cfg(feature = "embassy")]
pub use embedded_io_async;
#[cfg(feature = "eio06")]
pub use {embedded_io_06, embedded_io_async_06};

#[cfg(feature = "eh02")]
mod compat02;
#[cfg(all(feature = "eio06", any(feature = "net", feature = "periph")))]
mod io06;

#[cfg(feature = "periph")]
pub mod adc;
#[cfg(feature = "periph")]
pub mod delay;
pub mod download;
#[cfg(feature = "periph")]
pub mod fs;
#[cfg(feature = "periph")]
pub mod gpio;
#[cfg(feature = "periph")]
pub mod i2c;
#[cfg(feature = "net")]
pub mod net;
pub mod os;
#[cfg(feature = "periph")]
pub mod periph;
#[cfg(feature = "periph")]
pub mod peripherals;
#[cfg(feature = "periph")]
pub mod pm;
pub mod port3;
pub mod prelude;
#[cfg(feature = "pwm")]
pub mod pwm;
#[cfg(feature = "rng")]
pub use rand_core;
#[cfg(feature = "rand-core-06")]
pub use rand_core_06;
#[cfg(feature = "rand-core-09")]
pub use rand_core_09;
#[cfg(feature = "rng")]
pub mod rng;
#[cfg(feature = "periph")]
pub mod rtc;
#[cfg(feature = "periph")]
pub mod spi;
pub mod sys;
#[cfg(feature = "periph")]
pub mod uart;
#[cfg(all(any(feature = "net", feature = "periph"), feature = "embassy"))]
pub(crate) mod waker;
#[cfg(feature = "periph")]
pub mod wdt;
#[cfg(all(feature = "periph", feature = "embassy"))]
pub(crate) mod worker;
