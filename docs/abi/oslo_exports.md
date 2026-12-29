# OSLO 导出表与可用接口（BETA0002 / BETA0905）
> 数据源：BETA0905 OSLO 的静态 `{hash, fn}` 表（BREMAIN 段 `0x06BF4898`，474 项）＋ 1 个预置项
> （`0x06BF5768`，运行期 count = 1 + 474 = **475**）。完整逐项清单见
> [`docs/abi/oslo_exports.csv`](oslo_exports.csv)（`idx, hash, fn, oslo_addr, thumb, name, category, note`）。

## 1. 表的读取与解析
* 静态表 `0x06BF4898`，每项 8 字节 `{ u32 hash, u32 fn }`；`fn` 为 Thumb 地址（bit0=1），
  `oslo_addr = fn & ~1`；**475 个条目全部 `thumb=1`**（474 静态 + idx 474 预置项）。
* 项数 = `u16[0x06BF41B4] + 474`：镜像初值 0；启动 `0x06ACB180` 调 `0x06ADAE24` 写入 1 → **运行期 475 项**，
  随后对全表快排（`ql_sym_lookup` 依赖有序表做二分）。
* `hash = namehash(name)`：

  ```text
  h = 0
  for c in name:  h = (h * 0x1597 + 7*c) & 0xFFFFFFFF;  u = h & 0xFFFF;  h = ((u*u) ^ h) & 0xFFFFFFFF
  ```

* 名称恢复**只靠哈希匹配**（`namehash(候选) == 项 hash` 才收录，不猜测）：
  归档内名字/标识符扫描（318）、固件字符串（解压后的 BETA0001 APP.bin 与 FALCON_CP OSLO 等，4）、
  对 `mbedtls_*` 公共头标识符与 `ql_*/lwip_*` 候选名的哈希枚举（117）。
  结果：**474 个静态项中 439 项有名称**，**35 项未恢复**（CSV 中 `name` 为空、`category=unknown`）；
  第 475 项（预置）名称未恢复。未恢复项固件里没有对应名字字符串，**不得猜测或编造**：

  | idx | hash | fn | | idx | hash | fn |
  |---|---|---|---|---|---|---|
  | 32 | `0xD3C7E46C` | `0x06AD93D9` | | 195 | `0xDF33D1E6` | `0x06AB3779` |
  | 51 | `0x6F07C4CE` | `0x06A5564B` | | 196 | `0xAE0340E0` | `0x06AB37E5` |
  | 89 | `0x1127807E` | `0x06AB6411` | | 197 | `0x030D5740` | `0x06AB37EF` |
  | 110 | `0x33294BE0` | `0x06AB67CD` | | 198 | `0xAF3BE33C` | `0x06AB385B` |
  | 120 | `0xAB169CDC` | `0x06AB11D9` | | 213 | `0x2D88D9C8` | `0x06ABA893` |
  | 121 | `0x09EE5E5E` | `0x06AB11F7` | | 236 | `0x88DE4C9A` | `0x06AB99F9` |
  | 128 | `0x2E999966` | `0x06AB495B` | | 253 | `0xF1E3EE7C` | `0x065FDF15` |
  | 138 | `0xB6D68630` | `0x06AC9F79` | | 258 | `0x7A162F94` | `0x0664EF0D` |
  | 139 | `0xB6C2AF58` | `0x06AC9F7B` | | 268 | `0x1F4152AC` | `0x06AD9C4D` |
  | 144 | `0x2C08EAFA` | `0x06ACA027` | | 306 | `0x32EAC1C2` | `0x06AD9D51` |
  | 145 | `0xB5812126` | `0x06AC9EE5` | | 318 | `0x084514A6` | `0x06ADABB3` |
  | 146 | `0x006BB8FA` | `0x06ACA049` | | 319 | `0xA67CE8B2` | `0x06ADAC09` |
  | 167 | `0x2B073D38` | `0x06ADA701` | | 320 | `0xC773B1B4` | `0x06ADAC3B` |
  | 168 | `0x749CD06E` | `0x06ADA6F1` | | 322 | `0x89A34594` | `0x06ADACCF` |
  | 169 | `0x31965096` | `0x06ADA6B9` | | 331 | `0xA1B9D792` | `0x067631F5` |
  | 170 | `0x7F1E543E` | `0x06ADA67D` | | 443 | `0xDBE3CE86` | `0x06ADB431` |
  | 175 | `0x01191A02` | `0x06ACA18F` | | 472 | `0xF2BF232E` | `0x06A5734F` |
  | 194 | `0xB8279EE2` | `0x06AB371B` | | | | |

* 生成工具（只读归档）：`tools/ida/export_oslo_exports.py --archive <归档目录> [--extra-names <候选名 JSON>]`，
  可重复运行（从 `oslo_p5.bin` 重读表并与 `appabi/namehash.json` 对应项一致；名称在导出时再次哈希校验）。
  `ql_*` 的 C 签名（271 项旧表）见 `docs/abi/ql_symbols.csv` 与归档 `QL_SYMBOLS.md`。

## 2. 动态解析器（ql_sym_lookup）

* `void *ql_sym_lookup(const char *name)` @ `0x06ACB070`（Thumb `0x06ACB071`）：`NULL` 名或未命中返回 0，
  命中返回表项 `fn` 原值（Thumb 奇指针）；哈希后对已排序的 475 项表二分；**无锁、无 OS 调用**
  （初始化后任务/ISR 均可调用，`0x06ACB180` 之后表才有序）。
* 解析器指针链（`[app+0]` 的 `r0` 即交接结构 `0x06B51BBC`）：
  `[r0 + 4] = 0x06BF2F80` → `[+4] = 0x06ACB071`（`0x06BF2F84` 槽）。
* Rust 封装（已实现）：
  * `ec200a_sys::resolver::lookup(handoff_r0, "ql_gpio_init") -> Option<usize>`（校验 `r0` 与
    resolver 槽等于 BETA0905 期望值后才调用；名称放 NUL 结尾的栈缓冲）；
  * `ec200a_sys::resolver::lookup_fn::<F>(handoff_r0, name)` → 直接得到函数指针；
  * `ec200a_rt::handoff_r0()`（`[app+0]` 保存的 r0）与 `ec200a_rt::resolver_lookup(name)`。
* 用途：按名调用未在本仓库 `ffi.rs` 里静态声明的导出（先查 `docs/abi/oslo_exports.csv` 确认存在）；
  静态 FFI（`ec200a_sys::ffi`）仍是热路径首选。

## 3. 可用接口（按域，名称取自 CSV 的已恢复项）

> `ql_*` 签名以 `docs/abi/ql_symbols.csv` / 归档 `QL_SYMBOLS.md` 为准；**未在真机或反汇编核对过的签名不要直接用**。
> [475 项逐项清单](oslo_inventory.md)区分 HAL/RT 调用、仅有 [sys 声明](../../crates/ec200a-sys/src/ffi.rs)和未接入的导出，含匿名项、预置项及各项依据。

### 3.1 网络 / 4G（`network` 164 + `cellular` 96）

* **lwIP socket / netif / DNS / Wi-Fi(5803w) / 以太网(yt8512h) / 其它（78）**：`ql_ssl_ctx_set_opt`, `ql_set_lwip_dns`, `ql_get_lwip_dns`, `lwip_accept`, `lwip_bind`, `lwip_shutdown`, `lwip_close`, `lwip_connect`, `lwip_getsockname`, `lwip_getpeername`, `lwip_setsockopt`, `lwip_getsockopt`, `lwip_listen`, `lwip_recv`, `lwip_recvfrom`, `lwip_send`, `lwip_sendto`, `lwip_socket`, `lwip_select`, `lwip_ioctl`, `lwip_read`, `lwip_write`, `lwip_fcntl`, `lwip_getaddrinfo_with_pcid`, `lwip_freeaddrinfo`, `ipaddr_addr`, `ipaddr_aton`, `ipaddr_ntoa`, `ip6addr_aton`, `ip6addr_ntoa`, `inet_pton`, `inet_ntop`, `lwip_gethostbyname`, `netif_find_by_pcid`, `netif_get_default_nw`, `lwip_getaddrinfo`, `lwip_getTcpState`, `tlv_set_token`, `tlv_encode_info`, `tlv_make_md5_value`, `parse_response_info`, `yt8512h_ethnetif_register`, `yt8512h_ethnetif_set_addr`, `yt8512h_ethnetif_set_dns`, `yt8512h_ethnetif_set_up`, `yt8512h_ethnetif_set_down`, `yt8512h_ethnetif_dhcp`, `yt8512h_ethnetif_ipconfig`, `yt8512h_ethnetif_set_defult_network_card`, `yt8512h_ethnetif_destroy`, `yt8512h_ethnetif_status`, `yt8512h_ethnetif_tx_rx_speed`, `yt8512h_ethnetif_node_list`, `yt8512h_ethnetif_autosleep`, `quec_wlan_5803w_enable`, `quec_wlan_get_5803w_status`, `quec_wlan_set_5803w_ap_ssid`, `quec_wlan_get_5803w_ap_ssid`, `quec_wlan_get_5803w_ap_auth`, `quec_wlan_get_5803w_ap_security`, `quec_wlan_get_5803w_ap_password`, `quec_wlan_get_5803w_ap_channel_mode`, `quec_wlan_get_5803w_ap_channel`, `quec_wlan_get_5803w_ap_b40acs_enable`, `quec_wlan_get_5803w_ap_mac`, `quec_wlan_set_5803w_ap_auth_config`, `quec_wlan_set_5803w_ap_channel_config`, `quec_wlan_5803w_isconnected`, `quec_wlan_set_5803w_ldo_en_pin`, `quec_wlan_set_5803w_reset_pin`, `quec_wlan_set_5803w_host_wake_wlan_pin`, `quec_wlan_set_5803w_wlan_wake_host_pin`, `quec_wlan_init_5803w_driver`, `quec_wlan_get_5803w_data_speed`, `quec_wlan_get_5803w_connection_list`, `quec_wlan_set_5803w_mac`, `quec_wifi_set_5803w_ap_all_cfg`, `quec_wifi_set_defult_network_card`
* **TLS（mbedTLS，86 个导出）**：`mbedtls_net_free`, `mbedtls_x509_crt_free`, `mbedtls_pk_free`, `mbedtls_ssl_free`, `mbedtls_ssl_config_free`, `mbedtls_ctr_drbg_free`, `mbedtls_entropy_free`, `mbedtls_net_init`, `mbedtls_ssl_init`, `mbedtls_ssl_config_init`, `mbedtls_ctr_drbg_init`, `mbedtls_x509_crt_init`, `mbedtls_pk_init`, `mbedtls_entropy_init`, `mbedtls_debug_set_threshold`, `mbedtls_ssl_conf_dbg`, `mbedtls_ctr_drbg_seed`, `mbedtls_x509_crt_parse`, `mbedtls_x509_crt_parse_file`, `mbedtls_pk_parse_keyfile`, `mbedtls_ssl_conf_psk`, `mbedtls_net_connect`, `mbedtls_net_set_block`, `mbedtls_ssl_config_defaults`, `mbedtls_ssl_conf_verify`, `mbedtls_ssl_conf_authmode`, `mbedtls_ssl_conf_rng`, `mbedtls_ssl_conf_ca_chain`, `mbedtls_ssl_conf_own_cert`, `mbedtls_ssl_conf_read_timeout`, `mbedtls_ssl_setup`, `mbedtls_ssl_conf_ciphersuites`, `mbedtls_ssl_set_hostname`, `mbedtls_ssl_set_bio`, `mbedtls_ssl_handshake`, `mbedtls_ssl_get_verify_result`, `mbedtls_ssl_close_notify`, `mbedtls_ssl_write`, `mbedtls_ssl_read`, `mbedtls_entropy_func`, `mbedtls_ctr_drbg_random`, `mbedtls_net_recv_timeout`, `mbedtls_net_send`, `mbedtls_net_recv`, `mbedtls_ssl_conf_max_version`, `mbedtls_ssl_conf_min_version`, `mbedtls_pk_parse_key`, `mbedtls_ssl_list_ciphersuites`, `mbedtls_ssl_get_ciphersuite_name`, `mbedtls_net_set_nonblock`, `mbedtls_x509_crt_verify_info`, `mbedtls_ssl_get_alpn_protocol`, `mbedtls_ssl_conf_alpn_protocols`, `mbedtls_x509_crt_parse_der`, `mbedtls_x509_crt_info`, `mbedtls_ssl_handshake_step`, `mbedtls_ssl_get_peer_cert`, `mbedtls_mpi_write_string`, `mbedtls_pk_get_type`, `mbedtls_ssl_get_bytes_avail`, `mbedtls_base64_decode`, `mbedtls_pk_parse_public_key`, `mbedtls_pk_can_do`, `mbedtls_md_info_from_type`, `mbedtls_md`, `mbedtls_pk_verify`, `mbedtls_md5`, `mbedtls_aes_setkey_dec`, `mbedtls_aes_free`, `mbedtls_aes_init`, `mbedtls_aes_crypt_cbc`, `mbedtls_mpi_read_string`, `mbedtls_mpi_init`, `mbedtls_mpi_free`, `mbedtls_rsa_init`, `mbedtls_rsa_free`, `mbedtls_rsa_import`, `mbedtls_rsa_complete`, `mbedtls_rsa_pkcs1_sign`, `mbedtls_rsa_get_len`, `mbedtls_rsa_pkcs1_encrypt`, `mbedtls_rsa_pkcs1_decrypt`, `mbedtls_ssl_conf_max_frag_len`, `mbedtls_ssl_session_reset`, `mbedtls_ssl_set_session`, `mbedtls_ssl_get_session`
* **蜂窝 / SIM / 短信 / 语音 / CSD（`cellular`，96）**：`ql_register_lwm2m_callcb`, `ql_start_data_call`, `ql_stop_data_call`, `ql_set_auto_connect`, `ql_get_data_call_info`, `ql_wan_start`, `ql_set_data_call_asyn_mode`, `ql_datacall_get_apn`, `ql_get_netif_data_speed`, `ql_sim_get_imsi`, `ql_sim_get_iccid`, `ql_sim_get_phonenumber`, `ql_sim_verify_pin`, `ql_sim_change_pin`, `ql_sim_unblock_pin`, `ql_sim_enable_pin`, `ql_sim_disable_pin`, `ql_sim_get_card_status`, `ql_sim_read_phonebook_record`, `ql_sim_write_phonebook_record`, `ql_sim_set_simdet`, `ql_sim_get_simdet`, `ql_sim_add_event_handler`, `ql_sim_get_pbstatus`, `ql_esim_lpa_get_eid`, `ql_esim_lpa_get_profiles_info`, `ql_esim_lpa_profile_handle`, `ql_esim_qlpa_profile_ota`, `ql_voice_auto_answer`, `ql_voice_call_start`, `ql_voice_call_answer`, `ql_voice_call_end`, `ql_voice_call_wait`, `ql_voice_call_fw_set`, `ql_voice_call_add_event_handler`, `ql_voice_get_autocancle_flag`, `ql_voice_set_autocancle_flag`, `ql_nw_set_config`, `ql_nw_get_config`, `ql_nw_get_nitz_time_info`, `ql_nw_get_operator_name`, `ql_nw_get_reg_status`, `ql_nw_set_selection`, `ql_nw_get_selection`, `ql_nw_get_signal_strength`, `ql_nw_get_cell_info`, `ql_nw_add_event_handler`, `ql_nw_get_csq`, `ql_nw_get_info`, `ql_nw_set_info`, `ql_nw_wait_register`, `ql_nw_set_apn`, `ql_nw_get_apn`, `ql_csd_init`, `ql_csd_modem_config`, `ql_csd_modem_ims_config`, `ql_csd_modem_is_ok`, `ql_csd_dialer_connect`, `ql_csd_dialer_reject`, `ql_csd_dialer_answer`, `ql_csd_set_recv_cb`, `ql_csd_send_data`, `ql_csd_get_dialer_status`, `ql_csd_ring_cli_config`, `ql_csd_get_ring_clcc_info`, `ql_set_sms_msg_mode`, `ql_set_sms_code_mode`, `ql_sms_send_text_msg`, `ql_sms_send_pdu_msg`, `ql_sms_delete_msg`, `ql_get_sms_center_address`, `ql_set_sms_center_address`, `ql_set_sms_save_location`, `ql_set_sms_recive_dealmode`, `ql_search_sms_text_message`, `ql_search_sms_pdu_message`, `ql_sms_add_event_handler`, `ql_get_sms_index`, `ql_sms_send_pdu`, `ql_set_sms_center_address_ex`, `ql_pdu_decode`, `ql_sms_delete_msg_ex`, `ql_get_sms_msg_mode`, `ql_get_sms_code_mode`, `ql_get_sms_save_location_and_nums`, `ql_sms_get_msg_status`, `ql_check_pin_net_mode`, `ql_netlight_enable`, `ql_netlight_state_get`, `ql_pcm_open`, `ql_pcm_read`, `ql_pcm_write`, `ql_pcm_close`, `ql_pcm_play_cb`, `ql_mute_voicecall`, `quec_ecdsa_pub_verifysign`
  * 数据呼叫：`ql_start_data_call`、`ql_stop_data_call`、`ql_set_auto_connect`、`ql_get_data_call_info`、
    `ql_wan_start`、`ql_set_data_call_asyn_mode`、`ql_datacall_get_apn`、`ql_get_netif_data_speed`；
  * 网络状态/配置：`ql_nw_*`（reg/signal/csq/cell/operator/nitz/apn/config/selection/info/event/wait_register）、
    `ql_check_pin_net_mode`、`ql_netlight_*`、`ql_register_lwm2m_callcb`；
  * 飞行模式：`ql_dev_get_modem_fun` / `ql_dev_set_modem_fun`（见 3.6）。

### 3.2 外设

| 域 | 接口（CSV 全部已恢复项） | 备注 |
|---|---|---|
| UART（14） | `ql_uart_open`, `ql_uart_close`, `ql_uart_set_dcbconfig`, `ql_uart_get_dcbconfig`, `ql_uart_write`, `ql_uart_read`, `ql_uart_register_cb`, `ql_uart_flush_fifo`, `ql_uart_register_cb_ex`, `ql_uart_get_rx_data_len`, `ql_uart_register_tx_cb`, `ql_uart_disable_rx`, `seagull_uart_putc`, `seagull_uart_init_py` | port 3（USB REPL）用法见 `usb_port3.md` |
| GPIO / EINT（14） | `ql_gpio_init`, `ql_gpio_deinit`, `ql_gpio_set_level`, `ql_gpio_get_level`, `ql_gpio_set_direction`, `ql_gpio_get_direction`, `ql_gpio_set_pull`, `ql_gpio_get_pull`, `ql_eint_register`, `ql_eint_unregister`, `ql_eint_enable`, `ql_eint_disable`, `ql_eint_enable_wakeup`, `ql_eint_disable_wakeup` | 引脚编号/上下拉枚举以 `QL_SYMBOLS.md` 为准 |
| SPI（4） | `ql_spi_init`, `ql_spi_write_read`, `ql_spi_write`, `ql_spi_read` | |
| I2C（5） | `ql_i2c_init`, `ql_i2c_write`, `ql_i2c_read`, `ql_i2c_write_ext`, `ql_i2c_read_ext_delay` | |
| ADC（3） | `ql_adc_init`, `ql_adc_read`, `ql_adc_deinit` | |
| PWM（3） | `ql_pwm_enable`, `ql_pwm_disable`, `ql_pwm_config_plus_ex` | |

### 3.3 Flash / 文件系统（40）

* `ql_fopen`, `ql_fclose`, `ql_fread`, `ql_fwrite`, `ql_fseek`, `ql_remove`, `ql_rename`, `ql_stat`, `ql_fat_fclose`, `ql_fat_fread`, `ql_fat_fwrite`, `ql_fat_fseek`, `ql_fat_remove`, `ql_fat_rename`, `ql_fat_makedir`, `ql_fat_removedir`, `ql_fat_fsync`, `ql_fat_is_file_exist`, `ql_fat_getstat`, `ql_fat_getfree`, `ql_fat_gettotal`, `ql_fat_diropen`, `ql_fat_dirclose`, `ql_fat_format`, `ql_fat_dirread`, `ql_fat_fopen`, `ql_fat_device_type_switch`, `ql_set_download_para`, `ql_fota_init`, `ql_fota_image_verify`, `ql_updater_fota_param`, `ql_fota_set_public_key`, `ql_norflash_do_read`, `ql_norflash_do_write`, `ql_norflash_do_erase`, `ql_norflash_do_erase_4k`, `quectel_nv_fat_file_is_exist`, `quectel_nv_fat_read_file`, `quectel_nv_fat_write_file`, `quectel_nv_fat_delete_file`
* 导出表中**没有 LittleFS (LFS)**：持久化用 FAT / norflash / NV 文件接口；本仓库尚未封装这些 FFI。

### 3.4 RTOS（ThreadX/OSA 封装，41）

`ql_rtos_task_create`, `ql_rtos_task_delete`, `ql_rtos_task_yield`, `ql_rtos_task_get_current_ref`, `ql_rtos_task_change_priority`, `ql_rtos_task_get_priority`, `ql_rtos_task_sleep_ms`, `ql_rtos_task_sleep_s`, `ql_rtos_semaphore_create`, `ql_rtos_semaphore_wait`, `ql_rtos_semaphore_release`, `ql_rtos_semaphore_get_cnt`, `ql_rtos_semaphore_delete`, `ql_rtos_mutex_create`, `ql_rtos_mutex_lock`, `ql_rtos_mutex_try_lock`, `ql_rtos_mutex_unlock`, `ql_rtos_mutex_delete`, `ql_rtos_queue_create`, `ql_rtos_queue_wait`, `ql_rtos_queue_release`, `ql_rtos_queue_get_cnt`, `ql_rtos_queue_delete`, `ql_rtos_get_free_heap_size`, `ql_rtos_get_systicks`, `ql_rtos_flag_create`, `ql_rtos_flag_wait`, `ql_rtos_flag_release`, `ql_rtos_flag_delete`, `ql_rtos_task_suspend`, `ql_rtos_task_resume`, `ql_rtos_task_set_name`, `ql_rtos_task_get_stack_ptr`, `ql_rtos_disable_interrupts`, `ql_rtos_restore_interrupts`, `ql_rtos_task_set_context`, `ql_rtos_task_get_context`, `ql_rtos_timer_create`, `ql_rtos_timer_start`, `ql_rtos_timer_stop`, `ql_rtos_timer_delete`
本仓库已验证并封装的：`task_create/sleep_ms`、`semaphore_create/wait/release/delete`、`get_systicks`
（`crates/ec200a-sys/src/ffi.rs`；语义/返回码见 `docs/abi/boot_abi.md` §6.1）。

[核] #23 `ql_rtos_get_free_heap_size` 通过低地址跳板 `0x1211` 读取 OSLO 共享池的计数差，池不可用时也可返回 0。当前线程栈与主池峰值可用 [`os_diag`](oslo_capabilities.md#runtime-diagnostics) 采样。

### 3.5 低功耗 / 电源（17）

`ql_sleep_flags_create`, `ql_sleep_flags_set`, `ql_sleep_flags_group_delete`, `ql_autosleep_enable`, `ql_power_down`, `ql_power_reset`, `ql_get_powerup_reason`, `ql_get_powerdown_reason`, `ql_get_battery_vol`, `ql_autosleep_enable_safty`, `ql_set_AXI_in_idle`, `ql_get_pwrkey_status`, `ql_pwrkey_register_irq`, `ql_pwrkey_unregister_irq`, `ql_machine_wdt_init`, `ql_machine_wdt_feed`, `ql_machine_wdt_stop`

### 3.6 系统 / 信息 / 其它（32）

`ql_get_report_process`, `ql_rtc_set_time`, `ql_rtc_get_time`, `ql_rtc_get_ticks`, `ql_rtc_get_ticks_uint64`, `ql_tzset`, `ql_tzget`, `ql_atcmd_send_sync`, `ql_atcmd_get_para_value_str`, `ql_dev_get_imei`, `ql_dev_get_firmware_version`, `ql_dev_get_model`, `ql_dev_get_sn`, `ql_dev_get_hw_version`, `ql_dev_get_modem_fun`, `ql_dev_get_product_id`, `ql_dev_set_modem_fun`, `ql_dev_get_usb_product`, `ql_get_soc_errno`, `ql_usb_get_connect_state`, `ql_usbdect_register_cb`, `ql_usbdect_unregister_cb`, `ql_set_volume`, `ql_get_volume`, `_ql_os_log_print`, `_ql_fs_log_print`, `_ql_app_log_print`, `ql_log_mask_set`, `_ql_assert`, `ql_debug_log_enable`, `ql_debug_log_disable`, `ql_securedata_read`

内存/libc（6）：`malloc`, `free`, `calloc`, `realloc`, `debug_printf_lock`, `debug_printf_unlock`。`malloc/calloc/free` 是 OSLO 堆；APP 自己的堆见 `docs/abi/memory_map.md` §3.2。

### 3.7 未分类（0；0 表示全部已归类）

（无）

## 4. 与本仓库实现的关系

* `crates/ec200a-sys/src/addr.rs`：只固化本仓库实际使用的绝对地址（`ffi.rs` 的 58 个 FFI stub 与 `0xD4014090`、
  `0x06B47AB8`）；新增导出前先查 `docs/abi/oslo_exports.csv` 并在 `docs/abi/ql_symbols.csv` / 归档核对签名。
* `crates/ec200a-sys/src/ffi.rs`：Thumb `movw/movt r12; bx r12` 桩（`cache_clean_invalidate` 为 ARM 直跳）。
* 动态解析（`resolver`）用于一次性/低频调用；热路径用静态 FFI。
