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
    OSLO_THUMB_STUB ql_rtos_task_delete,       0x3E85, 0x06A5   /* 0x06A53E85 */
    OSLO_THUMB_STUB ql_rtos_task_get_current_ref, 0x3E8D, 0x06A5 /* 0x06A53E8D */
    OSLO_THUMB_STUB ql_rtos_mutex_create,      0x3EC9, 0x06A5   /* 0x06A53EC9 */
    OSLO_THUMB_STUB ql_rtos_mutex_lock,        0x3ECD, 0x06A5   /* 0x06A53ECD */
    OSLO_THUMB_STUB ql_rtos_mutex_try_lock,    0x3ED1, 0x06A5   /* 0x06A53ED1 */
    OSLO_THUMB_STUB ql_rtos_mutex_unlock,      0x3ED5, 0x06A5   /* 0x06A53ED5 */
    OSLO_THUMB_STUB ql_rtos_mutex_delete,      0x3ED9, 0x06A5   /* 0x06A53ED9 */
    OSLO_THUMB_STUB ql_rtos_queue_create,      0x3EDD, 0x06A5   /* 0x06A53EDD */
    OSLO_THUMB_STUB ql_rtos_queue_wait,        0x3EE1, 0x06A5   /* 0x06A53EE1 */
    OSLO_THUMB_STUB ql_rtos_queue_release,     0x3EE5, 0x06A5   /* 0x06A53EE5 */
    OSLO_THUMB_STUB ql_rtos_queue_get_cnt,     0x3EE9, 0x06A5   /* 0x06A53EE9 */
    OSLO_THUMB_STUB ql_rtos_queue_delete,      0x3EED, 0x06A5   /* 0x06A53EED */
    OSLO_THUMB_STUB ql_rtos_flag_create,       0x3F1B, 0x06A5   /* 0x06A53F1B */
    OSLO_THUMB_STUB ql_rtos_flag_wait,         0x3F1F, 0x06A5   /* 0x06A53F1F */
    OSLO_THUMB_STUB ql_rtos_flag_release,      0x3F2F, 0x06A5   /* 0x06A53F2F */
    OSLO_THUMB_STUB ql_rtos_flag_delete,       0x3F43, 0x06A5   /* 0x06A53F43 */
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

    /// `int ql_rtos_task_delete(void *handle)`
    ///
    /// `NULL` (or the current task's own ref) means **self-delete**: the
    /// adapter posts `{self=1, current_ref}` to the OSA task-command queue
    /// (`[0x06B546CC]`, 8-byte value message, wait=0), then yields once
    /// (`sleep_s(0)` -> `tx_thread_sleep(0)`) and returns `0`; the actual
    /// deletion is done asynchronously by the OSA worker that drains that
    /// queue.  A handle of another task is validated (`0x6A859FA`) and
    /// `{0, handle}` is posted; returns `0` (asynchronous).  Negative on
    /// validation/queue errors.
    pub fn ql_rtos_task_delete(handle: *mut u8) -> i32;

    /// `int ql_rtos_task_get_current_ref(void **ref)`
    ///
    /// Writes the calling task's OSA reference (`[0x06B47A8C]`) into `*ref`
    /// and returns `0`; writes `NULL` when there is no current reference or
    /// its `+44` field is `<= 2` (system task).  Verified chain:
    /// `0x06A53E8C -> 0x06A85AB2` → `0x675ED70(ref)`; the stub passes `r0`
    /// through, so the first argument is the **out pointer** (not a return
    /// value — the historical `void *(void)` note was wrong).  A `NULL` out
    /// pointer triggers an OSA assert.
    pub fn ql_rtos_task_get_current_ref(out_ref: *mut *mut u8) -> i32;

    /// `int ql_rtos_mutex_create(void **mtx)` — creates a 44-byte OSA object
    /// with **initial = 1, max = 1** (same `OsaSemaphoreCreate` core as the
    /// counting semaphore, type 11) — i.e. a binary-semaphore-style lock,
    /// **not** a recursive ThreadX mutex.  Handle written to `*mtx`; no count
    /// argument.  `0` on success, negative error otherwise (`-6722` no memory,
    /// `-6728` alloc fail, ...).
    pub fn ql_rtos_mutex_create(mtx: *mut *mut u8) -> i32;

    /// `int ql_rtos_mutex_lock(void *mtx, u32 timeout_ms)`
    ///
    /// **`timeout_ms` is milliseconds**: `0xFFFF_FFFF` (forever) and `0` (try)
    /// are passed through, others `/5` (5 ms ticks; 1..4 ms → 0 ticks = try).
    /// **Non-recursive** — it runs the same wait core as `semaphore_wait`
    /// (`0x680AE54` → `0x68483D0` → kernel get), so a second lock by the owner
    /// blocks/times out.  `0` = acquired; **`-6711` on timeout or busy**
    /// (ThreadX `TX_NO_INSTANCE` 0x0D → OSA 12 → `-6711`, same as
    /// `semaphore_wait`); `-6737` = non-zero timeout from ISR; `-6737` =
    /// `NULL` handle (adapter check); `-6726` = not in a usable task context.
    pub fn ql_rtos_mutex_lock(mtx: *mut u8, timeout_ms: u32) -> i32;

    /// `int ql_rtos_mutex_try_lock(void *mtx)` — non-blocking acquire (wait
    /// core with 0 ticks); `0` = acquired, **`-6711` when already held**;
    /// invalid/NULL handle → `-6711`.
    pub fn ql_rtos_mutex_try_lock(mtx: *mut u8) -> i32;

    /// `int ql_rtos_mutex_unlock(void *mtx)` — releases the token (same
    /// release core as the semaphore; **no owner check**, so any task may
    /// unlock).  `0` on success; **`-1`** when the count is already at max
    /// (already unlocked); invalid handle → `-6711`.
    pub fn ql_rtos_mutex_unlock(mtx: *mut u8) -> i32;

    /// `int ql_rtos_mutex_delete(void *mtx)` — deletes the object + its OSA
    /// object (same core as `semaphore_delete`); ISR → `-6726`.
    pub fn ql_rtos_mutex_delete(mtx: *mut u8) -> i32;

    /// `int ql_rtos_queue_create(void **q, u32 msg_size, u32 max_msgs)`
    ///
    /// Creates an OSA message queue (ThreadX `tx_queue_create` shape).
    /// `msg_size` is in **bytes**, rounded up to 4-byte words
    /// (`words = (msg_size+3)>>2`); OSA allocates `(msg_size+4) * max_msgs`
    /// bytes of value-copy storage (one extra header word per message), so the
    /// queue holds exactly `max_msgs` messages.  **`msg_size > 256` → `-6743`**
    /// (OSA raw status 9); allocation failure → `-6728`; `NULL` out → assert.
    /// No explicit `max_msgs` cap (only the allocation size).  The adapter
    /// builds the name `"queue_%d"` itself and passes `(out, name, msg_size,
    /// max_msgs, type=11)` to OSA.
    pub fn ql_rtos_queue_create(q: *mut *mut u8, msg_size: u32, max_msgs: u32) -> i32;

    /// `int ql_rtos_queue_wait(void *q, void *buf, u32 size, u32 timeout_ms)`
    ///
    /// Waits for a message and copies it into `buf` (value-copy queue; ThreadX
    /// copies `msg_size` bytes from the queue storage).  `size` is forwarded
    /// verbatim to the low-RAM queue shim (argument order verified; whether the
    /// shim requires `size == msg_size` was not statically verified — pass the
    /// queue's `msg_size`).  Timeout in **ms**: `0xFFFF_FFFF` = forever, `0` =
    /// try, others `/5`.  `0` = received; timeout/empty → **`-6711`** (same
    /// `TX_NO_INSTANCE` → OSA 12 mapping as `semaphore_wait`); other negatives
    /// per §6.6.  ISR: only `timeout_ms = 0` is meaningful; the exact ISR error
    /// code comes from the low-RAM shim and was not verified.
    pub fn ql_rtos_queue_wait(q: *mut u8, buf: *mut u8, size: u32, timeout_ms: u32) -> i32;

    /// `int ql_rtos_queue_release(void *q, u32 size, const void *buf, u32 timeout_ms)`
    ///
    /// Copies a message from `buf` into the queue (value copy; `size` forwarded
    /// to the low-RAM shim — pass the queue's `msg_size`).  Timeout unit ms as
    /// above (forever = `0xFFFF_FFFF`, try = `0`); `0` = queued, full/timeout →
    /// **`-6711`**.  ISR safety was not statically verified for the low-RAM
    /// shim (ThreadX `tx_queue_send` itself is ISR-safe); use from tasks.
    pub fn ql_rtos_queue_release(q: *mut u8, size: u32, buf: *const u8, timeout_ms: u32) -> i32;

    /// `int ql_rtos_queue_get_cnt(void *q, u32 *cnt)`
    ///
    /// Writes the current number of queued messages into `*cnt`
    /// (`*cnt = *(u32*)(q_ref + 16)`) and returns `0`; `-1` on NULL handle.
    /// No blocking, usable from ISR/task.
    pub fn ql_rtos_queue_get_cnt(q: *mut u8, cnt: *mut u32) -> i32;

    /// `int ql_rtos_queue_delete(void *q)` — deletes the queue + OSA object.
    pub fn ql_rtos_queue_delete(q: *mut u8) -> i32;

    /// `int ql_rtos_flag_create(void **flag)` — creates a ThreadX event-flags
    /// group (OSA object whose first word is the event-flags magic
    /// `0x4456444E`); one argument only (auto name `"Flag-%d"`).  `0` on
    /// success, negative error otherwise.
    pub fn ql_rtos_flag_create(flag: *mut *mut u8) -> i32;

    /// `int ql_rtos_flag_wait(void *flag, u32 bits, u32 option, u32 *out_bits,
    ///                        u32 timeout_ms)`
    ///
    /// ThreadX event-flags get shape (`tx_event_flags_get(group, flags,
    /// get_option, &actual, wait)`): `bits` = requested flags, `option` =
    /// get option (passed through; ThreadX: `TX_AND`=0, `TX_AND_CLEAR`=1,
    /// `TX_OR`=2, `TX_OR_CLEAR`=3), `out_bits` = receives the satisfied flags.
    /// **`timeout_ms` is the 5th (stack) argument**: `0xFFFF_FFFF` / `0` pass
    /// through, others `/5` → 5 ms ticks.  `0` = satisfied, timeout → `-6711`.
    /// The 4 register args + timeout are verified at the adapter; the final
    /// call goes through low-RAM shim `0x612F5D8 -> 0x2814` (not statically
    /// inspectable), so the roles of args 2..4 follow the ThreadX shape and the
    /// ISR error code is unverified (use from tasks).
    pub fn ql_rtos_flag_wait(
        flag: *mut u8,
        bits: u32,
        option: u32,
        out_bits: *mut u32,
        timeout_ms: u32,
    ) -> i32;

    /// `int ql_rtos_flag_release(void *flag, u32 bits, u32 option)` — sets
    /// event-flag bits (`tx_event_flags_set`): `option == 5` selects ThreadX
    /// `TX_OR` (0, OR the bits in); any other value selects `TX_AND` (2).
    /// `0` on success; invalid handle → `-6711` (magic `0x4456444E` check).
    pub fn ql_rtos_flag_release(flag: *mut u8, bits: u32, option: u32) -> i32;

    /// `int ql_rtos_flag_delete(void *flag)` — deletes the event-flags group
    /// and its OSA object.
    pub fn ql_rtos_flag_delete(flag: *mut u8) -> i32;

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
