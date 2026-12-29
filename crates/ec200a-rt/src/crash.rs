//! OSLO fatal-output black box. Registration is explicit.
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

use ec200a_sys::addr::{self, ASSERT_ENTRY, crash};
use ec200a_sys::ffi::cache_clean_invalidate;

const FRAME: *const u32 = crash::EXCEPTION_FRAME as *const u32;
const RECORD: *mut CrashRecord = crash::RECORD as *mut CrashRecord;
include!("crash/record.rs");

pub mod panic_record;

// Reset by entry0. A retained record from an earlier boot is never appended to.
static mut ACTIVE: bool = false;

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

/// Invalidate the retained record and confirm the magic word after DSB.
/// A new capture sees an invalid header and starts again at generation one.
/// A pending panic or a busy capture refuses clearing.
pub fn clear() -> bool {
    critical_section::with(|_| unsafe {
        let Some(_access) = panic_record::writer() else {
            return false;
        };
        ACTIVE = false;
        write_volatile(&raw mut (*RECORD).magic, 0);
        flush_record();
        read_volatile(&raw const (*RECORD).magic) == 0
    })
}

/// Write a TEST record unless a pending Rust panic or busy capture prevents it.
pub fn write_test() {
    critical_section::with(|_| unsafe {
        let Some(_access) = panic_record::writer() else {
            return;
        };
        let r = begin_record();
        r.copy_exception_frame();
        r.append(b"TEST");
        ACTIVE = false;
        finish_record(r);
    });
}

/// Enable OSLO's alternate fatal output channel (main UART/AT on this image).
pub fn debug_main() {
    unsafe { write_volatile(crash::OUTPUT_SELECTOR as *mut u32, 0xDEAF_BEED) };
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
    let Some(_access) = panic_record::writer() else {
        return;
    };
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
        let Some(_access) = panic_record::writer() else {
            return;
        };
        let r = begin_record();
        r.copy_exception_frame();
        r.append(b"EXC");
        ACTIVE = true;
        finish_record(r);
    });
}

/// R4 at the OSLO post-formatter points to the completed fatal string. A plain
/// ASSERT may reach this after the early hook. Never refresh its saved frame.
/// # Safety
/// The trampoline must supply a readable, NUL-terminated fatal string or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn crash_capture_str(s: *const u8) {
    if s.is_null() {
        return;
    }
    critical_section::with(|_| unsafe {
        let Some(_access) = panic_record::writer() else {
            return;
        };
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
    ldr r0, ={selector}
    ldr r1, ={addend}
    ldr r0, [r0]
    adds r0, r0, r1
    bne periph_branch_taken
    movw r12, #{fallthrough_lo}
    movt r12, #{fallthrough_hi}
    bx r12
periph_branch_taken:
    movw r12, #{taken_lo}
    movt r12, #{taken_hi}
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
    selector = const crash::OUTPUT_SELECTOR,
    addend = const crash::OUTPUT_ADDEND,
    fallthrough_lo = const ((crash::FORMAT_ENTRY + 10) | 1) & 0xffff,
    fallthrough_hi = const (crash::FORMAT_ENTRY + 10) >> 16,
    taken_lo = const ((crash::FORMAT_ENTRY + 22) | 1) & 0xffff,
    taken_hi = const (crash::FORMAT_ENTRY + 22) >> 16,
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
    static periph_patch0: [u8; 10];
    static periph_assert_patch0: [u8; 10];
    static periph_exception_patch0: [u8; 8];
    static assert_orig: [u8; 10];
}

/// Install the three BETA0905 capture points in privileged RAM at startup.
/// Only call on the application thread before starting other tasks. Reject a
/// foreign prologue, partial install or mismatched firmware before any write.
/// Reinstalling this exact image is a no-op. No flash or fatal ROM hook.
pub fn install_crash_hook() -> i32 {
    // SAFETY: privileged single-core task, version checked below. Exclude
    // preemption across the complete fingerprint, patch and cache maintenance.
    let cpsr: u32;
    unsafe { asm!("mrs {}, cpsr", out(reg) cpsr, options(nostack, preserves_flags)) };
    if !matches!(cpsr & 0x9f, 0x13 | 0x1f) {
        return -1;
    }
    critical_section::with(|_| unsafe {
        let r0 = super::handoff_r0();
        let resolver = read_volatile(addr::RESOLVER_SLOT_ADDR as *const u32);
        if super::guard_bits(r0, resolver) != 3 {
            return -1;
        }

        // The post-format loads use PC-relative literals. Compare their
        // original instruction bytes and both literals with the replay code.
        let literals = crash::FORMAT_LITERALS as *const u32;
        if read_volatile(literals) != crash::OUTPUT_SELECTOR as u32
            || read_volatile(literals.add(1)) != crash::OUTPUT_ADDEND
        {
            return -1;
        }
        const FORMAT: [u8; 10] = [0xb2, 0x48, 0xb2, 0x49, 0, 0x68, 0x40, 0x18, 5, 0xd1];
        const EXCEPTION: [u8; 8] = [0, 0, 0x4f, 0xe1, 0x1e, 0xff, 0x2f, 0xe1];
        let sites = [
            (
                crash::FORMAT_ENTRY,
                FORMAT.as_ptr(),
                addr_of!(periph_patch0).cast::<u8>(),
                FORMAT.len(),
            ),
            (
                ASSERT_ENTRY,
                (addr_of!(assert_orig) as usize & !1) as *const u8,
                addr_of!(periph_assert_patch0).cast::<u8>(),
                10,
            ),
            (
                crash::EXCEPTION_ENTRY,
                EXCEPTION.as_ptr(),
                addr_of!(periph_exception_patch0).cast::<u8>(),
                EXCEPTION.len(),
            ),
        ];
        let matches = |target: usize, src: *const u8, len: usize| {
            (0..len).all(|i| read_volatile((target + i) as *const u8) == read_volatile(src.add(i)))
        };
        if sites
            .iter()
            .all(|&(dst, _, patch, len)| matches(dst, patch, len))
        {
            return 0;
        }
        if !sites
            .iter()
            .all(|&(dst, original, _, len)| matches(dst, original, len))
        {
            return -1;
        }
        for (dst, _, patch, len) in sites {
            core::ptr::copy_nonoverlapping(patch, dst as *mut u8, len);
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
