//! Retained-RAM diagnostic block at `0x07C7F100`.
//!
//! The region `0x07C00000..0x07C7FFFF` is Normal Non-cacheable shareable RAM
//! (MPU region 5, attr `0x130c`) and survives a warm reset, so a few words are
//! reserved to record what the app observed before a reset:
//!
//! | offset | field | written by |
//! |---|---|---|
//! | `+0x00` | magic `"GAID"` (`0x44494147`) | `[app+8]` (after the base guard passes) |
//! | `+0x04` | guard bits: bit0 `r0==0x06B51BBC`, bit1 resolver ok (`0b11` = pass) | `[app+8]` |
//! | `+0x08` | resolver value actually read from `[0x06BF2F84]` | `[app+8]` |
//! | `+0x0c` | `ql_rtos_task_create` return code (0 = ok) | `[app+8]` |
//! | `+0x10` | `*(u8*)0x06B32F54` before it was forced to 1 | `rust_main` |
//! | `+0x14` | `ql_uart_open(3, 115200, 0)` return code | `rust_main` |
//! | `+0x18` | last `write_all` return code (>0 = queued; <0 error) | `rust_main` |
//! | `+0x1c` | tick of the most recent heartbeat | `rust_main` |
//!
//! Nothing in `[app+0]` writes here: that entry runs before the OS/DDR setup.

use core::ptr::{read_volatile, write_volatile};

/// Base of the diagnostic block (same retained region as the FUSB flag).
pub const DIAG_ADDR: usize = 0x07C7_F100;

pub const DIAG_MAGIC: u32 = 0x4449_4147; // "GAID"

pub const OFF_MAGIC: usize = 0x00;
pub const OFF_GUARD: usize = 0x04;
pub const OFF_RESOLVER: usize = 0x08;
pub const OFF_TASK_RC: usize = 0x0c;
pub const OFF_GATE_BEFORE: usize = 0x10;
pub const OFF_OPEN_RC: usize = 0x14;
pub const OFF_WRITE_RC: usize = 0x18;
pub const OFF_TICK: usize = 0x1c;

/// Store one 32-bit diagnostic word.
///
/// # Safety
/// The caller must be running after OS/DDR setup (i.e. never from `[app+0]`).
#[inline(always)]
pub unsafe fn write(offset: usize, value: u32) {
    unsafe { write_volatile((DIAG_ADDR + offset) as *mut u32, value) };
}

/// Read back one 32-bit diagnostic word.
///
/// # Safety
/// Same as [`write`].
#[inline(always)]
pub unsafe fn read(offset: usize) -> u32 {
    unsafe { read_volatile((DIAG_ADDR + offset) as *const u32) }
}
