//! BETA0905 bindings. Only used after the parent module's guards.

use super::{Callback, abi};
use core::mem::transmute;

pub(super) fn task_context() -> bool {
    #[cfg(target_arch = "arm")]
    {
        let cpsr: u32;
        // SAFETY: sample only. Require SVC/System and IRQ enabled.
        unsafe { core::arch::asm!("mrs {0}, cpsr",out(reg) cpsr,options(nostack,preserves_flags)) };
        matches!(cpsr & 0x9f, 0x13 | 0x1f)
    }
    #[cfg(not(target_arch = "arm"))]
    false
}

pub(super) fn word(a: usize) -> u32 {
    // SAFETY: fixed aligned words or range-checked live #311 objects. Never
    // used to dereference a pointer supplied to an audio callback.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

pub(super) fn byte(a: usize) -> u8 {
    // SAFETY: fixed control bytes or the open byte within a live #311 handle.
    unsafe { core::ptr::read_volatile(a as *const u8) }
}

pub(super) fn volume() -> u32 {
    // SAFETY: #316 takes no arguments, returns the full volume word.
    let get: extern "C" fn() -> u32 = unsafe { transmute(abi::VOLUME) };
    get()
}

pub(super) fn open(config: &'static [u32; 3], flags: u32) -> usize {
    // SAFETY: #311 reads three aligned words and returns an opaque handle or null.
    let open: extern "C" fn(*const u32, u32) -> usize = unsafe { transmute(abi::OPEN) };
    open(config.as_ptr(), flags)
}

pub(super) fn register(h: usize, cb: Callback) -> i32 {
    // SAFETY: live playback handle with flag 8. #317 stores a static
    // function pointer. There is no application context argument.
    let set: extern "C" fn(usize, Callback) -> i32 = unsafe { transmute(abi::PLAY_CB) };
    set(h, cb)
}

pub(super) fn close(h: usize) -> i32 {
    // SAFETY: #314 consumes the live handle once. Request stop, not drain.
    let close: extern "C" fn(usize, u32) -> i32 = unsafe { transmute(abi::CLOSE) };
    close(h, 1)
}

pub(super) fn write(h: usize, block: &[u8]) -> i32 {
    // SAFETY: #313 in verified mode 1 only copies data during this call.
    // No application pointer is given to a callback or queued for later use.
    let write: extern "C" fn(usize, *const u8, u32) -> i32 = unsafe { transmute(abi::WRITE) };
    write(h, block.as_ptr(), block.len() as u32)
}

pub(super) fn read(h: usize, block: &mut [u8]) -> i32 {
    // SAFETY: #312 dequeues into OSLO storage first, checks capacity and
    // copies synchronously. The fixed logger never receives this pointer.
    let read: extern "C" fn(usize, *mut u8, u32) -> i32 = unsafe { transmute(abi::READ) };
    read(h, block.as_mut_ptr(), block.len() as u32)
}
