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

// Thumb interworking stubs. The assembler immediates come exclusively from
// addr.rs. Use a section per stub so optional features cost nothing when dead.
macro_rules! oslo_binding {
    ($name:ident, $address:ident) => {
        global_asm!(concat!(
            ".syntax unified\n.section .text.oslo_ffi.", stringify!($name), ",\"ax\"\n",
            ".p2align 2\n.thumb\n.global ", stringify!($name), "\n.thumb_func\n.type ",
            stringify!($name), ", %function\n", stringify!($name), ":\n",
            "movw r12, #{lo}\nmovt r12, #{hi}\nbx r12\n.arm\n"
        ), lo = const crate::addr::$address & 0xffff, hi = const crate::addr::$address >> 16);
    };
}

oslo_binding!(ql_rtos_get_free_heap_size, QL_RTOS_GET_FREE_HEAP_SIZE);
oslo_binding!(ql_rtc_set_time, QL_RTC_SET_TIME);
oslo_binding!(ql_rtc_get_time, QL_RTC_GET_TIME);
oslo_binding!(ql_machine_wdt_init, QL_MACHINE_WDT_INIT);
oslo_binding!(ql_machine_wdt_feed, QL_MACHINE_WDT_FEED);
oslo_binding!(ql_machine_wdt_stop, QL_MACHINE_WDT_STOP);
oslo_binding!(ql_dev_get_imei, QL_DEV_GET_IMEI);
oslo_binding!(ql_dev_get_firmware_version, QL_DEV_GET_FIRMWARE_VERSION);
oslo_binding!(ql_dev_get_model, QL_DEV_GET_MODEL);
oslo_binding!(ql_dev_get_sn, QL_DEV_GET_SN);
oslo_binding!(ql_power_down, QL_POWER_DOWN);
oslo_binding!(ql_fota_image_verify, QL_FOTA_IMAGE_VERIFY);
oslo_binding!(ql_updater_fota_param, QL_UPDATER_FOTA_PARAM);
oslo_binding!(ql_dev_get_modem_fun, QL_DEV_GET_MODEM_FUN);
oslo_binding!(ql_dev_set_modem_fun, QL_DEV_SET_MODEM_FUN);
oslo_binding!(ql_sim_get_imsi, QL_SIM_GET_IMSI);
oslo_binding!(ql_sim_get_iccid, QL_SIM_GET_ICCID);
oslo_binding!(ql_nw_get_signal_strength, QL_NW_GET_SIGNAL_STRENGTH);
oslo_binding!(ql_get_powerup_reason, QL_GET_POWERUP_REASON);
oslo_binding!(ql_get_powerdown_reason, QL_GET_POWERDOWN_REASON);
oslo_binding!(ql_get_battery_vol, QL_GET_BATTERY_VOL);
oslo_binding!(ql_get_pwrkey_status, QL_GET_PWRKEY_STATUS);
oslo_binding!(ql_atcmd_send_sync, QL_ATCMD_SEND_SYNC);
oslo_binding!(ql_atcmd_get_para_value_str, QL_ATCMD_GET_PARA_VALUE_STR);
oslo_binding!(ql_nw_get_nitz_time_info, QL_NW_GET_NITZ_TIME_INFO);
oslo_binding!(ql_nw_get_operator_name, QL_NW_GET_OPERATOR_NAME);
oslo_binding!(ql_nw_get_cell_info, QL_NW_GET_CELL_INFO);
oslo_binding!(ql_nw_get_csq, QL_NW_GET_CSQ);
oslo_binding!(ql_wan_start, QL_WAN_START);
oslo_binding!(ql_sim_add_event_handler, QL_SIM_ADD_EVENT_HANDLER);
oslo_binding!(ql_nw_add_event_handler, QL_NW_ADD_EVENT_HANDLER);
oslo_binding!(ql_set_sms_msg_mode, QL_SET_SMS_MSG_MODE);
oslo_binding!(ql_sms_send_pdu_msg, QL_SMS_SEND_PDU_MSG);
oslo_binding!(ql_sms_delete_msg, QL_SMS_DELETE_MSG);
oslo_binding!(ql_get_sms_center_address, QL_GET_SMS_CENTER_ADDRESS);
oslo_binding!(ql_search_sms_pdu_message, QL_SEARCH_SMS_PDU_MESSAGE);
oslo_binding!(ql_sms_add_event_handler, QL_SMS_ADD_EVENT_HANDLER);
oslo_binding!(ql_get_sms_msg_mode, QL_GET_SMS_MSG_MODE);
oslo_binding!(
    ql_get_sms_save_location_and_nums,
    QL_GET_SMS_SAVE_LOCATION_AND_NUMS
);
oslo_binding!(ql_sms_get_msg_status, QL_SMS_GET_MSG_STATUS);
oslo_binding!(quectel_nv_fat_file_is_exist, QUECTEL_NV_FAT_FILE_IS_EXIST);
oslo_binding!(quectel_nv_fat_read_file, QUECTEL_NV_FAT_READ_FILE);
oslo_binding!(quectel_nv_fat_write_file, QUECTEL_NV_FAT_WRITE_FILE);
oslo_binding!(quectel_nv_fat_delete_file, QUECTEL_NV_FAT_DELETE_FILE);
oslo_binding!(lwip_accept, LWIP_ACCEPT);
oslo_binding!(lwip_listen, LWIP_LISTEN);
oslo_binding!(lwip_getsockname, LWIP_GETSOCKNAME);
oslo_binding!(lwip_shutdown, LWIP_SHUTDOWN);
oslo_binding!(ql_rtc_get_ticks, QL_RTC_GET_TICKS);
oslo_binding!(ql_pwm_enable, QL_PWM_ENABLE);
oslo_binding!(ql_pwm_disable, QL_PWM_DISABLE);
oslo_binding!(ql_pwm_config_plus_ex, QL_PWM_CONFIG_PLUS_EX);
oslo_binding!(ql_adc_init, QL_ADC_INIT);
oslo_binding!(ql_adc_read, QL_ADC_READ);
oslo_binding!(ql_adc_deinit, QL_ADC_DEINIT);
oslo_binding!(mbedtls_x509_crt_free, MBEDTLS_X509_CRT_FREE);
oslo_binding!(mbedtls_ssl_free, MBEDTLS_SSL_FREE);
oslo_binding!(mbedtls_ssl_config_free, MBEDTLS_SSL_CONFIG_FREE);
oslo_binding!(mbedtls_ctr_drbg_free, MBEDTLS_CTR_DRBG_FREE);
oslo_binding!(mbedtls_entropy_free, MBEDTLS_ENTROPY_FREE);
oslo_binding!(mbedtls_ssl_init, MBEDTLS_SSL_INIT);
oslo_binding!(mbedtls_ssl_config_init, MBEDTLS_SSL_CONFIG_INIT);
oslo_binding!(mbedtls_ctr_drbg_init, MBEDTLS_CTR_DRBG_INIT);
oslo_binding!(mbedtls_x509_crt_init, MBEDTLS_X509_CRT_INIT);
oslo_binding!(mbedtls_entropy_init, MBEDTLS_ENTROPY_INIT);
oslo_binding!(mbedtls_ctr_drbg_seed, MBEDTLS_CTR_DRBG_SEED);
oslo_binding!(mbedtls_x509_crt_parse, MBEDTLS_X509_CRT_PARSE);
oslo_binding!(mbedtls_ssl_config_defaults, MBEDTLS_SSL_CONFIG_DEFAULTS);
oslo_binding!(mbedtls_ssl_conf_authmode, MBEDTLS_SSL_CONF_AUTHMODE);
oslo_binding!(mbedtls_ssl_conf_rng, MBEDTLS_SSL_CONF_RNG);
oslo_binding!(mbedtls_ssl_conf_ca_chain, MBEDTLS_SSL_CONF_CA_CHAIN);
oslo_binding!(mbedtls_ssl_setup, MBEDTLS_SSL_SETUP);
oslo_binding!(mbedtls_ssl_set_hostname, MBEDTLS_SSL_SET_HOSTNAME);
oslo_binding!(mbedtls_ssl_set_bio, MBEDTLS_SSL_SET_BIO);
oslo_binding!(mbedtls_ssl_handshake, MBEDTLS_SSL_HANDSHAKE);
oslo_binding!(mbedtls_ssl_get_verify_result, MBEDTLS_SSL_GET_VERIFY_RESULT);
oslo_binding!(mbedtls_ssl_close_notify, MBEDTLS_SSL_CLOSE_NOTIFY);
oslo_binding!(mbedtls_ssl_write, MBEDTLS_SSL_WRITE);
oslo_binding!(mbedtls_ssl_read, MBEDTLS_SSL_READ);
oslo_binding!(mbedtls_entropy_func, MBEDTLS_ENTROPY_FUNC);
oslo_binding!(mbedtls_ctr_drbg_random, MBEDTLS_CTR_DRBG_RANDOM);
oslo_binding!(mbedtls_ssl_conf_max_version, MBEDTLS_SSL_CONF_MAX_VERSION);
oslo_binding!(mbedtls_ssl_conf_min_version, MBEDTLS_SSL_CONF_MIN_VERSION);
oslo_binding!(mbedtls_x509_crt_parse_der, MBEDTLS_X509_CRT_PARSE_DER);

/// NW and SMS have distinct single callbacks with the same borrowed payload ABI.
pub type EventCallback = unsafe extern "C" fn(u32, *const u8, u32, *mut u8);

// BETA0905, docs/abi/qpy_onchip_abi.md §§3–6. Register static callbacks only.
unsafe extern "C" {
    pub fn ql_wan_start(cb: unsafe extern "C" fn(u32, i32)) -> i32;
    pub fn ql_sim_add_event_handler(cb: unsafe extern "C" fn(u32, *mut u8), ctx: *mut u8) -> i32;
    pub fn ql_nw_add_event_handler(cb: EventCallback, ctx: *mut u8) -> i32;
    pub fn ql_sms_add_event_handler(cb: EventCallback, ctx: *mut u8) -> i32;
    pub fn ql_sms_get_msg_status() -> i32;
    pub fn ql_get_sms_center_address(out: *mut [u8; 258]) -> i32;
    pub fn ql_get_sms_save_location_and_nums(
        rd: *mut [u32; 3],
        wr: *mut [u32; 3],
        rx: *mut [u32; 3],
    ) -> i32;
    pub fn ql_get_sms_msg_mode(mode: *mut u32) -> i32;
    pub fn ql_set_sms_msg_mode(mode: u32) -> i32;
    pub fn ql_search_sms_pdu_message(index: i32, out: *mut [u8; 513]) -> i32;
    pub fn ql_sms_send_pdu_msg(number: *const u8, body: *const u8, encoding: u32) -> i32;
    pub fn ql_sms_delete_msg(index: i32) -> i32;
    pub fn quectel_nv_fat_file_is_exist(path: *const u8) -> i32;
    pub fn quectel_nv_fat_read_file(path: *const u8, out: *mut u8, capacity: u32) -> i32;
    pub fn quectel_nv_fat_write_file(path: *const u8, data: *const u8, len: u32) -> i32;
    pub fn quectel_nv_fat_delete_file(path: *const u8) -> i32;
}

// See docs/net/cellular_abi.md, docs/hal/pinout_periph.md and docs/net/net_abi.md. Only use in tasks with
// IRQ enabled. Signal output is nine aligned i32 words. ADC read returns 1
// for success. WDT init requires a live three-word config, not an enable bit.
unsafe extern "C" {
    pub fn ql_rtos_get_free_heap_size() -> u32;
    /// Short, wrapping ROM timebase. Frequency depends on the clock source.
    pub fn ql_rtc_get_ticks() -> u32;
    /// Divisor, paired little-endian u16 high and period, clock byte + padding.
    pub fn ql_pwm_config_plus_ex(chip: u32, config: *const [u32; 3]) -> i32;
    pub fn ql_pwm_enable(chip: u32) -> i32;
    /// Also drops the shared group clock for BOTH 117 and 118.
    pub fn ql_pwm_disable(chip: u32) -> i32;
    pub fn ql_rtc_set_time(time: *const [i32; 7]) -> i32;
    pub fn ql_rtc_get_time(time: *mut [i32; 7]) -> i32;
    pub fn ql_machine_wdt_init(config: *const [i32; 3]) -> i32;
    pub fn ql_machine_wdt_feed() -> i32;
    pub fn ql_machine_wdt_stop() -> i32;
    pub fn ql_dev_get_imei(out: *mut u8, len: u32) -> i32;
    // #135..137 require cap > strlen and copy only the content, no NUL.
    pub fn ql_dev_get_firmware_version(out: *mut u8, cap: u32) -> i32;
    pub fn ql_dev_get_model(out: *mut u8, cap: u32) -> i32;
    pub fn ql_dev_get_sn(out: *mut u8, cap: u32) -> i32;
    pub fn ql_sim_get_imsi(out: *mut u8, len: u32) -> i32;
    pub fn ql_sim_get_iccid(out: *mut u8, len: u32) -> i32;
    pub fn ql_nw_get_signal_strength(out: *mut i32) -> i32;
    // See docs/abi/qpy_onchip_abi.md. Active modem, no SIM argument. The cell
    // and NITZ buffers must be word-aligned, including on error paths.
    pub fn ql_nw_get_operator_name(out: *mut [u8; 74]) -> i32;
    pub fn ql_nw_get_cell_info(out: *mut [u32; 256]) -> i32;
    pub fn ql_nw_get_nitz_time_info(out: *mut [u32; 10]) -> i32;
    pub fn ql_get_battery_vol() -> u32;
    /// #98. Cached PowerKey level, 0 released or 1 pressed. No IRQ registration.
    pub fn ql_get_pwrkey_status() -> u32;
    pub fn ql_get_powerup_reason() -> i32;
    pub fn ql_get_powerdown_reason() -> i32;
    /// NUL-terminated command with CRLF. NULL/zero output for setters.
    pub fn ql_atcmd_send_sync(
        cmd: *const u8,
        out: *mut u8,
        cap: u32,
        prefix: *const u8,
        timeout: u32,
    ) -> i32;
    /// Returns copied length (excluding NUL) or a negative parse error.
    pub fn ql_atcmd_get_para_value_str(
        src: *mut u8,
        row: i32,
        col: i32,
        dst: *mut u8,
        cap: i32,
    ) -> i32;
    pub fn ql_nw_get_csq(out: *mut u32) -> i32;
    pub fn lwip_accept(s: i32, addr: *mut u8, addrlen: *mut u32) -> i32;
    pub fn lwip_listen(s: i32, backlog: i32) -> i32;
    /// Supply a writable sockaddr and a nonzero capacity in bytes.
    pub fn lwip_getsockname(s: i32, addr: *mut u8, addrlen: *mut u32) -> i32;
    /// Returns zero on success, -1 with errno or a positive error code.
    pub fn lwip_shutdown(s: i32, how: i32) -> i32;
    pub fn ql_adc_init() -> i32;
    pub fn ql_adc_read(channel: u32, mv: *mut u16) -> i32;
    pub fn ql_adc_deinit() -> i32;
}

/// Private-to-firmware layouts and C callback contracts are in docs/net/tls_abi.md.
/// All objects must be independent, initialized and stable until matching free.
pub mod tls {
    pub type Rng = unsafe extern "C" fn(*mut u8, *mut u8, u32) -> i32;
    pub type BioSend = unsafe extern "C" fn(*mut u8, *const u8, u32) -> i32;
    pub type BioRecv = unsafe extern "C" fn(*mut u8, *mut u8, u32) -> i32;
    pub type BioTimeout = unsafe extern "C" fn(*mut u8, *mut u8, u32, u32) -> i32;

    unsafe extern "C" {
        pub fn mbedtls_x509_crt_free(crt: *mut u8);
        pub fn mbedtls_ssl_free(ssl: *mut u8);
        pub fn mbedtls_ssl_config_free(conf: *mut u8);
        pub fn mbedtls_ctr_drbg_free(drbg: *mut u8);
        pub fn mbedtls_entropy_free(entropy: *mut u8);
        pub fn mbedtls_ssl_init(ssl: *mut u8);
        pub fn mbedtls_ssl_config_init(conf: *mut u8);
        pub fn mbedtls_ctr_drbg_init(drbg: *mut u8);
        pub fn mbedtls_x509_crt_init(crt: *mut u8);
        pub fn mbedtls_entropy_init(entropy: *mut u8);
        pub fn mbedtls_ctr_drbg_seed(
            drbg: *mut u8,
            entropy: Rng,
            ctx: *mut u8,
            custom: *const u8,
            len: u32,
        ) -> i32;
        pub fn mbedtls_x509_crt_parse(chain: *mut u8, data: *const u8, len: u32) -> i32;
        pub fn mbedtls_ssl_config_defaults(
            conf: *mut u8,
            endpoint: i32,
            transport: i32,
            preset: i32,
        ) -> i32;
        pub fn mbedtls_ssl_conf_authmode(conf: *mut u8, mode: i32);
        pub fn mbedtls_ssl_conf_rng(conf: *mut u8, rng: Rng, ctx: *mut u8);
        pub fn mbedtls_ssl_conf_ca_chain(conf: *mut u8, ca: *mut u8, crl: *mut u8);
        pub fn mbedtls_ssl_setup(ssl: *mut u8, conf: *const u8) -> i32;
        pub fn mbedtls_ssl_set_hostname(ssl: *mut u8, host: *const u8) -> i32;
        pub fn mbedtls_ssl_set_bio(
            ssl: *mut u8,
            bio: *mut u8,
            send: BioSend,
            recv: BioRecv,
            recv_timeout: Option<BioTimeout>,
        );
        pub fn mbedtls_ssl_handshake(ssl: *mut u8) -> i32;
        /// #374 reads the active or negotiating session. Snapshot before
        /// ssl_free. UINT32_MAX means no result is available.
        pub fn mbedtls_ssl_get_verify_result(ssl: *const u8) -> u32;
        pub fn mbedtls_ssl_close_notify(ssl: *mut u8) -> i32;
        pub fn mbedtls_ssl_write(ssl: *mut u8, data: *const u8, len: u32) -> i32;
        pub fn mbedtls_ssl_read(ssl: *mut u8, data: *mut u8, len: u32) -> i32;
        pub fn mbedtls_entropy_func(ctx: *mut u8, out: *mut u8, len: u32) -> i32;
        pub fn mbedtls_ctr_drbg_random(ctx: *mut u8, out: *mut u8, len: u32) -> i32;
        pub fn mbedtls_ssl_conf_max_version(conf: *mut u8, major: i32, minor: i32);
        pub fn mbedtls_ssl_conf_min_version(conf: *mut u8, major: i32, minor: i32);
        pub fn mbedtls_x509_crt_parse_der(chain: *mut u8, data: *const u8, len: u32) -> i32;
    }
}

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

    /* ---- on-chip peripherals (docs/hal/pinout_periph.md) ----------------------- */
    OSLO_THUMB_STUB ql_gpio_init,              0x3F89, 0x06A5   /* 0x06A53F89 */
    OSLO_THUMB_STUB ql_gpio_deinit,            0x407B, 0x06A5   /* 0x06A5407B */
    OSLO_THUMB_STUB ql_gpio_set_level,         0x409F, 0x06A5   /* 0x06A5409F */
    OSLO_THUMB_STUB ql_gpio_get_level,         0x40D7, 0x06A5   /* 0x06A540D7 */
    OSLO_THUMB_STUB ql_gpio_set_direction,     0x40FB, 0x06A5   /* 0x06A540FB */
    OSLO_THUMB_STUB ql_gpio_get_direction,     0x412D, 0x06A5   /* 0x06A5412D */
    OSLO_THUMB_STUB ql_gpio_set_pull,          0x4151, 0x06A5   /* 0x06A54151 */
    OSLO_THUMB_STUB ql_gpio_get_pull,          0x4183, 0x06A5   /* 0x06A54183 */
    OSLO_THUMB_STUB ql_eint_register,          0x41A9, 0x06A5   /* 0x06A541A9 */
    OSLO_THUMB_STUB ql_eint_unregister,        0x435D, 0x06A5   /* 0x06A5435D */
    OSLO_THUMB_STUB ql_eint_enable,            0x45F5, 0x06A5   /* 0x06A545F5 */
    OSLO_THUMB_STUB ql_eint_disable,           0x4625, 0x06A5   /* 0x06A54625 */
    OSLO_THUMB_STUB ql_eint_enable_wakeup,     0x465B, 0x06A5   /* 0x06A5465B */
    OSLO_THUMB_STUB ql_eint_disable_wakeup,    0x468B, 0x06A5   /* 0x06A5468B */
    OSLO_THUMB_STUB ql_check_pin_net_mode,     0x46B9, 0x06A5   /* 0x06A546B9 */
    OSLO_THUMB_STUB ql_uart_close,             0x4D85, 0x06A5   /* 0x06A54D85 */
    OSLO_THUMB_STUB ql_uart_set_dcbconfig,     0x4E73, 0x06A5   /* 0x06A54E73 */
    OSLO_THUMB_STUB ql_uart_get_dcbconfig,     0x4F1D, 0x06A5   /* 0x06A54F1D */
    OSLO_THUMB_STUB ql_uart_register_cb,       0x4E0F, 0x06A5   /* 0x06A54E0F */
    OSLO_THUMB_STUB ql_spi_init,               0x9E75, 0x06AD   /* 0x06AD9E75 */
    OSLO_THUMB_STUB ql_spi_write,              0x9EAD, 0x06AD   /* 0x06AD9EAD */
    OSLO_THUMB_STUB ql_spi_read,               0x9F07, 0x06AD   /* 0x06AD9F07 */
    OSLO_THUMB_STUB ql_spi_write_read,         0x9F67, 0x06AD   /* 0x06AD9F67 */
    OSLO_THUMB_STUB ql_i2c_init,               0x953B, 0x06AD   /* 0x06AD953B */
    OSLO_THUMB_STUB ql_i2c_write_ext,          0x999D, 0x06AD   /* 0x06AD999D */
    OSLO_THUMB_STUB ql_i2c_read_ext_delay,     0x9A71, 0x06AD   /* 0x06AD9A71 */
    OSLO_THUMB_STUB ql_fopen,                  0x9BE1, 0x06AD   /* 0x06AD9BE1 */
    OSLO_THUMB_STUB ql_fclose,                 0x9BE5, 0x06AD   /* 0x06AD9BE5 */
    OSLO_THUMB_STUB ql_fread,                  0x9BE9, 0x06AD   /* 0x06AD9BE9 */
    OSLO_THUMB_STUB ql_fwrite,                 0x9BED, 0x06AD   /* 0x06AD9BED */
    OSLO_THUMB_STUB ql_fseek,                  0x9BF1, 0x06AD   /* 0x06AD9BF1 */
    OSLO_THUMB_STUB ql_remove,                 0x9BF5, 0x06AD   /* 0x06AD9BF5 */
    OSLO_THUMB_STUB ql_rename,                 0x9BF9, 0x06AD   /* 0x06AD9BF9 */
    OSLO_THUMB_STUB ql_stat,                   0x9BFD, 0x06AD   /* 0x06AD9BFD */
    OSLO_THUMB_STUB ql_autosleep_enable_safty, 0x6441, 0x06AB   /* 0x06AB6441 */
    OSLO_THUMB_STUB ql_sleep_flags_create,     0x634D, 0x06AB   /* 0x06AB634D */
    OSLO_THUMB_STUB ql_sleep_flags_set,        0x63A3, 0x06AB   /* 0x06AB63A3 */
    OSLO_THUMB_STUB ql_sleep_flags_group_delete, 0x63E3, 0x06AB /* 0x06AB63E3 */
    OSLO_THUMB_STUB ql_usb_get_connect_state,  0xA971, 0x06AD   /* 0x06ADA971 */
    OSLO_THUMB_STUB ql_usbdect_register_cb,    0xA975, 0x06AD   /* 0x06ADA975 */
    OSLO_THUMB_STUB ql_usbdect_unregister_cb,  0xA979, 0x06AD   /* 0x06ADA979 */

    /* ---- 4G attach / PDP / lwIP socket API (docs/net/net_abi.md) ---------------- */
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
    /// See `docs/abi/memory_map.md` §5 / `docs/abi/boot_abi.md` §6.2.
    pub fn ql_rtos_get_systicks() -> u32;

    /// `void ql_power_reset(void)` — resets the module ~1 s later.
    pub fn ql_power_reset();
    /// #91. No status result. May schedule and disconnect all interfaces.
    pub fn ql_power_down(mode: u32);
    /// #141 and #143 return 0 on success, 1 on error, in task context only.
    pub fn ql_dev_get_modem_fun(out: *mut u32) -> i32;
    pub fn ql_dev_set_modem_fun(fun: u32, rst: u32) -> i32;

    /// `int ql_uart_open(u32 port, u32 baud, u32 cfg_b)`
    pub fn ql_uart_open(port: u32, baud: u32, cfg_b: u32) -> i32;

    /// `int ql_uart_write(u32 port, const void *buf, u32 len)`
    pub fn ql_uart_write(port: u32, buf: *const u8, len: u32) -> i32;

    /// `int ql_uart_read(u32 port, void *buf, u32 len)`
    pub fn ql_uart_read(port: u32, buf: *mut u8, len: u32) -> i32;

    /// `int ql_uart_get_rx_data_len(u32 port)`
    pub fn ql_uart_get_rx_data_len(port: u32) -> i32;

    // =========================================================================
    // On-chip peripherals — GPIO/ExtInt, UART, SPI, I2C, FS_U files, PM
    // Addresses/types verified in `docs/hal/pinout_periph.md` and
    // `docs/abi/eth_pm_abi.md` (BETA0905).  All `pin` arguments are **chip GPIO
    // numbers 0..=127**, never the QuecPython `Pin.GPIOx` index
    // (`ec200a_hal::gpio::PinId` does that translation).
    // =========================================================================

    /// `int ql_gpio_init(int pin, int dir, int pull, int level)` — `dir` 0 = in,
    /// 1 = out; `pull` 0 = none, 1 = up, 2 = down; `level` is driven only for
    /// outputs.  `pin >= 0x80` fails with `-1` (inner `eint_cfg` returns -93).
    pub fn ql_gpio_init(pin: u32, dir: u32, pull: u32, level: u32) -> i32;

    /// `int ql_gpio_deinit(int pin)` — clears pad function/direction/pull.
    pub fn ql_gpio_deinit(pin: u32) -> i32;

    /// `int ql_gpio_set_level(int pin, int level)` — outputs only; an input pin
    /// makes the driver return `-81`, which the adapter maps to `-1`.
    pub fn ql_gpio_set_level(pin: u32, level: u32) -> i32;

    /// `int ql_gpio_get_level(int pin, u8 *out)` — 0 ok, `-1` on a bad pin/NULL.
    pub fn ql_gpio_get_level(pin: u32, out: *mut u8) -> i32;

    /// `int ql_gpio_set_direction(int pin, int dir)` — 0 = in, 1 = out.
    pub fn ql_gpio_set_direction(pin: u32, dir: u32) -> i32;

    /// `int ql_gpio_get_direction(int pin, u8 *out)` — 0 = in, 1 = out.
    pub fn ql_gpio_get_direction(pin: u32, out: *mut u8) -> i32;

    /// `int ql_gpio_set_pull(int pin, int pull)` — 0/1/2.
    pub fn ql_gpio_set_pull(pin: u32, pull: u32) -> i32;

    /// `int ql_gpio_get_pull(int pin, u8 *out)`.
    pub fn ql_gpio_get_pull(pin: u32, out: *mut u8) -> i32;

    /// `int ql_eint_register(int pin, int trigger, int pull, void *irq_cb,
    ///                       void *wu_cb)`
    ///
    /// `trigger`: 1 = rising, 2 = falling, 3 = both.  `irq_cb` is installed on
    /// the normal GPIO IRQ (`"gpio_irq"`, priority 2) and `wu_cb` on the
    /// wake-up dispatcher (`"gpio_wu_irq"`); pass NULL for the unused one.
    /// The callbacks take no arguments (plain Thumb function pointers).
    pub fn ql_eint_register(
        pin: u32,
        trigger: u32,
        pull: u32,
        irq_cb: *const (),
        wu_cb: *const (),
    ) -> i32;

    /// `int ql_eint_unregister(int pin)`.
    pub fn ql_eint_unregister(pin: u32) -> i32;

    /// `int ql_eint_enable(int pin, int trigger)` — normal IRQ path; the pin
    /// must be an input (`-91` otherwise).
    pub fn ql_eint_enable(pin: u32, trigger: u32) -> i32;

    /// `int ql_eint_disable(int pin)`.
    pub fn ql_eint_disable(pin: u32) -> i32;

    /// `int ql_eint_enable_wakeup(int pin, int trigger)` — wake-up path; this is
    /// what the vendor APP uses for every ExtInt pin except `GPIO27`.
    pub fn ql_eint_enable_wakeup(pin: u32, trigger: u32) -> i32;

    /// `int ql_eint_disable_wakeup(int pin)`.
    pub fn ql_eint_disable_wakeup(pin: u32) -> i32;

    /// `void ql_check_pin_net_mode(int mode, int pin)` — only `pin == 123`
    /// (QuecPython `GPIO5`) is affected: `mode != 0` releases the pin from
    /// OSLO's LED task (`[0x6BDF087] = 1`), `0` hands it back.
    pub fn ql_check_pin_net_mode(mode: u32, pin: u32);

    /// `int ql_uart_close(u32 port)` — 0 on success, `-4` for `port >= 4`.
    /// Frees the 4 KiB rings and clears the port context; port 0 re-enables
    /// the debug log that `ql_uart_open(0, ..)` silenced.
    pub fn ql_uart_close(port: u32) -> i32;

    /// `int ql_uart_set_dcbconfig(u32 port, const u8 *dcb8)` — `dcb8` = 8 bytes:
    /// `{u32 baud, u8 data_bits(0..3 = 5..8), u8 stop(0/1 = 1/2),
    ///   u8 parity(0/1/2 = none/even/odd), u8 flow(0/1)}`.  `flow` is honoured
    /// on port 2 only.  Returns 0, or -6/-7 (NULL/bad config).
    pub fn ql_uart_set_dcbconfig(port: u32, dcb: *const u8) -> i32;

    /// `void ql_uart_get_dcbconfig(u32 port, u8 *out8)` — same 8-byte layout.
    pub fn ql_uart_get_dcbconfig(port: u32, out: *mut u8);

    /// `ql_uart_register_cb(u32 port, void (*cb)(u32 port, u32 *readable_len))`
    /// — stores an RX callback in `0x6CE6C14 + 32*port`, clears the `_ex`
    /// callback slot, and returns the port context pointer.  The callback runs
    /// in the `QlUARTRx` ThreadX task (not a hard ISR), after bytes are queued;
    /// `*readable_len` is a task-stack pointer valid only during the callback.
    /// Ports 1, 2 and 3 share this dispatch path (port 3 is USB CDC).
    pub fn ql_uart_register_cb(port: u32, cb: *const ()) -> i32;

    /// `int ql_spi_init(u32 port, u32 mode, u32 clk)` — port 0 = SSP0, 2 = SSP1,
    /// 1 = SSP2 (not bonded out); `mode` 0..3 (CPOL/CPHA), `clk` 7..=13 →
    /// 812.5 kHz … 52 MHz.  Returns 0 or `-1` (bad port/mode/clk).
    pub fn ql_spi_init(port: u32, mode: u32, clk: u32) -> i32;

    /// `int ql_spi_write(u32 port, const u8 *buf, u32 len)` — blocking; 0 ok.
    pub fn ql_spi_write(port: u32, buf: *const u8, len: u32) -> i32;

    /// `int ql_spi_read(u32 port, u8 *buf, u32 len)` — blocking; 0 ok.
    pub fn ql_spi_read(port: u32, buf: *mut u8, len: u32) -> i32;

    /// `int ql_spi_write_read(u32 port, u8 *rx, const u8 *tx, u32 len)` —
    /// full-duplex, blocking; 0 ok, `-1` for a bad port or NULL buffer.
    pub fn ql_spi_write_read(port: u32, rx: *mut u8, tx: *const u8, len: u32) -> i32;

    /// `int ql_i2c_init(u32 port, u32 mode)` — port 0 = TWSI0 (`0xD4011000`),
    /// 1 = TWSI1 (`0xD4010800`, pins not bonded out on EC200A-CNHA); mode
    /// 0 = standard, 1 = fast.
    pub fn ql_i2c_init(port: u32, mode: u32) -> i32;

    /// `int ql_i2c_write_ext(u32 port, u32 slave, const u8 *cmd, u32 cmdlen,
    ///                       const u8 *data, u32 datalen)` — `slave` 7-bit.
    pub fn ql_i2c_write_ext(
        port: u32,
        slave: u32,
        cmd: *const u8,
        cmdlen: u32,
        data: *const u8,
        datalen: u32,
    ) -> i32;

    /// `int ql_i2c_read_ext_delay(u32 port, u32 slave, const u8 *cmd,
    ///                            u32 cmdlen, u8 *rbuf, u32 rdlen,
    ///                            u32 delay_ms)`.
    pub fn ql_i2c_read_ext_delay(
        port: u32,
        slave: u32,
        cmd: *const u8,
        cmdlen: u32,
        rbuf: *mut u8,
        rdlen: u32,
        delay_ms: u32,
    ) -> i32;

    /// #104. Requires sole access to a complete, authenticated BETA0905
    /// package. Checks the file type and old image. Does not authenticate it.
    pub fn ql_fota_image_verify() -> i32;

    /// #105. Requires a verified official package and quiescent system.
    /// May change persistent state even on error. Never retry automatically.
    pub fn ql_updater_fota_param() -> i32;

    /// `int ql_fopen(const char *path, const char *mode)` — FDI file API.
    /// See `docs/abi/fota_abi.md` §9.5 for the FAT volume mapping.
    ///
    /// `mode` length 2..=3, **second char must be `b`/`B`**, third optional
    /// `+`: `"rb"`, `"wb"`, `"ab"`, `"qb"`, `"rb+"`, `"wb+"`, `"ab+"`, `"qb+"`.
    /// `path`: a leading `/` or `\` is skipped; any other `/` `\` `?` `*` is
    /// rejected → **flat root names only** (`"cfg.bin"`, ≤127 chars), no
    /// directories.  Returns a 1-based handle `1..=8`, **0 on failure** (at most
    /// 8 files open).
    pub fn ql_fopen(path: *const u8, mode: *const u8) -> i32;

    /// `int ql_fclose(u16 fp)` — 0 on success, `-1` for a bad handle.
    pub fn ql_fclose(fp: u16) -> i32;

    /// `int ql_fread(void *buf, u32 size, u32 count, u16 fp)` — returns the
    /// number of **items** read (`bytes / size`, `0` at EOF, `< 0` on error).
    /// Use `size = 1` to get a byte count.
    pub fn ql_fread(buf: *mut u8, size: u32, count: u32, fp: u16) -> i32;

    /// `int ql_fwrite(const void *buf, u32 size, u32 count, u16 fp)` — returns
    /// the number of **items** written; `< 0` on error.  `size = 1` = bytes.
    pub fn ql_fwrite(buf: *const u8, size: u32, count: u32, fp: u16) -> i32;

    /// `int ql_fseek(u16 fp, i32 offset, i32 whence)` — `whence` 0/1/2 =
    /// SET/CUR/END; returns 0 on success, `-1` on error (it does **not** return
    /// the new position).  **There is no `ql_ftell`** — the size comes from
    /// [`ql_stat`](ql_stat) (`st[1]`), and the position must be tracked by the
    /// caller.
    pub fn ql_fseek(fp: u16, offset: i32, whence: i32) -> i32;

    /// `int ql_remove(const char *path)` — 0 on success, `-1` on failure.
    pub fn ql_remove(path: *const u8) -> i32;

    /// `int ql_rename(const char *from, const char *to)` — 0 ok, `-1` error.
    pub fn ql_rename(from: *const u8, to: *const u8) -> i32;

    /// `int ql_stat(const char *path, u32 st[3])` — writes 12 bytes:
    /// `st[0]` attribute (`0x10` dir, `0x20` regular file), **`st[1]` size**,
    /// `st[2]` time.  `st` must not be NULL.  Returns 0, or a negative error
    /// (`-18` when the FS is not mounted, `-1` when the entry is missing).
    pub fn ql_stat(path: *const u8, st: *mut u32) -> i32;

    /// `int ql_autosleep_enable_safty(u32 enable)` — the supported autosleep
    /// master switch (`0`/`1`); writes the "safty" byte and re-evaluates OSLO's
    /// internal wakelock table.  Returns `0` = success, `1` = failure.
    pub fn ql_autosleep_enable_safty(enable: u32) -> i32;

    /// `int ql_sleep_flags_create(void **out, u32 key)` — creates one 24-byte
    /// vote node and stores its handle in `*out`; 0 = success.  `out == NULL`
    /// returns 1 (and leaks the node).  The node is `{key, 0x514C504F, next,
    /// prev, flags, refcnt}`.
    pub fn ql_sleep_flags_create(out: *mut *mut u8, key: u32) -> i32;

    /// `int ql_sleep_flags_set(void *node, u32 mask, u32 mode)` — `mode == 0`
    /// does `flags |= mask` (set bits = block sleep); **`mode == 2` does
    /// `flags &= mask` (clear bits = release)**; any other mode returns 1;
    /// `node == NULL` → 1, bad magic → 2.  Returns the evaluator result 0/1.
    pub fn ql_sleep_flags_set(node: *mut u8, mask: u32, mode: u32) -> i32;

    /// `int ql_sleep_flags_group_delete(void *node)` — unlinks, `count--`,
    /// frees and re-evaluates.  `node == NULL` → 0 (no-op), bad magic → 2.
    pub fn ql_sleep_flags_group_delete(node: *mut u8) -> i32;

    /// `int ql_usb_get_connect_state(void)` — `0` = detached, `1` = attached,
    /// `-1` = the internal mutex could not be created.
    pub fn ql_usb_get_connect_state() -> i32;

    /// `int ql_usbdect_register_cb(int (*cb)(int state))` — **one** callback
    /// at a time; the slot is non-zero or `cb == NULL` → `-1`, success `0`.
    pub fn ql_usbdect_register_cb(cb: *const ()) -> i32;

    /// `int ql_usbdect_unregister_cb(void)` — clears the slot, returns 0.
    pub fn ql_usbdect_unregister_cb() -> i32;

    /// `void cache_clean_invalidate(void)` — full I/D cache clean+invalidate.
    pub fn cache_clean_invalidate();

    // =========================================================================
    // 4G attach / SIM / PDP / lwIP socket API — see `docs/net/net_abi.md`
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
    /// (`[0x6B3714A]`); the full mapping table is in `docs/net/net_abi.md` §3.2.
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
    /// `docs/net/net_abi.md` §3.2.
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

    /// #201 accepts index 0 or 1. Provide a zeroed 100-byte buffer.
    /// Copies up to 99 bytes WITHOUT the NUL. Returns 0 on success.
    pub fn ql_nw_get_apn(apn: *mut u8, idx: u32) -> i32;

    /// #200 requests persistent NVRAM writes (record 0x2D10). The index
    /// check does not change the fixed AT*CGDFLT=1 command prefix.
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
    ///   `docs/net/net_abi.md` §5.3.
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
    /// Fills the 84-byte `ql_data_call_info_s` (`docs/net/net_abi.md` §3.3) with the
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
    /// `9` EBADF).  `fd_set` bit index is the fd itself; see `docs/net/net_abi.md`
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
    /// `docs/net/net_abi.md` §4.2).  A blocking socket waits for the handshake.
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
    /// `docs/net/net_abi.md` §3.5/§4.2).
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
    pub fn lwip_setsockopt(s: i32, level: i32, optname: i32, optval: *const u8, optlen: u32)
    -> i32;

    /// `int lwip_getsockopt(int s, int level, int optname, void *optval,
    ///                      socklen_t *optlen)` — `*optlen` is in/out.  The
    /// `SO_ERROR` (`level=0xFFF, optname=0x1007`) error code is the pending
    /// socket error; see `docs/net/net_abi.md` §4.2/§3.5 for the verified option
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
    /// `docs/net/net_abi.md` §3.4.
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
