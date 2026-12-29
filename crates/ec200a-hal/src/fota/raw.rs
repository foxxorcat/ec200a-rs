//! Synchronous BETA0905 calls only. No callback or retained Rust pointer.
use ec200a_sys::{addr, ffi};

pub(super) fn cpsr() -> u32 {
    #[cfg(target_arch = "arm")]
    {
        let flags: u32;
        // SAFETY: sample status without changing it.
        unsafe {
            core::arch::asm!("mrs {0}, cpsr", out(reg) flags, options(nostack, preserves_flags))
        };
        flags
    }
    #[cfg(not(target_arch = "arm"))]
    0
}

pub(super) fn word(address: usize) -> u32 {
    // SAFETY: only aligned, mapped constant addresses from FOTA_PROBES.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

pub(super) fn has_task() -> bool {
    let mut task = core::ptr::null_mut();
    // SAFETY: checked stub, writable out parameter, no retained pointer.
    let rc = unsafe { ffi::ql_rtos_task_get_current_ref(&mut task) };
    rc == 0 && !task.is_null()
}

pub(super) fn downloading() -> bool {
    // SAFETY: fixed status byte on the checked firmware, advisory only.
    unsafe { core::ptr::read_volatile(addr::FOTA_DOWNLOADING as *const u8) != 0 }
}

pub(super) fn verify() -> i32 {
    // SAFETY: guarded task, checked fixed file, no arguments or callback.
    unsafe { ffi::ql_fota_image_verify() }
}

pub(super) fn commit() -> i32 {
    // SAFETY: same lease as #104, freshly checked file and explicit consent.
    unsafe { ffi::ql_updater_fota_param() }
}
