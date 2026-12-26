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
//! `0x069497A4`. Software assertions save the caller at entry, independently
//! of the hardware exception frame and the post-formatter.

use core::arch::{asm, global_asm};
use core::mem::size_of;
use core::ptr::{addr_of, read_volatile, write_volatile};

use ec200a_sys::addr::{self, ASSERT_ENTRY};
use ec200a_sys::ffi::cache_clean_invalidate;

const TARGET: usize = 0x0683_DAFA;
const EXCEPTION_TARGET: usize = 0x0694_97A4;
const FRAME: *const u32 = 0x06C0_5124 as *const u32;
const RECORD: *mut CrashRecord = 0x07C7_F200 as *mut CrashRecord;
const MAGIC: u32 = 0x4853_5243; // "CRSH" little-endian
const TEXT_CAP: usize = 256;
const WORDS: usize = 19;
const STACK_WORDS: usize = 16;

/// R0..R14, PC, SPSR, DFSR, DFAR. For a software ASSERT, PC identifies the
/// hook and R12 (patch scratch), SPSR, DFSR and DFAR are unavailable (zero).
#[repr(C)]
pub struct CrashRecord {
    pub magic: u32,
    pub length: u32,
    pub checksum: u32,
    pub generation: u32,
    pub frame: [u32; WORDS],
    pub text_len: u32,
    pub text: [u8; TEXT_CAP],
    pub stack: [u32; STACK_WORDS],
    pub stack_valid: u32,
}

const _: () = assert!(size_of::<CrashRecord>() == 420);

// Reset by entry0. A retained record from an earlier boot is never appended to.
static mut ACTIVE: bool = false;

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
    unsafe { write_volatile(&mut record.magic, MAGIC) };
    let digest = checksum(record);
    unsafe { write_volatile(&mut record.checksum, digest) };
    flush_record();
}

fn valid(r: &CrashRecord) -> bool {
    r.magic == MAGIC
        && r.length as usize == size_of::<CrashRecord>()
        && r.text_len as usize <= TEXT_CAP
        && r.checksum == checksum(r)
}

/// Copy the record before printing. No reference into retained RAM survives
/// across a UART write or another capture.
pub fn record() -> Option<CrashRecord> {
    critical_section::with(|_| {
        let snapshot = unsafe { read_volatile(RECORD) };
        valid(&snapshot).then_some(snapshot)
    })
}

/// Call only with exclusive access to the retained record. Validate the
/// previous generation before zeroing any part of it, including the stack.
unsafe fn begin_record() -> &'static mut CrashRecord {
    unsafe {
        let old = &*RECORD;
        let next = if valid(old) {
            old.generation.wrapping_add(1)
        } else {
            1
        };
        core::ptr::write_bytes(RECORD, 0, 1);
        (*RECORD).generation = next;
        &mut *RECORD
    }
}

/// Invalidate the retained record and confirm the magic word after DSB.
/// A new capture sees an invalid header and starts again at generation one.
pub fn clear() -> bool {
    critical_section::with(|_| unsafe {
        ACTIVE = false;
        write_volatile(&raw mut (*RECORD).magic, 0);
        flush_record();
        read_volatile(&raw const (*RECORD).magic) == 0
    })
}

/// Write a known-good TEST record for a manual reset / retention check.
pub fn write_test() {
    critical_section::with(|_| unsafe {
        let r = begin_record();
        r.copy_exception_frame();
        r.append(b"TEST");
        ACTIVE = false;
        finish_record(r);
    });
}

/// Enable OSLO's alternate fatal output channel (main UART/AT on this image).
pub fn debug_main() {
    unsafe { write_volatile(0x06B2_1780 as *mut u32, 0xDEAF_BEED) };
}

// Bound every byte read to its original segment. The wrapper's writable
// message buffer is outside the six decompressed segments (IDA 0x068095F4).
fn readable_bytes(p: usize) -> usize {
    for &(base, end) in addr::OSLO_SEGMENTS {
        if (base..end).contains(&p) {
            return end - p;
        }
    }
    let app_end = addr_of!(super::__heap_end) as usize;
    if (addr::LOAD_BASE..app_end).contains(&p) {
        return app_end - p;
    }
    let end = addr::ASSERT_MESSAGE + 256;
    if (addr::ASSERT_MESSAGE..end).contains(&p) {
        end - p
    } else {
        0
    }
}

impl CrashRecord {
    pub fn is_assert(&self) -> bool {
        self.frame[15] == ASSERT_ENTRY as u32
    }

    fn copy_exception_frame(&mut self) {
        for (i, dst) in self.frame.iter_mut().enumerate() {
            *dst = unsafe { read_volatile(FRAME.add(i)) };
        }
    }

    fn copy_stack(&mut self, sp: usize) {
        // ThreadX accepts 4-byte alignment. Check the entire window before
        // the first load, using subtraction so a corrupt SP cannot wrap.
        let fits = |base, end| sp >= base && sp <= end - STACK_WORDS * 4;
        let app_start = addr_of!(super::__bss_start) as usize;
        let app_end = addr_of!(super::__heap_end) as usize;
        if sp & 3 != 0
            || !(fits(app_start, app_end)
                || addr::OSLO_STACK_RAM
                    .iter()
                    .any(|&(base, end)| fits(base, end)))
        {
            return;
        }
        for (i, word) in self.stack.iter_mut().enumerate() {
            *word = unsafe { read_volatile((sp + i * 4) as *const u32) };
        }
        self.stack_valid = 1;
    }

    fn push(&mut self, byte: u8) {
        if let Some(dst) = self.text.get_mut(self.text_len as usize) {
            *dst = byte;
            self.text_len += 1;
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push(b);
        }
    }

    fn decimal(&mut self, mut value: u32) {
        let mut digits = [0; 10];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        self.append(&digits[i..]);
    }

    fn argument(&mut self, p: usize) {
        // Even two truncated arguments, both suffixes, the five-digit line
        // and mode fit in 256 bytes (26 + 2 * (112 + 3)).
        let count = readable_bytes(p).min(112);
        if count == 0 {
            self.append(if p == 0 { b"<null>" } else { b"<invalid>" });
            return;
        }
        for i in 0..count {
            let b = unsafe { read_volatile((p + i) as *const u8) };
            if b == 0 {
                return;
            }
            self.push(if b.is_ascii_control() { b'?' } else { b });
        }
        self.append(b"...");
    }

    // IDA 0x06720E98 / 0x06760C62: expr, file, line, mode. No stack arg.
    // 0x068095D2 narrows line with UXTH. The warning branch at 0x068095C8
    // passes the full line to 0x0676E22C and ignores R0 (often NULL).
    fn format_assert(&mut self) {
        let [expr, file, line, mode, ..] = self.frame;
        self.append(b"ASSERT ");
        self.argument(file as usize);
        self.push(b':');
        self.decimal(if mode <= 1 { line & 0xffff } else { line });
        self.append(b" mode=");
        self.decimal(mode);
        if mode <= 1 {
            self.append(b" expr=");
            self.argument(expr as usize);
        } else {
            self.append(b" WARNING");
        }
    }
}

/// Saved block on the private stack: R0..R11, saved CPSR, entry LR.
#[unsafe(no_mangle)]
unsafe extern "C" fn crash_capture_assert(saved: &[u32; 14], sp: u32) {
    let r = unsafe { begin_record() };
    r.frame[..12].copy_from_slice(&saved[..12]);
    r.frame[13] = sp;
    r.frame[14] = saved[13];
    r.frame[15] = ASSERT_ENTRY as u32;
    r.copy_stack(sp as usize);
    r.format_assert();
    unsafe { ACTIVE = true };
    finish_record(r);
}

// A real exception starts a fresh record even if a warning returned earlier.
#[unsafe(no_mangle)]
unsafe extern "C" fn crash_capture_exception() {
    critical_section::with(|_| unsafe {
        let r = begin_record();
        r.copy_exception_frame();
        r.append(b"EXC");
        ACTIVE = true;
        finish_record(r);
    });
}

/// R4 at the OSLO post-formatter points to the completed fatal string. A plain
/// ASSERT may reach this after the early hook. Never refresh its saved frame.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crash_capture_str(s: *const u8) {
    if s.is_null() {
        return;
    }
    critical_section::with(|_| unsafe {
        let r = if ACTIVE { &mut *RECORD } else { begin_record() };
        if !r.is_assert() {
            r.copy_exception_frame();
        }
        if r.text_len != 0 {
            r.push(b' ');
        }
        let remaining = TEXT_CAP.saturating_sub(r.text_len as usize);
        for i in 0..remaining {
            let b = read_volatile(s.add(i));
            if b == 0 {
                break;
            }
            r.push(b);
        }
        ACTIVE = true;
        finish_record(r);
    });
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

// The absolute Thumb patch uses R12 (AAPCS scratch) to enter ARM state.
// Save SP to a local word in writable APP RAM *before* any stack access.
// IRQ/FIQ stay masked while this single-core capture owns the private stack.
    .balign 4
    .arm
    .type periph_assert_trampoline, %function
periph_assert_trampoline:
    mrs r12, cpsr
    cpsid if
    str sp, .Lentry_sp
    ldr sp, =.Lassert_stack_top
    push {{r0-r12, lr}}
    mov r0, sp
    ldr r1, .Lentry_sp
    bl crash_capture_assert
    pop {{r0-r12, lr}}
    ldr sp, .Lentry_sp
    msr cpsr_fsxc, r12
    ldr pc, .Lassert_replay
.Lentry_sp:
    .word 0
.Lassert_replay:
    .word assert_orig
    .ltorg

// IDA 0x0680958C..0x06809595. Check these exact ten bytes at install time.
// The next instruction at 0x06809596 (MOV R4,R3) remains in OSLO.
    .thumb
    .thumb_func
assert_orig:
    push.w {{r4-r8, lr}}
    mov r6, r0
    mov r7, r1
    mov r5, r2
    ldr.w pc, .Lassert_continue
    .balign 4
.Lassert_continue:
    .word {assert_return}
periph_assert_patch0:
    movw r12, #:lower16:periph_assert_trampoline
    movt r12, #:upper16:periph_assert_trampoline
    bx r12

// Linker-generated absolute patch: movw/movt r12,trampoline|1; bx r12.
periph_patch0:
    movw r12, #:lower16:periph_crash_trampoline
periph_patch1:
    movt r12, #:upper16:periph_crash_trampoline
periph_patch2:
    bx r12
    .ltorg

    .section .bss.assert_stack, "aw", %nobits
    .balign 8
    .space 1024
.Lassert_stack_top:
"#,
    assert_return = const (ASSERT_ENTRY + 10) | 1,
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
    bl crash_capture_exception
    ldmia sp!, {{r0-r12, lr}}
    mrs r0, spsr
    bx lr
periph_exception_patch0:
    ldr pc, [pc, #-4]
    .word periph_exception_trampoline
"#
);

unsafe extern "C" {
    static periph_patch0: u8;
    static periph_assert_patch0: u8;
    static periph_exception_patch0: u8;
    static assert_orig: u8;
}

/// Install the three capture points on BETA0905. Reject an unexpected ASSERT
/// prologue before modifying any code. The read-only fatal entry is untouched.
pub unsafe fn install_crash_hook() -> i32 {
    // Keep an IRQ or task switch from observing a partially installed patch.
    critical_section::with(|_| unsafe {
        // Clear the Thumb function pointer bit to compare instruction bytes.
        let original = (addr_of!(assert_orig) as usize & !1) as *const u8;
        let installed = addr_of!(periph_assert_patch0);
        let matches = |src: *const u8| {
            (0..10).all(|i| {
                read_volatile((ASSERT_ENTRY + i) as *const u8) == read_volatile(src.add(i))
            })
        };
        let install_assert = !matches(installed);
        if install_assert && !matches(original) {
            return -1;
        }

        let original = read_volatile(TARGET as *const u16);
        let patch0 = read_volatile(addr_of!(periph_patch0) as *const u16);
        if original != patch0 {
            // Relocate the post-format PC-relative LDRs explicitly; never
            // execute those original halfwords at a different PC.
            core::ptr::copy_nonoverlapping(addr_of!(periph_patch0), TARGET as *mut u8, 10);
        }

        if install_assert {
            core::ptr::copy_nonoverlapping(installed, ASSERT_ENTRY as *mut u8, 10);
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
        0
    })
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
