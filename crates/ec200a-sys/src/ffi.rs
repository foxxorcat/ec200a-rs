//! C-ABI declarations of the OSLO firmware functions used by this workspace.
//!
//! The OSLO code is not linked into our ELF and has no ELF symbols.  Each
//! declaration below is therefore bound to its fixed **BETA0905** address by a
//! tiny interworking stub in section `.text.oslo_ffi`:
//!
//! * Thumb targets (address | 1): `movw r12, #lo; movt r12, #hi; bx r12`.
//!   The linker turns the ARM caller's `bl` into `blx <stub>`; `bx` keeps
//!   `lr`, so the firmware function returns directly to the Rust caller.
//!   `r12` (IP) is caller-saved by AAPCS and no ABI argument lives there, so
//!   all six argument registers / stack arguments pass through untouched.
//! * ARM target (`cache_clean_invalidate`, even address): `ldr r12, =addr; bx r12`.
//!
//! Stub addresses are checked against [`crate::addr`] by `tools/check_image.py`
//! (disassembly of the built ELF), and the ZIP is checked to carry the
//! matching BETA0905 firmware by `tools/verify_zip.py`.

use core::arch::global_asm;

global_asm!(
    r#"
    .syntax unified
    .section .text.oslo_ffi, "ax"
    .p2align 2
    .thumb

    /* Thumb firmware entry: 16-bit movw/movt + bx r12 (4 bytes + 4 bytes + 2 bytes). */
    .macro OSLO_THUMB_STUB name, lo, hi
    .global \name
    .thumb_func
    .type \name, %function
    \name:
        movw r12, #\lo
        movt r12, #\hi
        bx   r12
    .endm

    OSLO_THUMB_STUB ql_rtos_task_create,       0x3E61, 0x06A5   /* 0x06A53E61 */
    OSLO_THUMB_STUB ql_rtos_task_sleep_ms,     0x3EA7, 0x06A5   /* 0x06A53EA7 */
    OSLO_THUMB_STUB ql_rtos_semaphore_create,  0x3EB5, 0x06A5   /* 0x06A53EB5 */
    OSLO_THUMB_STUB ql_rtos_semaphore_wait,    0x3EB9, 0x06A5   /* 0x06A53EB9 */
    OSLO_THUMB_STUB ql_rtos_semaphore_release, 0x3EBD, 0x06A5   /* 0x06A53EBD */
    OSLO_THUMB_STUB ql_rtos_semaphore_delete,  0x3EC5, 0x06A5   /* 0x06A53EC5 */
    OSLO_THUMB_STUB ql_rtos_get_systicks,      0x3F15, 0x06A5   /* 0x06A53F15 */
    OSLO_THUMB_STUB ql_power_reset,            0x64A3, 0x06AB   /* 0x06AB64A3 */
    OSLO_THUMB_STUB ql_uart_open,              0x4BE5, 0x06A5   /* 0x06A54BE5 */
    OSLO_THUMB_STUB ql_uart_write,             0x5293, 0x06A5   /* 0x06A55293 */
    OSLO_THUMB_STUB ql_uart_read,              0x552B, 0x06A5   /* 0x06A5552B */
    OSLO_THUMB_STUB ql_uart_get_rx_data_len,   0x5639, 0x06A5   /* 0x06A55639 */

    /* ARM firmware entry (even address): load the address then branch. */
    .arm
    .global cache_clean_invalidate
    .type cache_clean_invalidate, %function
    cache_clean_invalidate:
        ldr r12, =0x0694763C
        bx  r12
    .ltorg
    "#
);

unsafe extern "C" {
    /// `int ql_rtos_task_create(void **handle, u32 stack_size, u32 prio,
    ///                          const char *name, void (*entry)(void *), void *arg)`
    ///
    /// `r0=handle`, `r1=stack_size`, `r2=prio`, `r3=name`, `[sp+0]=entry`,
    /// `[sp+4]=arg`; returns 0 on success.
    pub fn ql_rtos_task_create(
        handle: *mut *mut u8,
        stack_size: u32,
        prio: u32,
        name: *const u8,
        entry: Option<unsafe extern "C" fn(usize)>,
        arg: *mut u8,
    ) -> i32;

    /// `int ql_rtos_task_sleep_ms(u32 ms)` — `ms` in milliseconds (values < 5 are
    /// clamped to 5; the wrapper divides by 5 to get 5 ms ThreadX ticks).
    /// Returns `0` on success, `+19` when not in a task context (not a negative
    /// error code).
    pub fn ql_rtos_task_sleep_ms(ms: u32) -> i32;

    /// `int ql_rtos_semaphore_create(void **sem, u32 initial_count)`
    ///
    /// Creates a counting semaphore (OSA object type 11 / ThreadX semaphore) and
    /// stores its handle in `*sem`.  `initial_count` is the initial token count.
    /// Maximum count: `initial_count == 0` -> `0xFFFF_FFFE` (effectively
    /// unlimited, a "counting event" semaphore); `initial_count != 0` ->
    /// **max = initial_count** (so `initial_count = 1` is a binary semaphore and
    /// a second release returns `-1`).
    /// Returns `0` on success, negative error otherwise (`-1` invalid arg,
    /// `-6722` no memory, `-6729` pool/limit error, `-6726` called from ISR).
    /// Allocates a 44-byte OSA object + ThreadX semaphore.
    pub fn ql_rtos_semaphore_create(sem: *mut *mut u8, initial_count: u32) -> i32;

    /// `int ql_rtos_semaphore_wait(void *sem, u32 timeout_ms)`
    ///
    /// Waits for a token.  **`timeout_ms` is in milliseconds**: the wrapper
    /// divides by 5 (5 ms ThreadX tick; values 1..4 ms truncate to 0 ticks and
    /// return immediately) unless the value is one of the two special
    /// constants: `0xFFFF_FFFF` = wait forever (`TX_WAIT_FOREVER`), `0` = try.
    /// Returns `0` when a token was taken, **`-6711` on timeout** (ThreadX
    /// `TX_NO_INSTANCE` 0x0D -> OSA 12 -> `-6711`; also the code for an
    /// invalid/NULL handle), `-6737` = non-zero timeout from ISR, other
    /// negatives on error.
    pub fn ql_rtos_semaphore_wait(sem: *mut u8, timeout_ms: u32) -> i32;

    /// `int ql_rtos_semaphore_release(void *sem)`
    ///
    /// Releases one token (`tx_semaphore_put`).  Returns `0` on success,
    /// `-1` if the semaphore is already at its maximum count (unsigned
    /// compare), other negatives on error.  **ISR-safe and non-blocking**
    /// (no task-context check); used by the `__pender` callback.
    pub fn ql_rtos_semaphore_release(sem: *mut u8) -> i32;

    /// `int ql_rtos_semaphore_delete(void *sem)` — deletes the semaphore and
    /// frees its 44-byte object; `-6726` from ISR.
    pub fn ql_rtos_semaphore_delete(sem: *mut u8) -> i32;

    /// `u32 ql_rtos_get_systicks(void)` — ThreadX tick counter
    /// (`*(u32*)0x06B47AB8`, read under an IRQ-disabled critical section).
    /// **1 tick = 5 ms (200 Hz)**; 32-bit, wraps after ~248.5 days.  No locks,
    /// safe from task or ISR context once the OS tick timer runs.
    /// See `docs/memory_map.md` §5 / `docs/boot_abi.md` §6.2.
    pub fn ql_rtos_get_systicks() -> u32;

    /// `void ql_power_reset(void)` — resets the module ~1 s later.
    pub fn ql_power_reset();

    /// `int ql_uart_open(u32 port, u32 baud, u32 cfg_b)`
    pub fn ql_uart_open(port: u32, baud: u32, cfg_b: u32) -> i32;

    /// `int ql_uart_write(u32 port, const void *buf, u32 len)`
    pub fn ql_uart_write(port: u32, buf: *const u8, len: u32) -> i32;

    /// `int ql_uart_read(u32 port, void *buf, u32 len)`
    pub fn ql_uart_read(port: u32, buf: *mut u8, len: u32) -> i32;

    /// `int ql_uart_get_rx_data_len(u32 port)`
    pub fn ql_uart_get_rx_data_len(port: u32) -> i32;

    /// `void cache_clean_invalidate(void)` — full I/D cache clean+invalidate.
    pub fn cache_clean_invalidate();
}
