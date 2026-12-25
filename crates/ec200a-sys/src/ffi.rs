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

    /// `int ql_rtos_task_sleep_ms(u32 ms)`
    pub fn ql_rtos_task_sleep_ms(ms: u32) -> i32;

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
