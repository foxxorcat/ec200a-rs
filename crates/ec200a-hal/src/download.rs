//! Soft download entry — the verified way to put the module into OBM
//! download (flash) mode from a running application.
//!
//! Verified sequence (real device, `4117db09…`):
//!
//! 1. write `0x444B4E4F` to `0x07C7F048` (`"ONKD"` bytes `4F 4E 4B 44`; OBM's
//!    `CheckForceDownload` at `0x07805848` compares this word),
//! 2. `dsb sy` + `dmb sy`,
//! 3. `cache_clean_invalidate()` (OSLO `0x0694763C`: ICIALLU + DCCISW + DSB/ISB),
//! 4. `dsb sy` + `isb`,
//! 5. best-effort prompt on the REPL port (`"DL magic set, reset to download\r\n"`),
//! 6. `ql_power_reset()` — the module resets ~1 s later; OBM sees the magic word
//!    (retained RAM) and enters download mode instead of booting the app.
//!
//! If `ql_power_reset()` returns, the function parks with 1 s sleeps and never
//! returns to the application loop.

use core::arch::asm;
use core::ptr::write_volatile;

use ec200a_sys::addr::{DL_MAGIC_ADDR, DL_MAGIC_BYTES};
use ec200a_sys::ffi::{cache_clean_invalidate, ql_power_reset, ql_rtos_task_sleep_ms};

use crate::port3;

/// Message written to the REPL port just before the reset (best effort).
pub const PROMPT: &[u8] = b"DL magic set, reset to download\r\n";

/// Put the module into soft download mode.  Never returns.
///
/// # Safety
/// Only call after BETA0905 hand-off in a task with the REPL open. Quiesce
/// storage operations first. This resets the entire module without returning.
#[unsafe(no_mangle)]
#[inline(never)]
pub unsafe extern "C" fn enter_download() -> ! {
    unsafe {
        // 1) magic word (single 32-bit store, little-endian bytes 4F 4E 4B 44)
        write_volatile(
            DL_MAGIC_ADDR as *mut u32,
            u32::from_le_bytes(DL_MAGIC_BYTES),
        );

        // 2) make the store visible before touching the caches
        asm!("dsb sy", "dmb sy", options(nostack, preserves_flags));

        // 3) full I/D cache clean + invalidate
        cache_clean_invalidate();

        // 4) barriers around the cache maintenance
        asm!("dsb sy", "isb", options(nostack, preserves_flags));

        // 5) best-effort user-visible prompt on the REPL port
        let _ = port3::write_all(PROMPT);

        // 6) reset (~1 s); if it returns, park here — never go back to the app loop
        ql_power_reset();
        loop {
            ql_rtos_task_sleep_ms(1000);
        }
    }
}
