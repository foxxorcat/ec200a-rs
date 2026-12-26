//! Optional OSLO fatal-output black box (feature `crash`).
//!
//! `0x0676E490` is in the read-only OSLO code region.  The selected capture
//! point is the writable post-formatter at `0x0683DAFA` (region 4,
//! privileged RW), where R4 points to the complete NUL-terminated fatal text.
//! A ten-byte trampoline relocates the original first five halfwords: the two
//! PC-relative LDRs are rebuilt with local literals rather than executed at a
//! different PC.  It records the text and complete exception frame, then
//! returns to `0x0683DB04` so the original output and reset path still run.
//! No OSLO archive or flash is modified.  The enhanced fatal/exception paths
//! can bypass the post-formatter, so two earlier hooks are also installed:
//! Thumb ASSERT entry `0x0680958C` and ARM common exception helper
//! `0x069497A4`.  They retain ASSERT/EXC markers and the frame even when no
//! formatted fatal text is ever printed.

use core::arch::{asm, global_asm};
use core::mem::size_of;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};

use ec200a_sys::ffi::cache_clean_invalidate;

const TARGET: usize = 0x0683_DAFA;
const ASSERT_TARGET: usize = 0x0680_958C;
const EXCEPTION_TARGET: usize = 0x0694_97A4;
const RETURN: usize = TARGET + 11; // instruction at TARGET+10, Thumb pointer |1
// The BNE target is 0x0683DB10; its Thumb return pointer is 0x0683DB11.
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

fn flush_record() {
    // The retained region is non-cacheable in the normal MPU map, but perform
    // an explicit DCCMVAC + DSB as well: this is required for robustness if a
    // debug/early boot MPU map marks the line write-back.
    let mut address = RECORD as usize;
    let end = address + size_of::<CrashRecord>();
    while address < end {
        unsafe {
            asm!("mcr p15, 0, {0}, c7, c10, 1", in(reg) address, options(nostack, preserves_flags))
        };
        address += 32;
    }
    unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
}

fn finish_record(record: &mut CrashRecord) {
    record.length = size_of::<CrashRecord>() as u32;
    // Magic is part of the checksum.  Set it before calculating the digest,
    // otherwise a first capture can never pass record() validation.
    record.magic = MAGIC;
    record.checksum = checksum(record);
    flush_record();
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

/// Write a known-good TEST record and flush it.  The user can then perform a
/// normal reset and issue CRASH to verify retained-RAM persistence without
/// relying on any OSLO exception path.
pub fn write_test() {
    let record = rec();
    unsafe {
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
        for i in 0..WORDS {
            record.frame[i] = read_volatile(FRAME.add(i));
        }
        record.text[..4].copy_from_slice(b"TEST");
        record.text_len = 4;
        ACTIVE = true;
        finish_record(record);
    }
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

    // Relocated equivalent of the original ten bytes.  The first two LDRs
    // were PC-relative at 0x0683DAFA/FC, so replaying their raw halfwords at
    // this APP address would read the wrong literals.  Load the same values
    // from local literals, then preserve ADDS/BNE semantics.
    ldr r0, =0x06B21780
    ldr r1, =0x21504113
    ldr r0, [r0]
    adds r0, r0, r1
    bne periph_branch_taken
    movw r12, #0xDB05
    movt r12, #0x0683
    bx r12
periph_branch_taken:
    movw r12, #0xDB11
    movt r12, #0x0683
    bx r12

// ASSERT entry: preserve its original ten bytes (PUSH/MOV/MOV/MOV), then
// return to 0x06809597.  These instructions are not PC-relative.
    .thumb_func
periph_assert_trampoline:
    stmdb sp!, {{r0-r12, lr}}
    ldr r0, =assert_marker
    blx crash_capture_str
    ldmia sp!, {{r0-r12, lr}}
assert_orig0:
    .hword 0
assert_orig1:
    .hword 0
assert_orig2:
    .hword 0
assert_orig3:
    .hword 0
assert_orig4:
    .hword 0
    movw r12, #0x9597
    movt r12, #0x0680
    bx r12
periph_assert_patch0:
    movw r12, #:lower16:periph_assert_trampoline
periph_assert_patch1:
    movt r12, #:upper16:periph_assert_trampoline
    bx r12
    .ltorg

// Linker-generated absolute patch: movw/movt r12,trampoline|1; bx r12.
periph_patch0:
    movw r12, #:lower16:periph_crash_trampoline
periph_patch1:
    movt r12, #:upper16:periph_crash_trampoline
periph_patch2:
    bx r12
    .ltorg
assert_marker:
    .asciz "ASSERT"
    .align 2
"#
);

// The common exception helper is ARM and must return through the caller's LR.
// It is called after the frame at 0x06C05124 has been populated, before the
// plain/enhanced fatal split, so it covers Data/Prefetch/Undef and friends.
global_asm!(
    r#"
    .syntax unified
    .section .text.crash_exception, "ax", %progbits
    .arm
    .global periph_exception_trampoline
periph_exception_trampoline:
    stmdb sp!, {{r0-r12, lr}}
    ldr r0, =exception_marker
    bl crash_capture_str
    ldmia sp!, {{r0-r12, lr}}
    mrs r0, spsr
    bx lr
periph_exception_patch0:
    ldr pc, [pc, #-4]
    .word periph_exception_trampoline
exception_marker:
    .asciz "EXC"
    .align 2
"#
);

unsafe extern "C" {
    static periph_crash_trampoline: u8;
    static periph_patch0: u8;
    static periph_assert_patch0: u8;
    static periph_exception_patch0: u8;
    static mut assert_orig0: u16;
    static mut assert_orig1: u16;
    static mut assert_orig2: u16;
    static mut assert_orig3: u16;
    static mut assert_orig4: u16;
}

/// Install the optional fatal-output trampoline.  Returns 0 on success or if
/// already installed.  The patch is deliberately limited to the writable
/// post-format path; the read-only fatal entry is left untouched.
pub unsafe fn install_crash_hook() -> i32 {
    unsafe {
        let original = read_volatile(TARGET as *const u16);
        let patch0 = read_volatile(addr_of!(periph_patch0) as *const u16);
        if original != patch0 {
            // Relocate the post-format PC-relative LDRs explicitly; never
            // execute those original halfwords at a different PC.
            core::ptr::copy_nonoverlapping(addr_of!(periph_patch0), TARGET as *mut u8, 10);
        }

        let assert_original = read_volatile(ASSERT_TARGET as *const u16);
        let assert_patch0 = read_volatile(addr_of!(periph_assert_patch0) as *const u16);
        if assert_original != assert_patch0 {
            // ASSERT's first ten bytes are PUSH/MOV/MOV/MOV and are safe to
            // replay verbatim in the Thumb trampoline.
            write_volatile(addr_of_mut!(assert_orig0), assert_original);
            write_volatile(
                addr_of_mut!(assert_orig1),
                read_volatile((ASSERT_TARGET + 2) as *const u16),
            );
            write_volatile(
                addr_of_mut!(assert_orig2),
                read_volatile((ASSERT_TARGET + 4) as *const u16),
            );
            write_volatile(
                addr_of_mut!(assert_orig3),
                read_volatile((ASSERT_TARGET + 6) as *const u16),
            );
            write_volatile(
                addr_of_mut!(assert_orig4),
                read_volatile((ASSERT_TARGET + 8) as *const u16),
            );
            core::ptr::copy_nonoverlapping(
                addr_of!(periph_assert_patch0),
                ASSERT_TARGET as *mut u8,
                10,
            );
        }

        let exception_original = read_volatile(EXCEPTION_TARGET as *const u32);
        let exception_patch0 = read_volatile(addr_of!(periph_exception_patch0) as *const u32);
        if exception_original != exception_patch0 {
            // Eight bytes replace MRS SPSR + BX LR; the ARM trampoline repeats
            // those two instructions after recording and returns via old LR.
            core::ptr::copy_nonoverlapping(
                addr_of!(periph_exception_patch0),
                EXCEPTION_TARGET as *mut u8,
                8,
            );
        }

        // All code writes complete before the next OSLO instruction fetch.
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

#[allow(dead_code)]
fn _assert_layout() {
    let _ = addr_of!(periph_crash_trampoline);
}
