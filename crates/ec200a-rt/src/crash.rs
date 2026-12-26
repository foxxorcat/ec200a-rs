//! Optional OSLO fatal-output black box (feature `crash`).
//!
//! `0x0676E490` is in the read-only OSLO code region.  The selected capture
//! point is the writable post-formatter at `0x0683DAFA` (region 4,
//! privileged RW), where R4 points to the complete NUL-terminated fatal text.
//! A ten-byte trampoline preserves the original first five halfwords, records
//! the text and complete exception frame, then returns to `0x0683DB04` so the
//! original output and reset path still run.  No OSLO archive or flash is
//! modified.

use core::arch::{asm, global_asm};
use core::mem::size_of;
use core::ptr::{addr_of, addr_of_mut, null, read_volatile, write_volatile};

use ec200a_sys::ffi::cache_clean_invalidate;

const TARGET: usize = 0x0683_DAFA;
const RETURN: usize = TARGET + 11; // instruction at TARGET+10, Thumb pointer |1
const FRAME: *const u32 = 0x06C0_5124 as *const u32;
const RECORD: *mut CrashRecord = 0x07C7_F200 as *mut CrashRecord;
const MAGIC: u32 = 0x4853_5243; // "CRSH" little-endian
const TEXT_CAP: usize = 256;
const WORDS: usize = 19;

/// Retained crash record.  `frame` is a verbatim copy of the 19 words from
/// `0x06C05124`: R0..R14, PC, SPSR, DFSR, DFAR.
#[repr(C)]
pub struct CrashRecord {
    pub magic: u32,
    pub length: u32,
    pub checksum: u32,
    pub generation: u32,
    pub frame: [u32; WORDS],
    pub text_len: u32,
    pub text: [u8; TEXT_CAP],
}

static mut ACTIVE: bool = false;

#[inline]
fn rec() -> &'static mut CrashRecord {
    unsafe { &mut *RECORD }
}

fn checksum(record: &CrashRecord) -> u32 {
    let mut c = 0u32;
    let words = size_of::<CrashRecord>() / 4;
    for i in 0..words {
        if i == 2 {
            continue; // checksum field itself
        }
        let word = unsafe { read_volatile((record as *const CrashRecord as *const u32).add(i)) };
        c = c.rotate_left(1) ^ word;
    }
    c
}

fn finish_record(record: &mut CrashRecord) {
    record.length = size_of::<CrashRecord>() as u32;
    record.checksum = checksum(record);
    record.magic = MAGIC;
}

/// Return a valid retained record, if a previous fatal path produced one.
pub fn record() -> Option<&'static CrashRecord> {
    let record = unsafe { &*RECORD };
    if record.magic != MAGIC
        || record.length as usize != size_of::<CrashRecord>()
        || record.checksum != checksum(record)
    {
        None
    } else {
        Some(record)
    }
}

/// Clear the retained record.  The next fatal string starts a new generation.
pub fn clear() {
    unsafe { ACTIVE = false };
    let record = rec();
    record.magic = 0;
    record.length = 0;
    record.checksum = 0;
    record.text_len = 0;
}

/// Enable OSLO's alternate fatal output channel (main UART/AT on this image).
pub fn debug_main() {
    unsafe { write_volatile(0x06B2_1780 as *mut u32, 0xDEAF_BEED) };
}

/// Capture one complete formatted NUL-terminated string.  R0 is set from the
/// post-formatter's R4 before entering this function.  The frame is refreshed
/// on every string, but a plain ASSERT may not update it and can therefore be
/// stale; that distinction is part of the record's meaning, not a PC claim.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crash_capture_str(s: *const u8) {
    if s.is_null() {
        return;
    }
    let record = rec();
    unsafe {
        if !ACTIVE {
            // A cold boot may contain arbitrary bytes in retained RAM.  Only
            // a fully valid old record may contribute a generation number.
            let next = {
                let old = &*RECORD;
                if old.magic == MAGIC
                    && old.length as usize == size_of::<CrashRecord>()
                    && old.checksum == checksum(old)
                {
                    old.generation.wrapping_add(1)
                } else {
                    1
                }
            };
            core::ptr::write_bytes(
                record as *mut CrashRecord as *mut u8,
                0,
                size_of::<CrashRecord>(),
            );
            record.generation = next;
            record.text_len = 0;
            ACTIVE = true;
        }
        // Refresh on every string: an ASSERT may not populate the exception
        // frame, while a hard fault updates it before fatal output.
        for i in 0..WORDS {
            record.frame[i] = read_volatile(FRAME.add(i));
        }
        let start = record.text_len as usize;
        let mut n = 0usize;
        while start + n < TEXT_CAP {
            let b = read_volatile(s.add(n));
            if b == 0 {
                break;
            }
            record.text[start + n] = b;
            n += 1;
        }
        record.text_len = (start + n) as u32;
        finish_record(record);
    }
}

global_asm!(
    r#"
    .syntax unified
    .section .text.crash_trampoline, "ax", %progbits
    .thumb
    .global periph_crash_trampoline
    .thumb_func
periph_crash_trampoline:
    stmdb sp!, {{r0-r12, lr}}
    mov r0, r4
    blx crash_capture_str
    ldmia sp!, {{r0-r12, lr}}
periph_orig0:
    .hword 0
periph_orig1:
    .hword 0
periph_orig2:
    .hword 0
periph_orig3:
    .hword 0
periph_orig4:
    .hword 0
    movw r12, #0xDB05
    movt r12, #0x0683
    bx r12

// Linker-generated absolute patch: movw/movt r12,trampoline|1; bx r12.
periph_patch0:
    movw r12, #:lower16:periph_crash_trampoline
periph_patch1:
    movt r12, #:upper16:periph_crash_trampoline
periph_patch2:
    bx r12
"#
);

unsafe extern "C" {
    static periph_crash_trampoline: u8;
    static mut periph_orig0: u16;
    static mut periph_orig1: u16;
    static mut periph_orig2: u16;
    static mut periph_orig3: u16;
    static mut periph_orig4: u16;
    static periph_patch0: u8;
}

/// Install the optional fatal-output trampoline.  Returns 0 on success or if
/// already installed.  The patch is deliberately limited to the writable
/// post-format path; the read-only fatal entry is left untouched.
pub unsafe fn install_crash_hook() -> i32 {
    unsafe {
        let original = read_volatile(TARGET as *const u16);
        let patch0 = read_volatile(addr_of!(periph_patch0) as *const u16);
        if original == patch0 {
            return 0; // already patched by this build
        }
        // Preserve the original ten bytes (LDR/LDR/LDR/ADDS/BNE) in the
        // trampoline.  The exact original bytes are copied from RAM, not IDB.
        write_volatile(addr_of_mut!(periph_orig0), original);
        write_volatile(
            addr_of_mut!(periph_orig1),
            read_volatile((TARGET + 2) as *const u16),
        );
        write_volatile(
            addr_of_mut!(periph_orig2),
            read_volatile((TARGET + 4) as *const u16),
        );
        write_volatile(
            addr_of_mut!(periph_orig3),
            read_volatile((TARGET + 6) as *const u16),
        );
        write_volatile(
            addr_of_mut!(periph_orig4),
            read_volatile((TARGET + 8) as *const u16),
        );
        // Use the linker's own movw/movt/bx encoding, avoiding Thumb literal
        // PC encodings and branch-range relocation limits.
        core::ptr::copy_nonoverlapping(addr_of!(periph_patch0), TARGET as *mut u8, 10);
        // The cache routine performs full I/D clean+invalidate; barriers are
        // required before the next OSLO instruction fetch.
        asm!("dsb sy", options(nostack, preserves_flags));
        cache_clean_invalidate();
        asm!("dsb sy", "isb sy", options(nostack, preserves_flags));
        let _ = RETURN;
        0
    }
}

/// Convenience for apps that want to print the captured fatal text without
/// knowing the record layout.
pub fn text(record: &CrashRecord) -> &[u8] {
    let n = (record.text_len as usize).min(TEXT_CAP);
    &record.text[..n]
}

/// Whether a valid record contains any text.
pub fn has_text(record: &CrashRecord) -> bool {
    record.text_len != 0
}

/// Keep the NULL import and frame address visible to the linker in minimal
/// builds where only the record API is used.
#[allow(dead_code)]
fn _assert_layout() {
    let _ = null::<u8>();
    let _ = addr_of!(periph_crash_trampoline);
    let _ = addr_of!(periph_orig0);
    let _ = addr_of!(periph_orig1);
    let _ = addr_of!(periph_orig2);
}
