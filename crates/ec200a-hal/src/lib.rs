//! `ec200a-hal` — HAL for the peripherals the application actually uses.
//!
//! * [`port3`]   — the USB REPL virtual COM port (UART port 3): TX gate, open,
//!                 write, read, RX-length polling.
//! * [`download`] — soft download entry: write the OBM magic word, flush the
//!                 caches and reset the module.
//!
//! Both are thin, verified wrappers over `ec200a-sys` FFI.  See
//! `docs/usb_port3.md` and `docs/boot_abi.md`.

#![no_std]

pub mod download;
pub mod port3;
