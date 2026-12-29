//! `ec200a-rt` — runtime glue between OSLO and the application image.
//!
//! This crate owns everything that must match the OSLO <-> APP contract
//! (`docs/abi/boot_abi.md`):
//!
//! * the **16-byte header** at `0x07330000`:
//!   `[entry0|1, entry4|1, entry8|1, 0]` (three Thumb pointers),
//! * the three ARM entry shims `entry0` / `entry4` / `entry8` with their
//!   Thumb stubs in `.text.stubs`,
//! * `.bss` clearing in `entry0`,
//! * the **base-version guard** in `entry8` (`r0 == 0x06B51BBC` and
//!   `[0x06BF2F84] == 0x06ACB071`, BETA0002 / BETA0905 only),
//! * task creation for the application entry symbol `rust_main`,
//! * the `panic_handler` (never calls into OSLO).
//!
//! Use `#[ec200a_rt::entry]` on `fn main() -> !`, or supply the
//! legacy `extern "C" fn rust_main(arg: usize)` symbol and link anchor.
//! The Thumb task stub `rust_task_stub` jumps to that symbol in either case.
//!
//! Entry contract (verified):
//! * `[app+0]` — tail-jumped from OSLO `quec_init` (`bx`, lr = Thumb
//!   `0x067CDF53`, r0 = `0x06B51BBC`).  Must return with `bx lr`; does nothing
//!   except clear `.bss` and store `r0` (no OS calls, no retained-RAM writes).
//! * `[app+4]` — called by OSLO `0x06854248` (`bl`); returns 0.
//! * `[app+8]` — called by OSLO `quec_open` task (`blx r1`, r0 = `0x06B51BB8`);
//!   creates the application task and returns normally (failure is only
//!   recorded — it must **never** reset the module).
//!
//! The link script `link.ld` (base `0x07330000`) is passed to the linker by the
//! application's `build.rs` as `-Tec200a.ld` via this crate's link search path.

#![no_std]

pub use ec200a_macros::entry;

pub mod crash;
#[cfg(feature = "embassy")]
pub mod embassy;

use core::arch::{asm, global_asm, naked_asm};
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut, null_mut, read_volatile, write_volatile};

use ec200a_sys::addr;
use ec200a_sys::diag;
use ec200a_sys::ffi::ql_rtos_task_create;

// Linker-provided symbols of the `.bss` range and the heap region (see `link.ld`).
unsafe extern "C" {
    static __bss_start: u8;
    static __bss_end: u8;
    static __heap_start: u8;
    static __heap_end: u8;
}

// ===========================================================================
// 1. Header + Thumb stubs
// ===========================================================================

// `.header` (0x07330000, 16 B): three Thumb entry pointers (bit0=1) + zero word.
//
// The stub labels are plain symbols (NOT `.thumb_func`): their value stays even,
// so `.word stub + 1` yields `addr | 1`; a `.thumb_func` label would already
// have bit0 set and `+1` would produce `addr + 2`.
//
// Stubs only touch r12 (AAPCS IP, caller-saved) and never modify lr, so
// `bx r12` enters ARM-state Rust with `lr` still holding OSLO's return address
// (Thumb, bit0=1); the Rust shim ends with `bx lr`, switching back to Thumb.
//
// `rust_task_stub` is the ThreadX task entry (passed as `rust_task_stub | 1`);
// it forwards `r0` (arg) to the application's `rust_main`.
global_asm!(
    r#"
    .syntax unified

    /* ---- APP header: must be the first bytes at 0x07330000 ---- */
    .section .header, "a"
    .p2align 2
    .word entry0_stub + 1
    .word entry4_stub + 1
    .word entry8_stub + 1
    .word 0

    /* ---- Thumb entry stubs: movw/movt r12, #<ARM fn>; bx r12 ---- */
    .section .text.stubs, "ax"
    .p2align 2
    .thumb
    .global entry0_stub
    .type entry0_stub, %object
entry0_stub:
    movw r12, #:lower16:entry0
    movt r12, #:upper16:entry0
    bx   r12

    .global entry4_stub
    .type entry4_stub, %object
entry4_stub:
    movw r12, #:lower16:entry4
    movt r12, #:upper16:entry4
    bx   r12

    .global entry8_stub
    .type entry8_stub, %object
entry8_stub:
    movw r12, #:lower16:entry8
    movt r12, #:upper16:entry8
    bx   r12

    /* ThreadX task entry: forwards r0 to the application's rust_main. */
    .global rust_task_stub
    .type rust_task_stub, %object
rust_task_stub:
    movw r12, #:lower16:rust_main
    movt r12, #:upper16:rust_main
    bx   r12

    .arm
    "#
);

/// Link anchor: the application references this symbol from a `.keep` static
/// so the linker pulls the runtime object (header + entry stubs) out of the
/// rlib archive.  Never read at run time.
#[used]
#[unsafe(no_mangle)]
pub static EC200A_RT_ANCHOR: u8 = 0;

// ===========================================================================
// 2. `[app+0]`: clear .bss, save r0, return 0
// ===========================================================================

/// `[app+0]` — entered from OSLO `quec_init` with `r0 = 0x06B51BBC`.
///
/// Only two things happen here: clear `.bss`, and stash `r0` in `.bss` for the
/// base-version guard.  **No** OS calls, **no** retained-RAM writes (DDR/OS is
/// not set up yet).  The ARM shim returns via `bx lr` (Thumb return address).
///
/// # Safety
/// OSLO loader only, with exclusive access to uninitialized APP RAM.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn entry0() -> u32 {
    naked_asm!(
        "push {{r4, lr}}",   // keep 8-byte stack alignment; save lr
        "bl {body}",         // r0 passes straight through to entry0_body
        "pop {{r4, lr}}",
        "bx lr",
        body = sym entry0_body,
    )
}

/// `entry0` payload: clear `[__bss_start, __bss_end)` byte-wise (volatile so
/// LLVM does not turn it into a `memset` call), then store `r0` in `OSLO_R0`.
///
/// # Safety
/// Called once by entry0 with writable BSS and no other users.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn entry0_body(r0: u32) -> u32 {
    let saved = r0;
    unsafe {
        let mut p = core::ptr::addr_of!(__bss_start) as *mut u8;
        let end = core::ptr::addr_of!(__bss_end);
        while (p as *const u8) < end {
            write_volatile(p, 0u8);
            p = p.add(1);
        }
        write_volatile(addr_of_mut!(OSLO_R0), saved);
    }
    0
}

// ===========================================================================
// 3. `[app+4]`: empty hook
// ===========================================================================

/// `[app+4]` — called by OSLO `0x06854248`; returns 0.
///
/// # Safety
/// Only from the OSLO hand-off with an aligned ARM stack.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn entry4() -> u32 {
    naked_asm!(
        "push {{r4, lr}}",
        "bl {body}",
        "pop {{r4, lr}}",
        "bx lr",
        body = sym entry4_body,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn entry4_body() -> u32 {
    0
}

// ===========================================================================
// 4. `[app+8]`: base guard + task creation
// ===========================================================================

/// `[app+8]` — called by the OSLO `quec_open` task (`blx r1`).
///
/// # Safety
/// OSLO task hand-off only, after entry0 has initialized APP RAM.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn entry8() -> u32 {
    naked_asm!(
        "push {{r4, lr}}",
        "bl {body}",
        "pop {{r4, lr}}",
        "bx lr",
        body = sym entry8_body,
    )
}

/// Stack size passed to `ql_rtos_task_create` (original app used 0x10000).
pub const TASK_STACK_SIZE: u32 = 16 * 1024;
/// Priority passed to `ql_rtos_task_create` (original `quecpython_task` used 100).
pub const TASK_PRIO: u32 = 100;

/// Task name (static, used as `r3` of `ql_rtos_task_create`).
static TASK_NAME: [u8; 10] = *b"rust_main\0";
/// `ql_rtos_task_create` handle output slot (`.bss`, cleared by `entry0`).
static mut TASK_HANDLE: *mut u8 = null_mut();
/// `r0` captured by `[app+0]` (expected `0x06B51BBC`).
static mut OSLO_R0: u32 = 0;
/// Result of the guard / task creation (0 = task created, -1 = base mismatch).
static mut TASK_RC: i32 = 0;

unsafe extern "C" {
    fn rust_task_stub();
}

/// Base-version guard bits: bit0 = hand-off `r0` matches, bit1 = resolver slot
/// matches.  `0b11` means the running OSLO is BETA0002 / BETA0905.
#[inline(always)]
pub fn guard_bits(r0: u32, resolver_value: u32) -> u32 {
    let mut bits = 0u32;
    if r0 == addr::HANDOFF_R0_EXPECT {
        bits |= 1;
    }
    if resolver_value == addr::RESOLVER_EXPECT {
        bits |= 2;
    }
    bits
}

#[inline(always)]
fn task_entry() -> unsafe extern "C" fn(usize) {
    // `rust_task_stub` is a plain Thumb label (even symbol value); `| 1` gives
    // the Thumb function pointer expected by ThreadX.
    let addr = rust_task_stub as *const () as usize;
    unsafe { core::mem::transmute::<usize, unsafe extern "C" fn(usize)>(addr | 1) }
}

/// `entry8` payload.
///
/// 1. **Base guard** — reads `OSLO_R0` (saved by `[app+0]`) and the resolver
///    slot `[0x06BF2F84]`.  On mismatch (e.g. BETA0001 / BETA0606, whose slot
///    holds `0x04000092`) it records `-1` in `.bss` and returns 0 **without
///    touching any OSLO address**: no task is created, the module keeps
///    running (COM15 AT port stays alive).
/// 2. On match it records the diagnostic block (`0x07C7F100`) and calls
///    `ql_rtos_task_create`.  The return code is recorded and returned; a
///    failure is **never** turned into a reset.
///
/// # Safety
/// Called once by entry8 with the BETA resolver slot mapped and IRQ enabled.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn entry8_body() -> u32 {
    unsafe {
        let r0 = read_volatile(addr_of!(OSLO_R0));
        let resolver = read_volatile(addr::RESOLVER_SLOT_ADDR as *const u32);
        let bits = guard_bits(r0, resolver);
        if bits != 3 {
            TASK_RC = -1;
            return 0;
        }
        diag::write(diag::OFF_MAGIC, diag::DIAG_MAGIC);
        diag::write(diag::OFF_GUARD, bits);
        diag::write(diag::OFF_RESOLVER, resolver);

        let rc = ql_rtos_task_create(
            addr_of_mut!(TASK_HANDLE),
            TASK_STACK_SIZE,
            TASK_PRIO,
            TASK_NAME.as_ptr(),
            Some(task_entry()),
            null_mut(),
        );
        TASK_RC = rc;
        diag::write(diag::OFF_TASK_RC, rc as u32);
        rc as u32
    }
}

// ===========================================================================
// 5. Task diagnostics and heap region (no allocator in rt/hal)
// ===========================================================================

/// Record a startup failure in the APP task status word after OSLO hand-off.
pub fn record_task_error(code: u32) {
    // SAFETY: fixed retained field, after entry8, serialized on this core.
    critical_section::with(|_| unsafe { diag::write(diag::OFF_TASK_RC, code) });
}

/// Record the most recent heartbeat enqueue status and sequence number.
pub fn record_heartbeat(status: i32, tick: u32) {
    // SAFETY: fixed diagnostic fields after hand-off. No OS calls while masked.
    critical_section::with(|_| unsafe {
        diag::write(diag::OFF_WRITE_RC, status as u32);
        diag::write(diag::OFF_TICK, tick);
    });
}

/// Snapshot the current ARM stack pointer for on-target diagnostics only.
#[inline(always)]
pub fn stack_pointer() -> usize {
    let sp: usize;
    // SAFETY: reads a register, without touching the stack or flags.
    unsafe { asm!("mov {}, sp", out(reg) sp, options(nostack, preserves_flags)) };
    sp
}

/// Heap region exported by `link.ld`: `[__heap_start, __heap_end)`, 8-byte
/// aligned, strictly below `0x07470000` (OSLO data lives at `0x07480000`).
///
/// Returns `(start, size)`.  `ec200a-rt` / `ec200a-hal` never allocate: the
/// application decides how much of the region to hand to its own
/// `#[global_allocator]` (e.g. `examples/embassy_demo` initialises an
/// `embedded_alloc::LlffHeap` with this range).
#[inline(always)]
pub fn heap_region() -> (*mut u8, usize) {
    let start = core::ptr::addr_of!(__heap_start) as *mut u8;
    let end = core::ptr::addr_of!(__heap_end) as usize;
    let size = end.saturating_sub(start as usize);
    (start, size)
}

// ===========================================================================
// 6. OSLO hand-off access + dynamic resolver lookup
// ===========================================================================

/// Hand-off `r0` captured by `[app+0]` (`0x06B51BBC` on BETA0905).
///
/// `[r0 + 4]` points to the second OSLO table whose `+4` word is the
/// `ql_sym_lookup` resolver; `ec200a_sys::resolver` uses it for dynamic export
/// lookups (`docs/abi/oslo_exports.csv`).
#[inline(always)]
pub fn handoff_r0() -> u32 {
    unsafe { read_volatile(addr_of!(OSLO_R0)) }
}

/// Dynamic OSLO export lookup by name, using the hand-off `r0` saved by
/// `[app+0]`.  Returns the Thumb function address (bit0 = 1) or `None`.
///
/// # Safety
/// Call only after the hand-off (`[app+8]` / application task).
pub unsafe fn resolver_lookup(name: &str) -> Option<usize> {
    unsafe { ec200a_sys::resolver::lookup(handoff_r0(), name) }
}

// ===========================================================================
// 7. critical-section (ARMv7-R, nesting-safe CPSR IRQ save/restore)
// ===========================================================================

/// Critical-section implementation token for `critical-section` 1.x.
///
/// `acquire` saves the current `CPSR` and masks IRQ (`cpsid i`); `release`
/// writes the saved control bits back (`msr cpsr_c`).  Because the *previous*
/// IRQ mask state is restored instead of unconditionally re-enabling IRQs
/// (`cpsie i`), nested critical sections and callers that already had IRQs
/// disabled both behave correctly.
pub struct RtCriticalSection;

#[inline(always)]
fn irq_save_disable() -> u32 {
    let cpsr: u32;
    unsafe {
        asm!("mrs {0}, cpsr", "cpsid i", out(reg) cpsr, options(nostack, preserves_flags));
    }
    cpsr
}

#[inline(always)]
fn irq_restore(cpsr: u32) {
    unsafe {
        // Only the control byte (I/F/T/M) is written back; flags are untouched.
        asm!("msr cpsr_c, {0}", in(reg) cpsr, options(nostack, preserves_flags));
    }
}

unsafe impl critical_section::Impl for RtCriticalSection {
    unsafe fn acquire() -> u32 {
        irq_save_disable()
    }

    unsafe fn release(restore_state: u32) {
        irq_restore(restore_state);
    }
}

// `critical-section` 1.x calls these two symbols (Rust ABI).  We define them
// directly instead of using `critical_section::set_impl!` because that macro
// still emits a bare `#[no_mangle]`, which is rejected in edition 2024 crates.
#[unsafe(no_mangle)]
unsafe fn _critical_section_1_0_acquire() -> u32 {
    irq_save_disable()
}

#[unsafe(no_mangle)]
unsafe fn _critical_section_1_0_release(restore_state: u32) {
    irq_restore(restore_state);
}

// ===========================================================================
// 8. Panic handler: never calls OSLO; bkpt + spin
// ===========================================================================

// No retained RAM access during early entry or on an incompatible base.
/// Arm the retained-RAM panic recorder for this boot after the OSLO handoff.
/// Call once from the application task. This never writes NV or installs the
/// separate OSLO fatal-output callback. Incompatible bases remain disarmed.
pub fn enable_panic_record() {
    // SAFETY: the OSLO resolver slot is mapped throughout the application task.
    let resolver = unsafe { read_volatile(addr::RESOLVER_SLOT_ADDR as *const u32) };
    if guard_bits(handoff_r0(), resolver) == 3 {
        CAPTURE_READY.store(true, core::sync::atomic::Ordering::Release);
    }
}

static CAPTURE_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    if CAPTURE_READY.load(core::sync::atomic::Ordering::Acquire) {
        crash::panic_record::capture(_info.location());
    }
    loop {
        unsafe {
            asm!("bkpt #0", options(nostack, preserves_flags));
        }
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::empty_loop)] // Unreachable abort-profile ABI stub. Never enter OSLO.
pub extern "C" fn _Unwind_Resume() -> ! {
    loop {}
}
