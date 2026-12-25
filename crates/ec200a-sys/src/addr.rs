//! Fixed addresses of the **BETA0002 / BETA0905** firmware image (OSLO + APP ABI).
//!
//! All values are verified against the vendor packages / silicon and are the
//! only addresses the rest of the workspace may use.  Base version must match:
//! `docs/boot_abi.md` §"底座版本".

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

/// `void ql_power_reset(void)` — resets the module about 1 s later.
/// Only used by the verified soft-download path (`docs/boot_abi.md`).
pub const QL_POWER_RESET: usize = 0x06AB_64A3;

/// `int ql_uart_open(u32 port, u32 baud, u32 cfg_b)`.
/// Port 3 (USB REPL) short-circuits the argument parsing; baud is ignored,
/// passing `115200` mirrors the original app.  Returns 0 / -2 (already open) /
/// -4 (port out of range) / -5 (ring allocation failed).
pub const QL_UART_OPEN: usize = 0x06A5_4BE5;

/// `int ql_uart_write(u32 port, const void *buf, u32 len)`.
/// Enqueues into the port's 4 KiB TX ring; positive = bytes queued, negative
/// error (see `docs/usb_port3.md`).  Does **not** check the TX gate — the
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
