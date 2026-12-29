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
//! * `adc`, `rtc`, `wdt` — voltage sampling, calendar
//!   time and the OSLO software task watchdog.
//! * `pwm` — pin-exclusive PWM0/1 with shared gate management.
//! * `delay` — task-context `DelayNs` with a 5 ms ThreadX clock.
//! * `gpio`, `uart`, `spi`, `i2c`, `fs`, `pm` —
//!   typed blocking drivers; with feature `embassy`, async
//!   GPIO/EXTI, UART, SPI and I2C use HISR callbacks or the
//!   single semaphore-driven offload worker (priority 101).
//!   `embedded-hal` v1.0 + `embedded-io` traits and their async
//!   counterparts, still zero-alloc.
//! * `net` — EC200A cellular management (`Modem`/`DataCall`,
//!   SIM/registration/PDP/IPv4+DNS) and lwIP sockets (blocking
//!   `net::sync` +, with feature `embassy`,
//!   `net::async_io`); zero-allocation, sync/async coexist.
//!
//! * `embedded_hal_02` — legacy GPIO, delay, blocking SPI and I²C drivers.
//! * `embedded_io_06` — embedded-io 0.6 on enabled UART, Port3 and TCP streams.
//! * `rng` — explicitly seeded, non-cryptographic software PRNG.
//!
//! Hardware access wraps `ec200a-sys` FFI. This crate is `#![no_std]`, zero-alloc and never
//! declares a global allocator.  See `docs/abi/usb_port3.md`, `docs/abi/boot_abi.md`,
//! `docs/net/net_abi.md`, `docs/hal/pinout_periph.md` and `docs/abi/eth_pm_abi.md`.

#![no_std]

// Export the exact trait versions used here.
pub use embedded_hal;
pub use embedded_hal_02;
#[cfg(feature = "embassy")]
pub use embedded_hal_async;
pub use embedded_io;
pub use embedded_io_06;
#[cfg(feature = "embassy")]
pub use embedded_io_async;
#[cfg(feature = "embassy")]
pub use embedded_io_async_06;

/// Use the SDK version of Embassy synchronization primitives without a second dependency.
pub use embassy_sync;
mod static_cell;
pub use static_cell::StaticCell;

mod compat02;
mod io06;

pub mod adc;
pub mod audio;
pub mod delay;
pub mod download;
pub mod fota;
pub mod fs;
pub mod gpio;
pub mod i2c;
pub mod net;
pub mod os;
pub mod periph;
pub mod peripherals;
pub mod pm;
pub mod port3;
pub mod prelude;
pub mod pwm;
pub use rand_core;
pub use rand_core_06;
pub use rand_core_09;
pub mod rng;
pub mod rtc;
pub mod spi;
pub mod sys;
pub mod uart;
#[cfg(feature = "embassy")]
pub(crate) mod waker;
pub mod wdt;
#[cfg(feature = "embassy")]
pub(crate) mod worker;

#[cfg(target_arch = "arm")]
pub mod console;
#[cfg(target_arch = "arm")]
pub mod os_diag;
