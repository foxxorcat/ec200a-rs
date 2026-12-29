//! Fixed addresses of the **BETA0002 / BETA0905** firmware image (OSLO + APP ABI).
//!
//! All values are verified against the vendor packages / silicon and are the
//! only addresses the rest of the workspace may use.  Base version must match:
//! `docs/abi/boot_abi.md` §"底座版本".

/// Release tag of the vendor package that provides all images.
pub const RELEASE_TAG: &str = "BETA0002";

/// Flash bundle (FBF) that must be present in the ZIP next to this app.
pub const FBF_NAME: &str = "EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin";
/// Exact FBF length of BETA0002 / BETA0905 (BETA0001 / BETA0606 is 9,418,516).
pub const FBF_LEN: u32 = 9_534_100;
/// Standalone OSLO image (`FALCON_CP_MIFI_TX_lzma.bin`) length.
pub const OSLO_IMAGE_LEN: u32 = 6_111_232;

/// APP image load base (original QuecPython APP RAM budget region).
pub const LOAD_BASE: usize = 0x0733_0000;
/// Upper bound (exclusive) of the APP load window (loader hard limit, 0x14FFFC bytes).
pub const RAM_END: usize = 0x0747_FFFC;

/// BETA0905 decompressed segments (docs/abi/memory_map.md §3.1). Keep the gaps
/// out of the ASSERT string allowlist even where the MPU maps a larger bank.
pub const OSLO_DATA_START: usize = 0x06B0_2F58;
pub const OSLO_SEGMENTS: &[(usize, usize)] = &[
    (0x0600_2000, 0x0626_9834),
    (0x062A_A000, 0x0653_93B8),
    (0x0657_0000, 0x0670_B830),
    (0x0672_0000, 0x069E_23D4),
    (0x069F_0000, OSLO_DATA_START),
    (OSLO_DATA_START, 0x06BF_9854),
];
/// The varargs wrapper at 0x068095EC writes its message to this OSLO buffer.
pub const ASSERT_MESSAGE: usize = 0x06C5_2ADC;
pub const ASSERT_ENTRY: usize = 0x0680_958C;

/// Writable fatal capture sites, post-formatter literal pool and retained record.
/// The two adjacent words at FORMAT_LITERALS are loaded by the original Thumb LDRs.
pub mod crash {
    pub const FORMAT_ENTRY: usize = 0x0683_DAFA;
    pub const FORMAT_LITERALS: usize = 0x0683_DDC4;
    pub const OUTPUT_SELECTOR: usize = 0x06B2_1780;
    pub const OUTPUT_ADDEND: u32 = 0x2150_4113;
    pub const EXCEPTION_ENTRY: usize = 0x0694_97A4;
    pub const EXCEPTION_FRAME: usize = 0x06C0_5124;
    pub const RECORD: usize = 0x07C7_F200;
}

/// Normal RAM windows registered by BETA0905 at 0x067CCEA4..0x067CCEE0.
/// High windows use base + (last_word - base + 4). Exclude the B002 device
/// mapping, APP, retained diagnostics, and gaps between windows.
pub const OSLO_STACK_RAM: &[(usize, usize)] = &[
    (0x06B2_0000, 0x06FD_4800),
    (0x06FD_5000, LOAD_BASE),
    (0x0748_0000, 0x0799_C000),
    (0x07A0_0000, 0x07BC_0000),
    (0x07D8_0000, 0x0800_0000),
];
/// APP window inside the FBF (APP block `0x17c` .. next block `0x1dc`).
pub const APP_WINDOW: u32 = 0x0006_0000;

// ---------------------------------------------------------------------------
// OSLO <-> APP handoff (read in `[app+8]` as a base-version guard)
// ---------------------------------------------------------------------------

/// `quec_init` tail-jumps to `[app+0]` with `r0 = 0x06B51BBC`
/// (hand-off struct: `[+0]=0x06BF2F70` function table, `[+4]=0x06BF2F80`).
pub const HANDOFF_R0_EXPECT: u32 = 0x06B5_1BBC;

/// "Resolver slot": `[0x06BF2F84]` inside the second OSLO->APP table.
/// BETA0905 value = `0x06ACB071` (`ql_sym_lookup`, Thumb entry).
/// BETA0606 at the same address holds `0x04000092`.
pub const RESOLVER_SLOT_ADDR: usize = 0x06BF_2F84;
pub const RESOLVER_EXPECT: u32 = 0x06AC_B071;

/// BETA0905 PCM Thumb entries, control bytes and instruction fingerprints.
/// See docs/abi/audio_pcm_abi.md. Never use these on another firmware.
pub mod audio {
    pub const OPEN: usize = 0x06AD_A9E3;
    pub const READ: usize = 0x06AD_AB2D;
    pub const WRITE: usize = 0x06AD_AAEF;
    pub const CLOSE: usize = 0x06AD_AA93;
    pub const VOLUME: usize = 0x06AD_A9A3;
    pub const PLAY_CB: usize = 0x06AD_AB6D;
    pub const ROUTE: usize = 0x06B2_8678;
    pub const CODEC: usize = 0x06B5_472C;
    pub const MODE: usize = 0x06B3_8110;
    pub const DEVICE: usize = 0x06B2_8234;
    pub const PROFILE: usize = 0x06B2_823C;
    pub const PLAYBACKS: usize = 0x06C0_DBDC;
    pub const RECORDERS: usize = 0x06C0_DB74;
    pub const PROBES: &[(usize, u32)] = &[
        (0x06AD_A9E0, 0xE92D_BD10),
        (0x06AD_AB2C, 0x2300_B538),
        (0x06AD_AAEC, 0xB570_BD70),
        (0x06AD_AA90, 0xB570_E7B3),
        (0x06AD_A9A0, 0xB508_BF3A),
        (0x06AD_AB6C, 0x4604_B5F8),
        (0x06AD_AA64, 0x8040_F8CD), // #311 selects copying write mode
        (0x0678_2B88, 0xF104_4641),
        (0x0678_2E84, 0x2800_E642), // #317 installs track+0xD0
        (0x0678_2FA4, 0x4628_4790), // callback ABI
        (0x0678_1E44, 0x4FF7_E92D),
        (0x0678_09A8, 0x6821_B16C),
        (0x0677_CA18, 0x06B2_822C),
        (0x0677_B17C, ROUTE as u32),
        (0x06A6_1258, CODEC as u32),
        (0x06A0_7E88, MODE as u32),
        (0x0677_A0D4, DEVICE as u32),
        (0x0677_B9D8, PROFILE as u32),
        (0x0678_3378, PLAYBACKS as u32),
        (0x0678_0018, RECORDERS as u32),
        (super::RESOLVER_SLOT_ADDR, super::RESOLVER_EXPECT),
    ];
}

/// Fixed BETA0905 PM instruction words and their PC-relative literals.
/// Compare ALL code first, then the resolver, before any diagnostic load.
pub mod pm {
    pub const ENABLE: usize = 0x06B3_056C;
    pub const AUTOSLEEP: usize = 0x06BD_F3A4;
    pub const NODES: usize = AUTOSLEEP + 8;
    pub const USB_BUSY: usize = 0x06B3_2D9C;
    pub const BLOCKERS: usize = 0x06B3_7EBA;
    pub const SYSTEM_SLEEP: usize = 0x06B3_2CC5;
    pub const SHALLOW: usize = 0x06B3_0568;
    pub const D2: usize = 0x06B3_0564;
    pub const PROBES: [(usize, u32); 56] = [
        // Master switch, ring count and base
        (0x06AB_6440, 0xB910_4962),
        (0x06AB_6444, 0x7008_2000),
        (0x06AB_6448, 0x2001_E001),
        (0x06AB_644C, 0xE71D_7008),
        (0x06AB_628C, 0x2200_B430),
        (0x06AB_6290, 0x7818_4BCE),
        (0x06AB_6294, 0xBC30_B910),
        (0x06AB_6298, 0xE7E0_2000),
        (0x06AB_629C, 0xB181_68D9),
        (0x06AB_62A0, 0x689B_2000),
        (0x06AB_62A4, 0x690C_E004),
        (0x06AB_65CC, 0x06BD_F3A4),
        // USB busy word
        (0x067D_18BC, 0x4804_BD10),
        (0x067D_18C0, 0x4770_68C0),
        (0x067D_18D0, 0x06B3_2D90),
        // PM enable
        (0x069F_75FC, 0x43FE_E92D),
        (0x069F_7600, 0x37FF_F04F),
        (0x069F_7604, 0x2500_2400),
        (0x069F_7608, 0x8380_F8DF),
        (0x069F_760C, 0x0000_F8D8),
        (0x069F_798C, 0x06B3_056C),
        // Seven-bit blocker loop
        (0x069F_7A50, 0x2000_FCCE),
        (0x069F_7A54, 0x93AC_F8DF),
        (0x069F_7A58, 0xF1A9_2601),
        (0x069F_7A5C, 0xF8B9_0906),
        (0x069F_7A60, 0xFA06_2006),
        (0x069F_7A64, 0x4011_F100),
        (0x069F_7A68, 0x2101_D000),
        (0x069F_7A6C, 0x1C6D_B109),
        (0x069F_7A70, 0x1C40_B2ED),
        (0x069F_7A74, 0x2807_B2C0),
        (0x069F_7A78, 0x2D00_D3F3),
        (0x069F_7E04, 0x06B3_7EBA),
        // System permission
        (0x069F_89A0, 0xFE2C_F7FE),
        (0x069F_89A4, 0x4CF9_4605),
        (0x069F_89A8, 0xF7FF_7820),
        (0x069F_89DC, 0xF04F_FB9F),
        (0x069F_89E0, 0xF884_0A01),
        (0x069F_89E4, 0xF001_A000),
        (0x069F_8D8C, 0x06B3_2CC5),
        // D2 and shallow return counters
        (0x067B_A57C, 0x41F0_E92D),
        (0x067B_A580, 0x4920_4F1F),
        (0x067B_A5EC, 0xF013_7078),
        (0x067B_A5F0, 0x6B78_FBCB),
        (0x067B_A5F4, 0x6378_1C40),
        (0x067B_A5F8, 0x8000_F8C5),
        (0x067B_A5FC, 0x81F0_E8BD),
        (0x067B_A600, 0x06B3_0530),
        (0x067B_A620, 0x47F0_E92D),
        (0x067B_A624, 0x90C4_F8DF),
        (0x067B_A6DC, 0x0038_F8D9),
        (0x067B_A6E0, 0xF8C9_1C40),
        (0x067B_A6E4, 0xE8BD_0038),
        (0x067B_A6E8, 0x0000_87F0),
        (0x067B_A6EC, 0x06B3_0530),
        (super::RESOLVER_SLOT_ADDR, super::RESOLVER_EXPECT),
    ];
}

/// BETA0905 internal data only. See docs/net/net_firewall_abi.md for the corresponding
/// p2 literals, p5 driver statistics pointers and the limits of these counters.
pub mod netmgr {
    pub const FIREWALL: usize = 0x06ED_1F28;
    pub const CONTROL: usize = 0x06B5_2138;
    pub const USB: usize = 0x06CC_5D8C;
    pub const ETH: usize = 0x06CC_5EB0;
    pub const WAN: usize = 0x06CB_74E8;
    pub const STRIDE: usize = 0x124;
    pub const USB_STATS: usize = 0x06D7_A3B8;
    pub const ETH_STATS: usize = 0x06D7_A408;
    pub const WAN_STATS: usize = 0x06D7_A458;
    pub const LAN_INPUT: u32 = 0x95D9;
    pub const WAN_INPUT: u32 = 0xD319;
    pub const PROBES: [(usize, u32); 11] = [
        (super::RESOLVER_SLOT_ADDR, super::RESOLVER_EXPECT),
        (0x0664_447C, 0xF04F_0005),
        (0x0664_44C8, CONTROL as u32),
        (0x0664_44D0, FIREWALL as u32),
        (0x0658_B588, USB as u32),
        (0x0658_BB04, ETH as u32),
        (0x0658_73A8, WAN as u32),
        (0x0662_26B8, WAN_STATS as u32 + 8),
        (0x06B3_475C, USB_STATS as u32),
        (0x06B3_4768, ETH_STATS as u32),
        (0x06B3_43A0, WAN_STATS as u32),
    ];
}

// ---------------------------------------------------------------------------
// OSLO firmware functions (Thumb entry = instruction address | 1; ARM = even)
// ---------------------------------------------------------------------------

/// `int ql_rtos_task_create(void **handle, u32 stack_size, u32 prio,
///                          const char *name, void (*entry)(void *), void *arg)`
///
/// AAPCS: `r0=handle, r1=stack_size, r2=prio, r3=name, [sp+0]=entry, [sp+4]=arg`.
/// Returns 0 on success, negative error codes otherwise.  Implementation at
/// `0x06A53E60` -> `0x06A8574A`: requires the RTOS to be running (it is, in the
/// `quec_open` task), allocates the task stack, creates a ThreadX thread.
pub const QL_RTOS_TASK_CREATE: usize = 0x06A5_3E61;

/// `int ql_rtos_task_sleep_ms(u32 ms)` — values below 5 are treated as 5.
pub const QL_RTOS_TASK_SLEEP_MS: usize = 0x06A5_3EA7;

/// `int ql_rtos_task_delete(void *handle)` — `NULL` (or the current task's own
/// ref) means **self-delete**: the adapter posts `{self=1, current_ref}` to the
/// OSA task-command queue (`[0x06B546CC]`, 8-byte value message, wait=0), then
/// yields once (`sleep_s(0)` -> `tx_thread_sleep(0)`) and returns 0; the actual
/// deletion is done asynchronously by the OSA worker that drains that queue.
/// A handle of another task is validated (`0x6A859FA`) and `{0, handle}` is
/// posted; returns 0 (asynchronous).  Negative on validation/queue error.
pub const QL_RTOS_TASK_DELETE: usize = 0x06A5_3E85;

/// `int ql_rtos_task_get_current_ref(void **ref)` — writes the current task's
/// OSA reference (`[0x06B47A8C]`) into `*ref` and returns 0; writes `NULL` when
/// there is no current reference or its `+44` field is `<= 2` (system task).
/// The adapters (`0x06A53E8C -> 0x06A85AB2 -> 0x675ED70`) take an **out pointer**
/// in `r0` (a `NULL` out pointer triggers an OSA assert).
pub const QL_RTOS_TASK_GET_CURRENT_REF: usize = 0x06A5_3E8D;

/// `int ql_rtos_mutex_create(void **mtx)` — creates a 44-byte OSA object with
/// **initial = 1, max = 1** (same `OsaSemaphoreCreate` core as the counting
/// semaphore, type 11) — i.e. a binary-semaphore-style lock, **not** a
/// recursive ThreadX mutex.  Handle written to `*mtx`; no count argument.
pub const QL_RTOS_MUTEX_CREATE: usize = 0x06A5_3EC9;

/// `int ql_rtos_mutex_lock(void *mtx, u32 timeout_ms)` — timeout in **ms**
/// (`0xFFFFFFFF` = forever and `0` = try pass through, otherwise `/5` -> 5 ms
/// ticks; 1..4 ms -> 0 ticks).  **Non-recursive** (same wait core as
/// `semaphore_wait`, `0x680AE54`): a second lock by the owner blocks/times out.
/// `0` = acquired; timeout/busy -> **`-6711`**; non-zero timeout from ISR ->
/// `-6737`; `NULL` handle -> `-6737` (adapter check).
pub const QL_RTOS_MUTEX_LOCK: usize = 0x06A5_3ECD;

/// `int ql_rtos_mutex_try_lock(void *mtx)` — non-blocking acquire (wait core
/// with 0 ticks); `0` = acquired, **`-6711`** when already held; invalid/NULL
/// handle -> `-6711`.
pub const QL_RTOS_MUTEX_TRY_LOCK: usize = 0x06A5_3ED1;

/// `int ql_rtos_mutex_unlock(void *mtx)` — releases the token (same release
/// core as the semaphore; no owner check, so any task may unlock).  `0` on
/// success; **`-1`** when the count is already at max (already unlocked);
/// invalid handle -> `-6711`.
pub const QL_RTOS_MUTEX_UNLOCK: usize = 0x06A5_3ED5;

/// `int ql_rtos_mutex_delete(void *mtx)`.
pub const QL_RTOS_MUTEX_DELETE: usize = 0x06A5_3ED9;

/// `int ql_rtos_queue_create(void **q, u32 msg_size, u32 max_msgs)` — message
/// size in **bytes**, rounded up to 4-byte words (`words = (msg_size+3)>>2`);
/// OSA allocates `(msg_size+4) * max_msgs` bytes of value-copy storage (ThreadX
/// queue: one extra header word per message).  **`msg_size > 256` -> `-6743`**;
/// alloc failure -> `-6728`.  No explicit `max_msgs` cap (alloc size only).
/// Name `"queue_%d"` is generated internally.
pub const QL_RTOS_QUEUE_CREATE: usize = 0x06A5_3EDD;

/// `int ql_rtos_queue_wait(void *q, void *buf, u32 size, u32 timeout_ms)` —
/// copies one queued message (`size` bytes) into `buf`; timeout in ms.
pub const QL_RTOS_QUEUE_WAIT: usize = 0x06A5_3EE1;

/// `int ql_rtos_queue_release(void *q, u32 size, const void *buf, u32 timeout_ms)`
/// — copies `size` bytes from `buf` into the queue; timeout in ms.
pub const QL_RTOS_QUEUE_RELEASE: usize = 0x06A5_3EE5;

/// `int ql_rtos_queue_get_cnt(void *q, u32 *cnt)` — writes the current queued
/// message count into `*cnt`; returns 0 (negative on error); ISR-safe.
pub const QL_RTOS_QUEUE_GET_CNT: usize = 0x06A5_3EE9;

/// `int ql_rtos_queue_delete(void *q)`.
pub const QL_RTOS_QUEUE_DELETE: usize = 0x06A5_3EED;

/// `int ql_rtos_flag_create(void **flag)` — creates a ThreadX event-flags group
/// (OSA object with event-flags magic `0x4456444E`); one argument only.
pub const QL_RTOS_FLAG_CREATE: usize = 0x06A5_3F1B;

/// `int ql_rtos_flag_wait(void *flag, u32 bits, u32 option, u32 *out_bits,
///                        u32 timeout_ms)` — waits for flag bits (`option` is the
/// ThreadX get option); `timeout_ms` is the **5th (stack) argument**:
/// `0xFFFFFFFF` / `0` pass through, others `/5` -> 5 ms ticks.
pub const QL_RTOS_FLAG_WAIT: usize = 0x06A5_3F1F;

/// `int ql_rtos_flag_release(void *flag, u32 bits, u32 option)` — sets flag
/// bits; `option == 5` -> ThreadX `TX_OR` (0), any other value -> `TX_AND` (2).
pub const QL_RTOS_FLAG_RELEASE: usize = 0x06A5_3F2F;

/// `int ql_rtos_flag_delete(void *flag)`.
pub const QL_RTOS_FLAG_DELETE: usize = 0x06A5_3F43;

/// `void ql_power_reset(void)` — resets the module about 1 s later.
/// Used by soft download and the explicit HAL reboot API.
pub const QL_POWER_RESET: usize = 0x06AB_64A3;
/// BETA0905 #91, mode 1 is the normal shutdown path.
pub const QL_POWER_DOWN: usize = 0x06AB_6451;
pub const QL_DEV_GET_MODEM_FUN: usize = 0x06AC_9F81;
pub const QL_DEV_SET_MODEM_FUN: usize = 0x06AC_9FE1;

/// `int ql_uart_open(u32 port, u32 baud, u32 cfg_b)`.
/// Port 3 (USB REPL) short-circuits the argument parsing; baud is ignored,
/// passing `115200` mirrors the original app.  Returns 0 / -2 (already open) /
/// -4 (port out of range) / -5 (ring allocation failed).
pub const QL_UART_OPEN: usize = 0x06A5_4BE5;

/// `int ql_uart_write(u32 port, const void *buf, u32 len)`.
/// Enqueues into the port's 4 KiB TX ring; positive = bytes queued, negative
/// error (see `docs/abi/usb_port3.md`).  Does **not** check the TX gate — the
/// QlUARTTx task does, and drops (frees) data while the gate is 0.
pub const QL_UART_WRITE: usize = 0x06A5_5293;

/// `int ql_uart_read(u32 port, void *buf, u32 len)` — non-blocking.
/// Returns bytes actually read (0 if empty), -11 if the port is not open.
pub const QL_UART_READ: usize = 0x06A5_552B;

/// `int ql_uart_get_rx_data_len(u32 port)` — readable bytes on the RX ring.
pub const QL_UART_GET_RX_DATA_LEN: usize = 0x06A5_5639;

/// `void cache_clean_invalidate(void)` — ARM-state routine at `0x0694763C`
/// (ICIALLU + DCCISW + DSB/ISB; preserves r0-r2).  Caller must issue barriers
/// around it (see `ec200a_hal::download`).
pub const CACHE_CLEAN_INVALIDATE: usize = 0x0694_763C;

// ---------------------------------------------------------------------------
// 4G attach / SIM / PDP / lwIP socket API (docs/net/net_abi.md)
//
// `ql_*` are OSLO p4 adapters (p4 base 0x069F0000); `lwip_*`/`netif_*` are the
// lwIP 2.x socket port in p2 (base 0x06570000).  Values are the Thumb entry
// (CSV `fn` = `oslo_addr | 1`) of each export; signatures/semantics are
// documented at the declarations in `ffi.rs` and in `docs/net/net_abi.md`.
// ---------------------------------------------------------------------------

/// `int ql_sim_get_card_status(int *status)` — SIM/modem state into `*status`
/// (0..20; table in `docs/net/net_abi.md` §3.2). Returns 0 on success.
pub const QL_SIM_GET_CARD_STATUS: usize = 0x06A5_6209;

/// `int ql_nw_get_reg_status(void *out48)` — copies the 48-byte registration
/// snapshot (two 24-byte blocks); returns 0, or 1 when `out48 == NULL`.
/// Field offsets/enums: `docs/net/net_abi.md` §3.2.
pub const QL_NW_GET_REG_STATUS: usize = 0x06AB_1FAB;

/// `int ql_nw_wait_register(u32 timeout_s, u32 domain)` — OSLO's own
/// "wait until registered" loop: polls `ql_nw_get_reg_status` and sleeps on an
/// event flag; returns `0` once registered (3GPP `stat` 1 or 5), `1` on
/// timeout/error.  `domain`: 0 = checks `out[24]`, 1 = checks `out[0]`,
/// 2 = both.  `timeout_s`: 0 = one check, `0xFFFF_FFFF` = forever, other
/// values are waited in <= 20 s slices.  See `docs/net/net_abi.md` §3.2.
pub const QL_NW_WAIT_REGISTER: usize = 0x06AB_3537;

/// #201 copies at most 99 bytes without termination into a zeroed 100-byte buffer.
pub const QL_NW_GET_APN: usize = 0x06AB_3961;

/// #200 requests a persistent default APN update (NVRAM 0x2D10).
pub const QL_NW_SET_APN: usize = 0x06AB_3899;

/// `int ql_start_data_call(u8 sim_id, u8 ip_version, const char *apn,
///                         const char *username, const char *password,
///                         u8 auth_type)`
///
/// `sim_id` is the **1-based** SIM slot (1..8), not a profile index.
/// Blocking in the default synchronous mode; 0 = PDP active, -1 = failure.
pub const QL_START_DATA_CALL: usize = 0x06AB_59A5;

/// `int ql_stop_data_call(u8 sim_id, u8 ip_version)` — 0 = success, -1 = fail.
pub const QL_STOP_DATA_CALL: usize = 0x06AB_5E5F;

/// `int ql_get_data_call_info(u8 sim_id, u8 ip_version, void *info84)` —
/// fills the 84-byte `ql_data_call_info_s` (`docs/net/net_abi.md` §3.3);
/// 0 = success, -1 = failure.
pub const QL_GET_DATA_CALL_INFO: usize = 0x06AB_587F;

/// `int ql_set_auto_connect(u8 sim_id, u8 enable)` — writes the per-SIM
/// auto-connect flag `[0x06F11B74 + 436*(sim_id-1)]`; `sim_id` 1..8 or 0xFF
/// (all); 0 = success, -1 = failure.
pub const QL_SET_AUTO_CONNECT: usize = 0x06AB_5FBD;

/// `int ql_get_lwip_dns(u32 sim_id, char *out64)` — DNS servers as an ASCII
/// string; 0 = success, -1 = failure.
pub const QL_GET_LWIP_DNS: usize = 0x06AB_603D;

/// `int ql_get_soc_errno(void)` — lwIP socket layer errno (`*(u16*)0x06B521F0`).
pub const QL_GET_SOC_ERRNO: usize = 0x06AD_9C51;

/// `int lwip_socket(int domain, int type, int protocol)` — fd >= 0, or -1.
pub const LWIP_SOCKET: usize = 0x065F_D885;

/// `int lwip_bind(int s, const struct sockaddr *name, socklen_t namelen)`.
pub const LWIP_BIND: usize = 0x065F_BBBB;

/// `int lwip_connect(int s, const struct sockaddr *name, socklen_t namelen)`.
pub const LWIP_CONNECT: usize = 0x065F_C0C3;

/// `int lwip_send(int s, const void *data, size_t size, int flags)`.
pub const LWIP_SEND: usize = 0x065F_D6AF;

/// `int lwip_sendto(int s, const void *data, size_t size, int flags,
///                  const struct sockaddr *to, socklen_t tolen)`.
pub const LWIP_SENDTO: usize = 0x065F_D359;

/// `int lwip_recv(int s, void *mem, size_t len, int flags)`.
pub const LWIP_RECV: usize = 0x065F_CF67;

/// `int lwip_recvfrom(int s, void *mem, size_t len, int flags,
///                    struct sockaddr *from, socklen_t *fromlen)`.
pub const LWIP_RECVFROM: usize = 0x065F_C6B5;

/// `int lwip_close(int s)`.
pub const LWIP_CLOSE: usize = 0x065F_BEEB;

/// `int lwip_select(int maxfdp1, fd_set *readfds, fd_set *writefds,
///                  fd_set *exceptfds, struct timeval *timeout)`.
pub const LWIP_SELECT: usize = 0x065F_DF5D;

/// `int lwip_fcntl(int s, int cmd, int arg)` — cmd 3=F_GETFL, 4=F_SETFL.
pub const LWIP_FCNTL: usize = 0x0660_0893;

/// `int lwip_ioctl(int s, u32 cmd, void *argp)` — FIONBIO = 0x8004667E.
pub const LWIP_IOCTL: usize = 0x065F_F7E3;

/// `int lwip_setsockopt(int s, int level, int optname, const void *optval,
///                      socklen_t optlen)`.
pub const LWIP_SETSOCKOPT: usize = 0x0660_0345;

/// `int lwip_getsockopt(int s, int level, int optname, void *optval,
///                      socklen_t *optlen)`.
pub const LWIP_GETSOCKOPT: usize = 0x065F_F2E7;

/// BETA0905 export #242, IPv4 sockaddr with u32 in/out length.
pub const LWIP_GETSOCKNAME: usize = 0x065F_E985;

/// BETA0905 export #239, how=1 closes the TCP write half.
pub const LWIP_SHUTDOWN: usize = 0x065F_E623;

/// `int lwip_getaddrinfo(const char *node, const char *service,
///                       const struct addrinfo *hints, struct addrinfo **res)`.
pub const LWIP_GETADDRINFO: usize = 0x0664_F901;

/// `int lwip_getaddrinfo_with_pcid(..., struct addrinfo **res, u8 pcid)` —
/// `pcid` is 1-based (`netif_find_by_pcid(pcid - 1)`).
pub const LWIP_GETADDRINFO_WITH_PCID: usize = 0x0664_F911;

/// `void lwip_freeaddrinfo(struct addrinfo *ai)`.
pub const LWIP_FREEADDRINFO: usize = 0x0664_EF2F;

/// `int lwip_getTcpState(int s)` — lwIP `tcp_state` (4 = ESTABLISHED) or -1.
pub const LWIP_GETTCPSTATE: usize = 0x0660_0979;

/// `struct netif *netif_get_default_nw(void)` — default netif or NULL.
pub const NETIF_GET_DEFAULT_NW: usize = 0x06AC_B0A7;

// ---------------------------------------------------------------------------
// RAM flags / magic words
// ---------------------------------------------------------------------------

/// USB REPL (port 3) TX gate: `*(u8*)0x06B32F54 == 1` lets `QlUARTTx` send
/// port-3 data through `0x067D627A`; while 0 that routine frees the buffer and
/// drops it.  `0x06B32F50` is the per-channel `mvUsbATPOpen[chan]` array:
/// `[0x06B32F50]` = AT channel, `[0x06B32F54]` = REPL/modem channel 4.
/// Only one writer in OSLO: `0x067D560C` (`sub_67D55D2`, modem4 RX-data
/// callback) — so a host that merely opens the port / raises DTR never sets it.
pub const USB_TX_GATE: usize = 0x06B3_2F54;

/// Soft download flag read by OBM (`0x07805848: ldr r2,[0x07C7F048]`) and
/// compared against `0x444B4E4F`; writing it and resetting enters download mode.
pub const DL_MAGIC_ADDR: usize = 0x07C7_F048;
/// `0x444B4E4F` little-endian (memory bytes `4F 4E 4B 44`).
pub const DL_MAGIC_BYTES: [u8; 4] = [0x4F, 0x4E, 0x4B, 0x44];

// ---------------------------------------------------------------------------
// Port 3 (USB REPL) defaults
// ---------------------------------------------------------------------------

/// UART port index of the USB REPL virtual COM port.
pub const UART_PORT_REPL: u32 = 3;
/// Baud argument passed to `ql_uart_open(3, ..)` (ignored by port 3; mirrors
/// the original app's `sub_7366F90`).
pub const UART_BAUD: u32 = 115_200;

// ---------------------------------------------------------------------------
// On-chip peripherals — GPIO/ExtInt, UART, SPI, I2C, FS_U files, PM
// ---------------------------------------------------------------------------
//
// Every address below is a **Thumb entry** (odd, thumb bit set) of an OSLO p4
// (base `0x069F0000`) export; the code sits at the even address.  Sources:
// `docs/hal/pinout_periph.md` and `docs/abi/eth_pm_abi.md` (both IDA-verified against
// the BETA0905 expansion table at `0x06BF4xxx`).

/// `int ql_gpio_init(int pin, int dir, int pull, int level)`
///
/// `pin` is the **chip GPIO number 0..=127** (not the QuecPython `Pin.GPIOx`
/// index; see `ec200a_hal::gpio::PinId`).  `dir`: 0 = input, 1 = output;
/// `pull`: 0 = disable, 1 = pull-up, 2 = pull-down; `level` only matters for
/// outputs.  `>= 0x80` is rejected by the inner `eint_cfg` (`-93`).
pub const QL_GPIO_INIT: usize = 0x06A5_3F89;

/// `int ql_gpio_deinit(int pin)` — clears pad function/direction/pull.
pub const QL_GPIO_DEINIT: usize = 0x06A5_407B;

/// `int ql_gpio_set_level(int pin, int level)` — outputs only
/// (an input pin fails with `-81` → the adapter returns `-1`).
pub const QL_GPIO_SET_LEVEL: usize = 0x06A5_409F;

/// `int ql_gpio_get_level(int pin, u8 *out)`.
pub const QL_GPIO_GET_LEVEL: usize = 0x06A5_40D7;

/// `int ql_gpio_set_direction(int pin, int dir)` — 0 = in, 1 = out.
pub const QL_GPIO_SET_DIRECTION: usize = 0x06A5_40FB;

/// `int ql_gpio_get_direction(int pin, u8 *out)` — 0 = in, 1 = out.
pub const QL_GPIO_GET_DIRECTION: usize = 0x06A5_412D;

/// `int ql_gpio_set_pull(int pin, int pull)` (0/1/2, see [`QL_GPIO_INIT`]).
pub const QL_GPIO_SET_PULL: usize = 0x06A5_4151;

/// `int ql_gpio_get_pull(int pin, u8 *out)`.
pub const QL_GPIO_GET_PULL: usize = 0x06A5_4183;

/// `int ql_eint_register(int pin, int trigger, int pull, void *irq_cb, void *wu_cb)`
///
/// `trigger`: 1 = rising, 2 = falling, 3 = both.  `irq_cb` runs in the normal
/// GPIO IRQ (`"gpio_irq"`, priority 2); `wu_cb` runs on the wake-up path
/// (`"gpio_wu_irq"`).  Both are plain Thumb function pointers.  Registers one
/// of the two per call (pass `null` for the unused one).
pub const QL_EINT_REGISTER: usize = 0x06A5_41A9;

/// `int ql_eint_unregister(int pin)`.
pub const QL_EINT_UNREGISTER: usize = 0x06A5_435D;

/// `int ql_eint_enable(int pin, int trigger)` — normal IRQ path; requires the
/// pin to be configured as an input (`-91` otherwise).
pub const QL_EINT_ENABLE: usize = 0x06A5_45F5;

/// `int ql_eint_disable(int pin)`.
pub const QL_EINT_DISABLE: usize = 0x06A5_4625;

/// `int ql_eint_enable_wakeup(int pin, int trigger)` — wake-up path (this is
/// what the vendor APP uses for every ExtInt pin except `GPIO27`).
pub const QL_EINT_ENABLE_WAKEUP: usize = 0x06A5_465B;

/// `int ql_eint_disable_wakeup(int pin)`.
pub const QL_EINT_DISABLE_WAKEUP: usize = 0x06A5_468B;

/// `void ql_check_pin_net_mode(int mode, int pin)` — only `pin == 123`
/// (QuecPython `GPIO5`) is affected: `mode != 0` releases the pin from OSLO's
/// LED task (`[0x6BDF087] = 1`), `0` hands it back.
pub const QL_CHECK_PIN_NET_MODE: usize = 0x06A5_46B9;

/// `int ql_uart_close(u32 port)` — releases the port rings (port 0 restores the
/// debug log that `ql_uart_open(0, ..)` silenced).
pub const QL_UART_CLOSE: usize = 0x06A5_4D85;

/// `int ql_uart_set_dcbconfig(u32 port, const u8 *dcb8)` — `dcb8` = 8 bytes:
/// `{u32 baud, u8 data_bits_code, u8 stop_code, u8 parity, u8 flow}`
/// (data bits 0..3 = 5..8; stop 0/1 = 1/2; parity 0/1/2 = none/even/odd;
/// flow is honoured on port 2 only).
pub const QL_UART_SET_DCBCONFIG: usize = 0x06A5_4E73;

/// `void ql_uart_get_dcbconfig(u32 port, u8 *out8)` — same 8-byte layout.
pub const QL_UART_GET_DCBCONFIG: usize = 0x06A5_4F1D;

/// `ql_uart_register_cb(u32 port, void (*cb)(u32 port, u32 *readable_len))` —
/// legacy RX callback slot `0x6CE6C14 + 32*port`; invoked in `QlUARTRx` task
/// context after RX bytes are queued. Ports 1/2/3 share the dispatcher.
pub const QL_UART_REGISTER_CB: usize = 0x06A5_4E0F;

/// `int ql_spi_init(u32 port, u32 mode, u32 clk)`
///
/// `port`: 0 = SSP0 (`0xD401B000`), 2 = SSP1 (`0xD401B800`), 1 = SSP2
/// (`0xD401C000`, not bonded out on EC200A-CNHA).  `clk` 7..=13 →
/// 812.5 kHz … 52 MHz; the app passes `machine_clk + 7`.
pub const QL_SPI_INIT: usize = 0x06AD_9E75;

/// `int ql_spi_write(u32 port, const u8 *buf, u32 len)` — blocking.
pub const QL_SPI_WRITE: usize = 0x06AD_9EAD;

/// `int ql_spi_read(u32 port, u8 *buf, u32 len)` — blocking.
pub const QL_SPI_READ: usize = 0x06AD_9F07;

/// `int ql_spi_write_read(u32 port, u8 *rx, const u8 *tx, u32 len)` — full
/// duplex, blocking.
pub const QL_SPI_WRITE_READ: usize = 0x06AD_9F67;

/// `int ql_i2c_init(u32 port, u32 mode)` — only port 0 (`0xD4011000`) and 1
/// (`0xD4010800`); mode 0 = standard, 1 = fast.  Port 1 pins (pad 10/11) are
/// not available on EC200A-CNHA.
pub const QL_I2C_INIT: usize = 0x06AD_953B;

/// `int ql_i2c_write_ext(u32 port, u32 slave, const u8 *cmd, u32 cmdlen,
///                       const u8 *data, u32 datalen)` — `slave` is 7-bit.
pub const QL_I2C_WRITE_EXT: usize = 0x06AD_999D;

/// `int ql_i2c_read_ext_delay(u32 port, u32 slave, const u8 *cmd, u32 cmdlen,
///                            u8 *rbuf, u32 rdlen, u32 delay_ms)`.
pub const QL_I2C_READ_EXT_DELAY: usize = 0x06AD_9A71;

/// BETA0905 fixed-file FOTA. See `docs/abi/fota_abi.md` §§2–4.
pub const QL_FOTA_IMAGE_VERIFY: usize = 0x06AD_9C69;
pub const QL_UPDATER_FOTA_PARAM: usize = 0x06AD_9C6D;
/// Download task active byte tested by #102. It is not a lock.
pub const FOTA_DOWNLOADING: usize = 0x06B3_C2D3;
/// Aligned code words sampled before entering the official local FOTA path.
pub const FOTA_PROBES: &[(usize, u32)] = &[
    (RESOLVER_SLOT_ADDR, RESOLVER_EXPECT),
    (QL_RTOS_TASK_GET_CURRENT_REF - 1, 0xBE11_F031),
    (QL_FOPEN - 1, 0xBF3C_F52F),
    (QL_FCLOSE - 1, 0xB814_F530),
    (QL_FREAD - 1, 0xB93D_F530),
    (QL_FWRITE - 1, 0xBA10_F530),
    (QL_REMOVE - 1, 0xBEB5_F530),
    (QL_STAT - 1, 0xBF99_F530),
    (QL_FOTA_IMAGE_VERIFY - 1, 0xBAB9_F760),
    (QL_UPDATER_FOTA_PARAM - 1, 0xBFB5_F7B6),
    (0x06A3_A20C, 0xF5CF_A0A2),
    (0x06A9_0BE8, 0xFB65_F7FF),
    (0x06AB_64A4, 0x200F_2100),
];

/// `int ql_fopen(const char *path, const char *mode)` — FDI file API.
/// See `docs/abi/fota_abi.md` §9.5 for the FAT volume mapping.
///
/// `mode` length 2..=3, **second char must be `b`/`B`**, third optional `+`:
/// `"rb"`, `"wb"`, `"ab"`, `"qb"`, `"rb+"`, `"wb+"`, `"ab+"`, `"qb+"`.
/// `path`: a leading `/` or `\` is skipped, any other `/` `\` `?` `*` is
/// rejected → **flat root names only**, ≤127 chars.  Returns a 1-based handle
/// `1..=8`, **0 on failure**.
pub const QL_FOPEN: usize = 0x06AD_9BE1;

/// `int ql_fclose(u16 fp)` — 0 on success, `-1` for a bad handle.
pub const QL_FCLOSE: usize = 0x06AD_9BE5;

/// `int ql_fread(void *buf, u32 size, u32 count, u16 fp)` — returns the
/// number of **items** read (`bytes / size`, `0` at EOF, negative on error).
/// Pass `size = 1` when you want a byte count.
pub const QL_FREAD: usize = 0x06AD_9BE9;

/// `int ql_fwrite(const void *buf, u32 size, u32 count, u16 fp)` — returns
/// the number of **items** written (`bytes / size`, negative on error).
/// Pass `size = 1` when you want a byte count.
pub const QL_FWRITE: usize = 0x06AD_9BED;

/// `int ql_fseek(u16 fp, i32 offset, i32 whence)` — `whence` 0/1/2 =
/// `SEEK_SET`/`SEEK_CUR`/`SEEK_END`; returns 0 on success, `-1` on error (it
/// does **not** return the new position).  There is **no** `ql_ftell`: the
/// size comes from [`QL_STAT`] (`st[1]`) and the position must be tracked by
/// the caller.
pub const QL_FSEEK: usize = 0x06AD_9BF1;

/// `int ql_remove(const char *path)` — 0 on success, `-1` on failure.
pub const QL_REMOVE: usize = 0x06AD_9BF5;

/// `int ql_rename(const char *from, const char *to)` — 0 ok, `-1` error.
pub const QL_RENAME: usize = 0x06AD_9BF9;

/// `int ql_stat(const char *path, u32 st[3])` — writes 12 bytes:
/// `st[0]` attribute (`0x10` dir, `0x20` regular file), **`st[1]` size**,
/// `st[2]` time.  `st` must not be NULL.  Returns 0, or a negative error
/// (`-18` not mounted, `-1` missing).
pub const QL_STAT: usize = 0x06AD_9BFD;

/// `int ql_autosleep_enable_safty(u32 enable)` — the supported autosleep
/// master switch (`0`/`1`); writes the "safty" byte and re-evaluates OSLO's
/// internal wakelock table.  Returns `0` = success, `1` = failure.
pub const QL_AUTOSLEEP_ENABLE_SAFTY: usize = 0x06AB_6441;

/// `int ql_sleep_flags_create(void **out, u32 key)` — creates one 24-byte vote
/// node and stores its handle in `*out`; 0 = success (`out == NULL` → 1, and
/// leaks the node).
pub const QL_SLEEP_FLAGS_CREATE: usize = 0x06AB_634D;

/// `int ql_sleep_flags_set(void *node, u32 mask, u32 mode)` — `mode == 0` does
/// `flags |= mask` (set bits = block sleep); **`mode == 2` does `flags &=
/// mask` (clear bits = release)**; any other mode returns 1; `node == NULL` →
/// 1, bad magic → 2.  Returns the evaluator result 0/1.
pub const QL_SLEEP_FLAGS_SET: usize = 0x06AB_63A3;

/// `int ql_sleep_flags_group_delete(void *node)` — unlinks, `count--`, frees
/// and re-evaluates; `node == NULL` → 0 (no-op), bad magic → 2.
pub const QL_SLEEP_FLAGS_GROUP_DELETE: usize = 0x06AB_63E3;

/// `int ql_usb_get_connect_state(void)` — `0` = detached, `1` = attached,
/// `-1` = the internal mutex could not be created.
pub const QL_USB_GET_CONNECT_STATE: usize = 0x06AD_A971;

/// `int ql_usbdect_register_cb(int (*cb)(int state))` — **one** callback at a
/// time; the slot is non-zero or `cb == NULL` → `-1`, success `0`.
pub const QL_USBDECT_REGISTER_CB: usize = 0x06AD_A975;

/// `int ql_usbdect_unregister_cb(void)` — clears the slot, returns 0.
pub const QL_USBDECT_UNREGISTER_CB: usize = 0x06AD_A979;

// Diagnostic, peripheral, listener and TLS exports. See corresponding ABI
// chapters. Addresses include the Thumb bit, verified against oslo_exports.csv.
pub const QL_RTOS_GET_FREE_HEAP_SIZE: usize = 0x06A5_3F11;
pub const QL_RTC_SET_TIME: usize = 0x06AB_6787;
pub const QL_RTC_GET_TIME: usize = 0x06AB_6775;
pub const QL_MACHINE_WDT_INIT: usize = 0x06AD_A2F7;
pub const QL_MACHINE_WDT_FEED: usize = 0x06AD_A365;
pub const QL_MACHINE_WDT_STOP: usize = 0x06AD_A391;
pub const QL_DEV_GET_IMEI: usize = 0x06AC_9EA5;
// BETA0905 #135..137. #140 returns success without producing any text.
pub const QL_DEV_GET_FIRMWARE_VERSION: usize = 0x06AC_9EEB;
pub const QL_DEV_GET_MODEL: usize = 0x06AC_9F0D;
pub const QL_DEV_GET_SN: usize = 0x06AC_9F35;
pub const QL_SIM_GET_IMSI: usize = 0x06A5_62C7;
pub const QL_SIM_GET_ICCID: usize = 0x06A5_6313;
pub const QL_NW_GET_SIGNAL_STRENGTH: usize = 0x06AB_2151;
// BETA0905 #93–95, #119/#122, #183/#184/#189. See docs/abi/qpy_onchip_abi.md.
pub const QL_GET_POWERUP_REASON: usize = 0x06AB_64ED;
pub const QL_GET_POWERDOWN_REASON: usize = 0x06AB_655F;
pub const QL_GET_BATTERY_VOL: usize = 0x06AB_659D;
/// #98. A Thumb branch to a cached, zero-extended byte read.
pub const QL_GET_PWRKEY_STATUS: usize = 0x06AB_623F;
/// Both halves of the branch, the complete getter and its literal, then the resolver.
pub const PWRKEY_PROBES: [(usize, u32); 6] = [
    (QL_GET_PWRKEY_STATUS & !3, 0xF52B_4770),
    ((QL_GET_PWRKEY_STATUS & !3) + 4, 0x48E2_BAFF),
    (0x067E_1840, 0x7800_4807),
    (0x067E_1844, 0x0000_4770),
    (0x067E_1860, 0x06B3_3FA8),
    (RESOLVER_SLOT_ADDR, RESOLVER_EXPECT),
];
pub const QL_ATCMD_SEND_SYNC: usize = 0x06AB_14A7;
pub const QL_ATCMD_GET_PARA_VALUE_STR: usize = 0x06AB_1261;
pub const QL_NW_GET_NITZ_TIME_INFO: usize = 0x06AB_1F07;
pub const QL_NW_GET_OPERATOR_NAME: usize = 0x06AB_1F41;
pub const QL_NW_GET_CELL_INFO: usize = 0x06AB_217F;
pub const QL_NW_GET_CSQ: usize = 0x06AB_1E37;
// BETA0905 event slots, SMS and NV FAT. See docs/abi/qpy_onchip_abi.md §§3–6.
pub const QL_WAN_START: usize = 0x06AB_5875;
pub const QL_SIM_ADD_EVENT_HANDLER: usize = 0x06A5_6BB9;
pub const QL_NW_ADD_EVENT_HANDLER: usize = 0x06AB_352D;
pub const QL_SET_SMS_MSG_MODE: usize = 0x06AB_7AE9;
pub const QL_SMS_SEND_PDU_MSG: usize = 0x06AB_82C3;
pub const QL_SMS_DELETE_MSG: usize = 0x06AB_86AB;
pub const QL_GET_SMS_CENTER_ADDRESS: usize = 0x06AB_8215;
pub const QL_SEARCH_SMS_PDU_MESSAGE: usize = 0x06AB_8E5D;
pub const QL_SMS_ADD_EVENT_HANDLER: usize = 0x06AB_99EF;
pub const QL_GET_SMS_MSG_MODE: usize = 0x06AB_7B33;
pub const QL_GET_SMS_SAVE_LOCATION_AND_NUMS: usize = 0x06AB_8907;
pub const QL_SMS_GET_MSG_STATUS: usize = 0x06AB_9083;
pub const QUECTEL_NV_FAT_FILE_IS_EXIST: usize = 0x06A6_2079;
pub const QUECTEL_NV_FAT_READ_FILE: usize = 0x06A6_22E3;
pub const QUECTEL_NV_FAT_WRITE_FILE: usize = 0x06A6_208B;
pub const QUECTEL_NV_FAT_DELETE_FILE: usize = 0x06A6_28CF;
pub const LWIP_ACCEPT: usize = 0x065F_B663;
pub const LWIP_LISTEN: usize = 0x065F_C4C7;
/// BETA0905, OSLO exports #111 (raw tick), #301..303 (chip GPIO in R0).
pub const QL_RTC_GET_TICKS: usize = 0x06AB_6799;
pub const QL_PWM_ENABLE: usize = 0x06AD_A041;
pub const QL_PWM_DISABLE: usize = 0x06AD_A0B1;
pub const QL_PWM_CONFIG_PLUS_EX: usize = 0x06AD_A1DF;

/// The two functional gates share bit 0 of CLOCKS[0]. Check the exact
/// ql_pwm_disable RMW and its table before touching either register.
pub mod pwm {
    pub const CLOCKS: [usize; 2] = [0xD401_500C, 0xD401_5010];
    pub const PROBES: [(usize, u32); 8] = [
        (0x06AD_A110, 0xF850_485C),
        (0x06AD_A114, 0x6801_0024),
        (0x06AD_A118, 0x0102_F021),
        (0x06AD_A11C, 0x485A_6001),
        (0x06AD_A284, 0x06BF_417C),
        (super::RESOLVER_SLOT_ADDR, super::RESOLVER_EXPECT),
        (0x06BF_417C, CLOCKS[0] as u32),
        (0x06BF_4180, CLOCKS[1] as u32),
    ];
}

pub const QL_ADC_INIT: usize = 0x06AD_9D21;
pub const QL_ADC_READ: usize = 0x06AD_9DCB;
pub const QL_ADC_DEINIT: usize = 0x06AD_9D3B;
pub const MBEDTLS_X509_CRT_FREE: usize = 0x06AC_7F81;
pub const MBEDTLS_SSL_FREE: usize = 0x06A7_AAF1;
pub const MBEDTLS_SSL_CONFIG_FREE: usize = 0x06A7_AC9B;
pub const MBEDTLS_CTR_DRBG_FREE: usize = 0x06AC_2685;
pub const MBEDTLS_ENTROPY_FREE: usize = 0x06AC_27F5;
pub const MBEDTLS_SSL_INIT: usize = 0x06A7_9B67;
pub const MBEDTLS_SSL_CONFIG_INIT: usize = 0x06A7_ABB7;
pub const MBEDTLS_CTR_DRBG_INIT: usize = 0x06AC_238D;
pub const MBEDTLS_X509_CRT_INIT: usize = 0x06AC_832D;
pub const MBEDTLS_ENTROPY_INIT: usize = 0x06AC_27B3;
pub const MBEDTLS_CTR_DRBG_SEED: usize = 0x06AC_266D;
pub const MBEDTLS_X509_CRT_PARSE: usize = 0x06AC_83C3;
pub const MBEDTLS_SSL_CONFIG_DEFAULTS: usize = 0x06A7_ABBD;
pub const MBEDTLS_SSL_CONF_AUTHMODE: usize = 0x06A7_9D75;
pub const MBEDTLS_SSL_CONF_RNG: usize = 0x06A7_9D87;
pub const MBEDTLS_SSL_CONF_CA_CHAIN: usize = 0x06A7_9E39;
pub const MBEDTLS_SSL_SETUP: usize = 0x06A7_9BA9;
pub const MBEDTLS_SSL_SET_HOSTNAME: usize = 0x06A7_9F45;
pub const MBEDTLS_SSL_SET_BIO: usize = 0x06A7_9D9F;
pub const MBEDTLS_SSL_HANDSHAKE: usize = 0x06A7_A125;
pub const MBEDTLS_SSL_GET_VERIFY_RESULT: usize = 0x06A7_A047;
pub const MBEDTLS_SSL_CLOSE_NOTIFY: usize = 0x06A7_A8DF;
pub const MBEDTLS_SSL_WRITE: usize = 0x06A7_A847;
pub const MBEDTLS_SSL_READ: usize = 0x06A7_A2EF;
pub const MBEDTLS_ENTROPY_FUNC: usize = 0x06AC_290F;
pub const MBEDTLS_CTR_DRBG_RANDOM: usize = 0x06AC_2773;
pub const MBEDTLS_SSL_CONF_MAX_VERSION: usize = 0x06A7_9FEB;
pub const MBEDTLS_SSL_CONF_MIN_VERSION: usize = 0x06A7_9FF3;
pub const MBEDTLS_X509_CRT_PARSE_DER: usize = 0x06AC_8335;

/// BETA0905 RMII driver, see `docs/abi/eth_pm_abi.md` §§1–4. The HAL checks
/// the firmware, object chain and live clock before accessing the MDIO port.
pub mod eth {
    pub const CONFIG: usize = 0x06CE_6430;
    pub const HOST: usize = 0x06D8_C284;
    pub const REGISTERED: usize = 0x06BF_41B8;
    pub const TCPIP_QUEUE: usize = 0x06B3_4708;
    pub const LIST: usize = 0x06B5_1F4C;
    pub const DEFAULT: usize = 0x06B5_1F50;
    pub const CLOCK: usize = 0xD428_2960;
    pub const EMAC: u32 = 0xD428_1800;
    pub const COMMAND: usize = EMAC as usize + 0x1A0;
    pub const DATA: usize = EMAC as usize + 0x1A4;
    pub const READ_FN: u32 = 0x0685_6365;
    pub const WRITE_FN: u32 = 0x0685_639B;

    // Thumb pointers. The six-byte writer is internal, not a resolver export.
    pub const WRITE_CONFIG: usize = 0x06A5_18F3;
    pub const REGISTER: usize = 0x06AD_B0DF;
    pub const SET_ADDR: usize = 0x06AD_AE81;
    pub const SET_DNS: usize = 0x06AD_AF35;
    pub const UP: usize = 0x06AD_AF9D;
    pub const DOWN: usize = 0x06AD_AFA7;
    pub const DHCP: usize = 0x06AD_AFB1;
    pub const SET_DEFAULT: usize = 0x06AD_B201;
    pub const STATUS: usize = 0x06AD_B3DF;
    pub const PROBES: &[(usize, u32)] = &[
        (super::RESOLVER_SLOT_ADDR, super::RESOLVER_EXPECT),
        (0x06A5_1C90, CONFIG as u32),
        (0x06A5_1C94, HOST as u32),
        (0x0685_6364, 0xF001_6A00),
        (0x0685_6C28, 0xF884_2002),
        (0x0685_7020, 0x48EC_6204),
        (0x06A5_18F0, 0xB510_BD10),
        (0x06A5_1900, 0xA0E5_4601),
        (0x06A5_1C98, 0x6365_7571),
        (0x06AD_B0DC, 0xE92D_4770),
        (0x06AE_6CD8, 0x6840_4838),
        (0x06AD_AE80, 0x4604_B5FE),
        (0x06AD_AF34, 0x4604_B57C),
        (0x06AD_AF9C, 0x2200_49CA),
        (0x06AD_AFA4, 0x49C9_B4EA),
        (0x06AD_AFB0, 0x41F0_E92D),
        (0x06AD_B200, 0xF04F_B5F8),
        (0x06AD_B3DC, 0xB510_BD10),
    ];
}

/// BETA0905 #93 power-up decoder, its byte addresses and the resolver slot.
pub const BOOT_REASON_PROBES: [(usize, u32); 11] = [
    (QL_GET_POWERUP_REASON & !3, 0x494E_B510),
    (0x06AB_64F0, 0x780A_484C),
    (0x06AB_64F4, 0x7800_494D),
    (0x06AB_6504, 0x7800_484A),
    (0x06AB_6558, 0x2000_BD10),
    (0x06AB_655C, 0x4833_BD10),
    (0x06AB_6624, 0x06B2_15C8),
    (0x06AB_6628, 0x06B2_15CA),
    (0x06AB_662C, 0x06B2_15C9),
    (0x06AB_6630, 0x06B2_15CB),
    (RESOLVER_SLOT_ADDR, RESOLVER_EXPECT),
];

/// BETA0905 ThreadX and shared heap observations. See oslo_capabilities.md §1.2.
pub mod os_diag {
    pub const CURRENT: usize = 0x06B4_7A8C;
    pub const CREATED_COUNT: usize = 0x06B4_7A98;
    pub const SYSTEM_STATE: usize = 0x06B4_7AA8;
    pub const THREAD_ID: u32 = 0x5448_5244;
    pub const TASK_PROBES: &[(usize, u32)] = &[
        (super::RESOLVER_SLOT_ADDR, super::RESOLVER_EXPECT),
        (super::QL_RTOS_TASK_GET_CURRENT_REF - 1, 0xBE11_F031),
        (0x0684_7F54, 0x6800_4801),
        (0x0684_7F5C, CURRENT as u32),
        (0x0694_188C, 0xE3A0_20EF),
        (0x0694_18CC, 0xE584_700C),
        (0x0694_18D0, 0xE584_5014),
        (0x0694_18DC, 0xE584_0010),
        (0x0694_190C, 0xE584_0030),
        (0x0694_1A20, THREAD_ID),
        (0x0694_1A28, CREATED_COUNT as u32),
        (0x0694_1A30, SYSTEM_STATE as u32),
    ];

    pub const POOL: usize = 0x06FD_5000;
    pub const POOL_END: usize = super::LOAD_BASE - 4;
    pub const POOL_HANDLE: usize = 0x06B3_1928;
    pub const ACTIVE_POOL: usize = 0xB002_00F0;
    pub const POOL_ID: u32 = 0x4828_7997;
    // The source of the relocated allocator is in p5. Check its counter
    // updates as well as the exported getter, without calling private code.
    pub const HEAP_PROBES: &[(usize, u32)] = &[
        (super::QL_RTOS_GET_FREE_HEAP_SIZE - 1, 0xBD1E_F01E),
        (0x06B0_4168, 0x6840_481C),
        (0x06B0_41DC, (ACTIVE_POOL - 4) as u32),
        (0x06B0_41E4, POOL_ID),
        (0x06B0_415C, 0x172C_F8D0),
        (0x06B0_4160, 0x0730_F8D0),
        (0x06B0_35C0, 0x0730_F8C5),
        (0x06B0_35CC, 0x0734_F8C5),
        (0x06B0_3DE8, 0x0730_F8C6),
    ];
}
