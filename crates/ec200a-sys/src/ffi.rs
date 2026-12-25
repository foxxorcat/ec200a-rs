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

    /* ---- 4G attach / PDP / lwIP socket API (docs/net_abi.md) ---------------- */
    /* `ql_*` live in OSLO p4 (base 0x069F0000), `lwip_*`/`netif_*` in p2 (base 0x06570000). */
    OSLO_THUMB_STUB ql_sim_get_card_status,    0x6209, 0x06A5   /* 0x06A56209 */
    OSLO_THUMB_STUB ql_nw_get_reg_status,      0x1FAB, 0x06AB   /* 0x06AB1FAB */
    OSLO_THUMB_STUB ql_nw_wait_register,       0x3537, 0x06AB   /* 0x06AB3537 */
    OSLO_THUMB_STUB ql_nw_get_apn,             0x3961, 0x06AB   /* 0x06AB3961 */
    OSLO_THUMB_STUB ql_nw_set_apn,             0x3899, 0x06AB   /* 0x06AB3899 */
    OSLO_THUMB_STUB ql_start_data_call,        0x59A5, 0x06AB   /* 0x06AB59A5 */
    OSLO_THUMB_STUB ql_stop_data_call,         0x5E5F, 0x06AB   /* 0x06AB5E5F */
    OSLO_THUMB_STUB ql_get_data_call_info,     0x587F, 0x06AB   /* 0x06AB587F */
    OSLO_THUMB_STUB ql_set_auto_connect,       0x5FBD, 0x06AB   /* 0x06AB5FBD */
    OSLO_THUMB_STUB ql_get_lwip_dns,           0x603D, 0x06AB   /* 0x06AB603D */
    OSLO_THUMB_STUB ql_get_soc_errno,          0x9C51, 0x06AD   /* 0x06AD9C51 */

    OSLO_THUMB_STUB lwip_socket,               0xD885, 0x065F   /* 0x065FD885 */
    OSLO_THUMB_STUB lwip_bind,                 0xBBBB, 0x065F   /* 0x065FBBBB */
    OSLO_THUMB_STUB lwip_connect,              0xC0C3, 0x065F   /* 0x065FC0C3 */
    OSLO_THUMB_STUB lwip_send,                 0xD6AF, 0x065F   /* 0x065FD6AF */
    OSLO_THUMB_STUB lwip_sendto,               0xD359, 0x065F   /* 0x065FD359 */
    OSLO_THUMB_STUB lwip_recv,                 0xCF67, 0x065F   /* 0x065FCF67 */
    OSLO_THUMB_STUB lwip_recvfrom,             0xC6B5, 0x065F   /* 0x065FC6B5 */
    OSLO_THUMB_STUB lwip_close,                0xBEEB, 0x065F   /* 0x065FBEEB */
    OSLO_THUMB_STUB lwip_select,               0xDF5D, 0x065F   /* 0x065FDF5D */
    OSLO_THUMB_STUB lwip_fcntl,                0x0893, 0x0660   /* 0x06600893 */
    OSLO_THUMB_STUB lwip_ioctl,                0xF7E3, 0x065F   /* 0x065FF7E3 */
    OSLO_THUMB_STUB lwip_setsockopt,           0x0345, 0x0660   /* 0x06600345 */
    OSLO_THUMB_STUB lwip_getsockopt,           0xF2E7, 0x065F   /* 0x065FF2E7 */
    OSLO_THUMB_STUB lwip_getaddrinfo,          0xF901, 0x0664   /* 0x0664F901 */
    OSLO_THUMB_STUB lwip_getaddrinfo_with_pcid, 0xF911, 0x0664  /* 0x0664F911 */
    OSLO_THUMB_STUB lwip_freeaddrinfo,         0xEF2F, 0x0664   /* 0x0664EF2F */
    OSLO_THUMB_STUB lwip_getTcpState,          0x0979, 0x0660   /* 0x06600979 */
    OSLO_THUMB_STUB netif_get_default_nw,      0xB0A7, 0x06AC   /* 0x06ACB0A7 */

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

    // =========================================================================
    // 4G attach / SIM / PDP / lwIP socket API — see `docs/net_abi.md`
    //
    // `ql_*` are OSLO p4 adapters (they post commands to OSLO's own network
    // task / talk to the modem; never call them from an ISR).  `lwip_*` are the
    // lwIP 2.x `sockets.c` port in OSLO p2: blocking BSD semantics, return
    // `-1` + errno on error, errno is read with `ql_get_soc_errno()` (the
    // lwIP socket layer's own `errno` at `*(u16*)0x06B521F0`, NOT newlib's).
    // All functions must be called from task context; keep all socket calls on
    // one task (or serialize them yourself).
    // =========================================================================

    /// `int ql_sim_get_card_status(int *status)`
    ///
    /// Queries the SIM/modem card state into `*status` (one `int`, 0..20; the
    /// adapter always returns `0`).  `*status` is a composite code built from
    /// the modem's `gSimStatus` (`[0x6B37148]`) and the SIM state machine
    /// (`[0x6B3714A]`); the full mapping table is in `docs/net_abi.md` §3.2.
    /// Observed anchors: **`0` = SIM removed / not present**; **`1` = likely
    /// normal/ready** (when `gSimStatus == 0`; the exact "ready" code is not
    /// fully confirmed); **`20` = unknown / not ready** (also the power-on
    /// value).  The APP's `sim.getStatus()` passes 0..19 through and maps
    /// 20 → 21.  For "network up" prefer [`ql_nw_wait_register`] over gating
    /// on this code.
    pub fn ql_sim_get_card_status(status: *mut i32) -> i32;

    /// `int ql_nw_get_reg_status(void *out48)`
    ///
    /// Copies the 48-byte network registration snapshot into `out48` (two
    /// 24-byte blocks; must be at least 4-byte aligned).  Returns `0` on
    /// success, `1` when `out48 == NULL`.  This only reads OSLO's cached
    /// modem state — it does not wait.
    ///
    /// The two fields OSLO itself uses as "registered" are the 3GPP `stat`
    /// values at **`out[0]` (u32, low byte; LTE/EPS domain, `+CEREG`)** and
    /// **`out[24]` (u8; PS domain, `+CGREG`)**.  Value **`1` = registered
    /// (home)**, **`5` = registered (roaming)**; `0`/`2`/`3`/`4` are the usual
    /// not-registered / searching / denied / unknown states.  Recommended
    /// predicate: `(out[0] & 0xFF) ∈ {1,5} && out[24] ∈ {1,5}` (or just call
    /// [`ql_nw_wait_register`]).  All other fields are not verified — see
    /// `docs/net_abi.md` §3.2.
    pub fn ql_nw_get_reg_status(out48: *mut u8) -> i32;

    /// `int ql_nw_wait_register(u32 timeout_s, u32 domain)`
    ///
    /// OSLO's own "wait for registration" helper (the same logic the vendor
    /// stack uses): polls `ql_nw_get_reg_status` and sleeps on an OSLO event
    /// flag (in ≤ 20 s slices) until the selected domain reports 3GPP `stat`
    /// **1** (registered, home) or **5** (registered, roaming).  `domain`:
    /// `0` = check the second registration block (`out[24]`), `1` = check the
    /// first block (`out[0]`), `2` = both (recommended).  `timeout_s`: `0` =
    /// single check without waiting, `0xFFFF_FFFF` = wait forever, otherwise
    /// total seconds.  Returns `0` when registered, `1` on timeout/error.
    /// May block for a long time; call from a task, not an ISR.
    pub fn ql_nw_wait_register(timeout_s: u32, domain: u32) -> i32;

    /// `int ql_nw_get_apn(char *buf, u32 idx)` — copies the stored APN for
    /// profile `idx` (0 or 1; `idx >= 2` fails) as a NUL-terminated string into
    /// `buf` (caller-provided, ≥ 64 bytes is safe).  Returns `0` on success,
    /// `1` on failure (bad `idx` or modem/AT error).
    pub fn ql_nw_get_apn(apn: *mut u8, idx: u32) -> i32;

    /// `int ql_nw_set_apn(const char *apn, u32 idx)` — stores the NUL-terminated
    /// APN string for profile `idx` (0 or 1).  Returns `0` on success, `1` on
    /// failure.
    pub fn ql_nw_set_apn(apn: *const u8, idx: u32) -> i32;

    /// `int ql_start_data_call(u8 sim_id, u8 ip_version, const char *apn,
    ///                          const char *username, const char *password,
    ///                          u8 auth_type)`
    ///
    /// Activates a PDP context (the "dial" call).  AAPCS: `r0=sim_id`,
    /// `r1=ip_version`, `r2=apn`, `r3=username`, `[sp+0]=password`,
    /// `[sp+4]=auth_type` (all pointers NUL-terminated ASCII; `username`/
    /// `password` may be `""`).
    ///
    /// * `sim_id`: **1-based slot id, 1..8** (`subs r0, r7, #1; cmp r0, #8`
    ///   is the adapter's own check).  It indexes the 8-slot × 436 B table at
    ///   `0x6F11B74` — the same slot used by `ql_get_data_call_info` /
    ///   `ql_stop_data_call` / `ql_set_auto_connect`; **not** a profile/CID
    ///   index and 0xFF is not accepted here.  Default `1`.  See
    ///   `docs/net_abi.md` §5.3.
    /// * `ip_version`: `0`=IPv4, `1`=IPv6, `2`=IPv4+IPv6.
    /// * `auth_type`: `0..3` (0 = none).
    ///
    /// **Blocking by default (synchronous mode)**: waits internally for attach +
    /// PDP activation, so it can block for tens of seconds.  Returns `0` on
    /// success and `-1` on failure.  After `ql_set_data_call_asyn_mode(1, 0)`
    /// it returns `0` immediately and completion is observed through the
    /// `ql_wan_start` callback / `ql_get_data_call_info` polling.  To retry
    /// after an active context, call `ql_stop_data_call` first.
    pub fn ql_start_data_call(
        sim_id: u8,
        ip_version: u8,
        apn: *const u8,
        username: *const u8,
        password: *const u8,
        auth_type: u8,
    ) -> i32;

    /// `int ql_stop_data_call(u8 sim_id, u8 ip_version)` — deactivates the PDP
    /// context for the 1-based SIM slot (`1..8`) and IP family (`0..2`).
    /// Returns `0` on success, `-1` on failure.
    pub fn ql_stop_data_call(sim_id: u8, ip_version: u8) -> i32;

    /// `int ql_get_data_call_info(u8 sim_id, u8 ip_version, void *info84)`
    ///
    /// Fills the 84-byte `ql_data_call_info_s` (`docs/net_abi.md` §3.3) with the
    /// current PDP state and assigned addresses (network byte order).  Returns
    /// `0` on success; `-1` on failure (`sim_id` not in 1..8/255,
    /// `ip_version > 2`, or `info84 == NULL`).  `info84[0]` echoes `sim_id`;
    /// `+8` (`v4.state`, u32) is `1` once the IPv4 PDP context is active
    /// (`+4` is the common state).  **Never pass 255 to this one**: it passes
    /// the range check and then indexes the slot table with `436*(255-1)`
    /// (out of bounds).
    pub fn ql_get_data_call_info(sim_id: u8, ip_version: u8, info84: *mut u8) -> i32;

    /// `int ql_set_auto_connect(u8 sim_id, u8 enable)` — sets the per-SIM
    /// auto-connect flag (`[0x06F11B74 + 436*(sim_id-1)]`) that lets OSLO's
    /// datacall listener dial automatically after attach.  `sim_id` is the same
    /// **1-based 1..8** slot; `0xFF` writes all slots.  `enable` is `0`/`1`.
    /// Returns `0` on success, `-1` on failure (range check).
    pub fn ql_set_auto_connect(sim_id: u8, enable: u8) -> i32;

    /// `int ql_get_lwip_dns(u32 sim_id, char *out64)` — reads the DNS servers
    /// assigned to SIM `sim_id` (1-based) from OSLO (AT `*NETDNS`) into the
    /// caller buffer as a NUL-terminated ASCII string (e.g. `"8.8.8.8"` or a
    /// comma/space separated pair).  Returns `0` on success, `-1` on failure.
    /// The lwIP netif's DNS is normally configured by OSLO itself, so this is
    /// only needed for diagnostics / manual `netif_set_dns`.
    pub fn ql_get_lwip_dns(sim_id: u32, out64: *mut u8) -> i32;

    /// `int ql_get_soc_errno(void)` — returns the lwIP socket layer's `errno`
    /// (`*(u16*)0x06B521F0`).  Call it immediately after a failing `lwip_*`
    /// call; it is a global, not per-task.  Values are the lwIP/newlib errno
    /// numbers (`115` EINPROGRESS, `11` EAGAIN/EWOULDBLOCK, `9` EBADF, …).
    pub fn ql_get_soc_errno() -> i32;

    /// `int lwip_socket(int domain, int type, int protocol)` — creates a
    /// socket.  `domain` must be `2` (AF_INET; `10` = AF_INET6 also accepted),
    /// `type` `1`=SOCK_STREAM / `2`=SOCK_DGRAM, `protocol` 0.  Returns
    /// **`fd = 0..127`** (the lwIP socket table at `0x6EEA4F8` is 128 × 44 B and
    /// is allocated from index 0 — there is **no `LWIP_SOCKET_OFFSET`**, and
    /// **fd 0 is valid**; use `-1` for "invalid") or `-1` with errno
    /// (`105` ENOBUFS when the table is full, `22` EINVAL for a bad type,
    /// `9` EBADF).  `fd_set` bit index is the fd itself; see `docs/net_abi.md`
    /// §3.5.
    pub fn lwip_socket(domain: i32, ty: i32, protocol: i32) -> i32;

    /// `int lwip_bind(int s, const struct sockaddr *name, socklen_t namelen)`
    /// — `namelen` must be 16 (AF_INET `sockaddr_in`) or 24 (AF_INET6); the
    /// address family byte (`name[1]`) must be 2 or 10.  Returns `0` on
    /// success, `-1` with errno.
    pub fn lwip_bind(s: i32, name: *const u8, namelen: u32) -> i32;

    /// `int lwip_connect(int s, const struct sockaddr *name, socklen_t namelen)`
    ///
    /// `namelen` must be 16 or 24 and family 2/10 (same check as `lwip_bind`).
    /// `0` = connected immediately; `-1` with errno.  On a non-blocking socket
    /// the in-progress case is `-1` with `errno == 115` (EINPROGRESS: netconn
    /// returns `-5` → `err2errno(-5)=115`); wait for writability with
    /// `lwip_select`, then confirm with `lwip_getTcpState(fd) == 4` (see
    /// `docs/net_abi.md` §4.2).  A blocking socket waits for the handshake.
    pub fn lwip_connect(s: i32, name: *const u8, namelen: u32) -> i32;

    /// `int lwip_send(int s, const void *data, size_t size, int flags)` —
    /// returns the number of bytes accepted (`>= 0`, may be short) or `-1`
    /// with errno (`EAGAIN` on a non-blocking socket with no TX room).
    pub fn lwip_send(s: i32, data: *const u8, size: u32, flags: i32) -> i32;

    /// `int lwip_sendto(int s, const void *data, size_t size, int flags,
    ///                  const struct sockaddr *to, socklen_t tolen)` — UDP
    /// send; `tolen` = 16 for `sockaddr_in`.  Returns bytes sent or `-1`.
    pub fn lwip_sendto(
        s: i32,
        data: *const u8,
        size: u32,
        flags: i32,
        to: *const u8,
        tolen: u32,
    ) -> i32;

    /// `int lwip_recv(int s, void *mem, size_t len, int flags)` — returns
    /// `> 0` bytes read, **`0` when the peer closed the connection**, or `-1`
    /// with errno (`11` EAGAIN/EWOULDBLOCK when non-blocking and no data yet,
    /// `9` EBADF, …).
    pub fn lwip_recv(s: i32, mem: *mut u8, len: u32, flags: i32) -> i32;

    /// `int lwip_recvfrom(int s, void *mem, size_t len, int flags,
    ///                    struct sockaddr *from, socklen_t *fromlen)` — like
    /// `lwip_recv` plus the source address; `*fromlen` in/out (16 for IPv4),
    /// `from`/`fromlen` may both be NULL for connected sockets.
    pub fn lwip_recvfrom(
        s: i32,
        mem: *mut u8,
        len: u32,
        flags: i32,
        from: *mut u8,
        fromlen: *mut u32,
    ) -> i32;

    /// `int lwip_close(int s)` — closes the socket (and its PCB); returns `0`
    /// on success, `-1` with errno (`9` EBADF for a bad/unused fd).
    pub fn lwip_close(s: i32) -> i32;

    /// `int lwip_select(int maxfdp1, fd_set *readfds, fd_set *writefds,
    ///                  fd_set *exceptfds, struct timeval *timeout)`
    ///
    /// `fd_set` is a **32-byte (256-bit) bitmap** whose **bit index is the fd
    /// itself**: `bits[fd >> 3] |= 1 << (fd & 7)` (no offset subtraction);
    /// `maxfdp1` is the scan upper bound, pass **`fd + 1`**.  `timeout` is
    /// `{u32 tv_sec, u32 tv_usec}` (8 bytes); `NULL` = wait forever,
    /// `{0,0}` = poll.  Readiness (internally `selscan`, `0x65FDBDE`):
    /// read = `lastdata != 0 || rcvevent > 0`; write = `sendevent != 0`;
    /// except = `errevent != 0`.  Returns the number of ready bits (`> 0`),
    /// `0` on timeout, `-1` with errno (`9` EBADF) on error.  The sets are
    /// modified in place to keep only ready bits.  For a non-blocking connect:
    /// wait on `writefds`, then confirm `lwip_getTcpState(fd) == 4` (see
    /// `docs/net_abi.md` §3.5/§4.2).
    pub fn lwip_select(
        maxfdp1: i32,
        readfds: *mut u8,
        writefds: *mut u8,
        exceptfds: *mut u8,
        timeout: *mut u8,
    ) -> i32;

    /// `int lwip_fcntl(int s, int cmd, int arg)` — only `cmd == 3` (F_GETFL:
    /// returns `(conn+50 >> 1) & 1`, i.e. `0`/`1` non-blocking flag) and
    /// `cmd == 4` (F_SETFL: `arg` must be `0` or `1`, **`1` = O_NONBLOCK**;
    /// anything else returns `-1`) are implemented; other commands and
    /// invalid fds return `-1`.  `fcntl` does **not** write errno.
    pub fn lwip_fcntl(s: i32, cmd: i32, arg: i32) -> i32;

    /// `int lwip_ioctl(int s, u32 cmd, void *argp)` — two commands implemented:
    /// `0x8004_667E` (`FIONBIO`): `*(int*)argp != 0` → non-blocking
    /// (`conn+50` bit1), `0` → blocking; and `0x4004_667F` (`FIONREAD`):
    /// stores the readable byte count at `*(u32*)argp`.  Both return `0`.
    /// Other commands → `-1` + errno `38`; `argp == NULL` → `-1` + `22`;
    /// invalid fd → `-1` + `9`.  `cmd` is a 32-bit `long` on this ABI.
    pub fn lwip_ioctl(s: i32, cmd: u32, argp: *mut u8) -> i32;

    /// `int lwip_setsockopt(int s, int level, int optname, const void *optval,
    ///                      socklen_t optlen)` — `level` = `0xFFF` (`SOL_SOCKET`),
    /// `SO_SNDTIMEO=0x1005` / `SO_RCVTIMEO=0x1006` take an 8-byte `timeval`;
    /// `SO_REUSEADDR=4` takes a 4-byte int.  Returns `0` or `-1` with errno.
    pub fn lwip_setsockopt(
        s: i32,
        level: i32,
        optname: i32,
        optval: *const u8,
        optlen: u32,
    ) -> i32;

    /// `int lwip_getsockopt(int s, int level, int optname, void *optval,
    ///                      socklen_t *optlen)` — `*optlen` is in/out.  The
    /// `SO_ERROR` (`level=0xFFF, optname=0x1007`) error code is the pending
    /// socket error; see `docs/net_abi.md` §4.2/§3.5 for the verified option
    /// set.  Returns `0` or `-1` with errno.
    pub fn lwip_getsockopt(
        s: i32,
        level: i32,
        optname: i32,
        optval: *mut u8,
        optlen: *mut u32,
    ) -> i32;

    /// `int lwip_getaddrinfo(const char *node, const char *service,
    ///                       const struct addrinfo *hints,
    ///                       struct addrinfo **res)`
    ///
    /// `hints` is a 32-byte `addrinfo` that must be **zeroed first**: only
    /// `+0 ai_flags` (`0x1` AI_PASSIVE, `0x4` AI_NUMERICHOST consulted),
    /// `+4 ai_family` (`0`, `2` or `10` only), `+8 ai_socktype` and
    /// `+12 ai_protocol` are read; APP sets only `ai_socktype = 1` (STREAM).
    /// `hints` may be NULL (family 0, socktype/protocol 0).  `res` receives a
    /// malloc'd linked list; each node is 32 B plus an **inline** `sockaddr`
    /// at `node + 32` (`ai_addr = node + 32`; `ai_addrlen` = 16 for IPv4 or 24
    /// for IPv6, at `+16`; `ai_next` at `+28`; `ai_canonname` at `+24`), so do
    /// **not** free `ai_addr` separately.  Returns `0` on success, a non-zero
    /// lwIP `EAI_*` code (not `-1`, and errno is not set) on failure.  Free
    /// with `lwip_freeaddrinfo`.  Layout and the verified `hints` fields:
    /// `docs/net_abi.md` §3.4.
    pub fn lwip_getaddrinfo(
        node: *const u8,
        service: *const u8,
        hints: *const u8,
        res: *mut *mut u8,
    ) -> i32;

    /// `int lwip_getaddrinfo_with_pcid(const char *node, const char *service,
    ///                                 const struct addrinfo *hints,
    ///                                 struct addrinfo **res, u8 pcid)`
    ///
    /// Same as `lwip_getaddrinfo` but binds DNS resolution to a specific
    /// network interface: `pcid` is **1-based** (`netif_find_by_pcid(pcid-1)`;
    /// the found netif is passed to the core as the netif handle; if not found
    /// it falls back like `lwip_getaddrinfo`).  `pcid = 1` is what the APP
    /// passes when `netif_get_default_nw() == NULL`.  Returns `0` / `EAI_*`.
    pub fn lwip_getaddrinfo_with_pcid(
        node: *const u8,
        service: *const u8,
        hints: *const u8,
        res: *mut *mut u8,
        pcid: u8,
    ) -> i32;

    /// `void lwip_freeaddrinfo(struct addrinfo *ai)` — frees a list returned by
    /// `lwip_getaddrinfo*`: walks `ai_next` (`node+28`) and frees every node
    /// (`ai_addr` is inline at `node+32`, nothing separate to free).  `NULL` is
    /// ignored.  The function leaves a meaningless value in `r0`; declared
    /// `-> ()` (the APP ignores it too).
    pub fn lwip_freeaddrinfo(ai: *mut u8);

    /// `int lwip_getTcpState(int s)` — returns the lwIP `tcp_state` byte at
    /// `tcp_pcb+0x3D` as an `int`: `0` CLOSED, `1` LISTEN, `2` SYN_SENT,
    /// `3` SYN_RCVD, **`4` ESTABLISHED**, `5` FIN_WAIT_1, `6` FIN_WAIT_2,
    /// `7` CLOSE_WAIT, `8` CLOSING, `9` LAST_ACK, `10` TIME_WAIT.  Returns
    /// `-1` with errno `9` for an invalid fd, a non-TCP socket, or a socket
    /// whose PCB is already gone.  APP treats `<= 3` as "not established"; for
    /// a non-blocking connect use `== 4` as the success criterion.
    pub fn lwip_getTcpState(s: i32) -> i32;

    /// `struct netif *netif_get_default_nw(void)` — returns the current default
    /// lwIP netif pointer, or `NULL` when no PDP interface is up.  The APP uses
    /// `!= NULL` to decide between `lwip_getaddrinfo` and
    /// `lwip_getaddrinfo_with_pcid`.  The returned pointer is owned by OSLO.
    pub fn netif_get_default_nw() -> *mut u8;
}
