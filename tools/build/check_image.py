#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""check_image.py -- assembly / ABI / image checks for EC200A apps (all apps
share the generic core; each app adds its own assertions).

Generic (any app):
  * layout: APP header, raw length, `.data` empty, `.bss`/heap-region symbols
    (`__heap_start = ALIGN8(__bss_end)`, `__heap_end = 0x07470000`, all strictly
    below the OSLO data at 0x07480000)
  * APP header: `[entry0_stub|1, entry4_stub|1, entry8_stub|1, 0]`
  * Thumb stubs: entry stubs -> `entry0/4/8`; `rust_task_stub` -> `rust_main`;
    OSLO FFI stubs -> fixed BETA0905 addresses of `ec200a_sys::addr`
  * `entry0_body`: `.bss` clear + save `r0` (no calls, no retained-RAM writes)
  * `entry8_body`: base guard (0x06B51BBC / 0x06BF2F84 / 0x06ACB071), diagnostic
    block 0x07C7F100, task args (0x4000 / 100 / "rust_main" / stub|1), only
    call = `ql_rtos_task_create`, never touches `ql_power_reset`, returns
  * `enter_download`: magic store 0x07C7F048=0x444B4E4F -> dsb -> dmb -> cache
    flush -> dsb -> isb -> prompt -> ql_power_reset -> sleep loop (in order)
  * `ql_power_reset`: built-ins call ONLY from `enter_download` (no reset-on-failure
    anywhere else in the image)
  * `write_all`: calls only `ql_uart_write`
  * panic handler: `bkpt #0` + self-loop present in a panic routine, no OSLO calls
  * IRQ1: reject OS scheduling calls and indirect callbacks with IRQ masked
  * optional `--expect-bin`: LZMA-alone app.bin header/decompress == raw

Example-specific (`--example bringup` | `embassy_demo`):
  * bringup: `rust_main` gate read->1->dsb->open(3,115200,0), alive string,
    RX polling, BOOT compares, write_all + enter_download, no ql_power_reset.
  * embassy_demo: heap init (`LlffHeap` + `__heap_start/__heap_end` literals),
    `__pender` -> `ql_rtos_semaphore_release`, `embassy::run` -> semaphore_wait
    + next_expiration + now, timeout = max(delta, 5) ms / 0xFFFFFFFF sentinel;
    time driver `now_locked` reads `ql_rtos_get_systicks()` (5 ms ThreadX tick,
    32->64 wrap extension; `[0xD4014090]` is NOT used as the time base);
    heartbeat task -> Timer + `alloc::fmt::format` + alive/elapsed strings;
    command task polls port 3 (rx_len/read) and `dispatch` handles
    PING->PONG / MEM (heap stats) / BOOT->enter_download; no WFE/WFI spin.

Usage:
    python -B tools/build/check_image.py --example bringup --expect-bin dist/bringup/app.bin \
        --elf target/armv7r-none-eabi/release/bringup \
        --raw dist/bringup/bringup.raw.bin --report dist/bringup/check.txt
"""
import argparse
import hashlib
import lzma
import os
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

try:
    import capstone
except ImportError:  # pragma: no cover
    raise SystemExit('ERROR: python package "capstone" is required (pip install capstone)')

ROOT = Path(__file__).resolve().parents[2]

# ---- fixed facts (BETA0002 / BETA0905) ------------------------------------
BASE = 0x07330000
SAFE_RAM_LIMIT = 0x07470000     # heap_end; strictly below OSLO data @0x07480000
HANDOFF_R0 = 0x06B51BBC
RESOLVER_SLOT = 0x06BF2F84
RESOLVER_EXPECT = 0x06ACB071
DIAG_BASE = 0x07C7F100
DIAG_MAGIC = 0x44494147
GATE_ADDR = 0x06B32F54
DL_MAGIC_ADDR = 0x07C7F048
DL_MAGIC = 0x444B4E4F
HW_COUNTER = 0xD4014090
ALIVE = b'pure rust alive #'
PROMPT = b'DL magic set, reset to download\r\n'
TASK_NAME = b'rust_main\x00'

# name -> absolute target (Thumb |1 / ARM even); independent copy of ec200a_sys::addr
FFI = {
    'ql_rtos_task_create': 0x06A53E61,
    'ql_rtos_task_sleep_ms': 0x06A53EA7,
    'ql_rtos_semaphore_create': 0x06A53EB5,
    'ql_rtos_semaphore_wait': 0x06A53EB9,
    'ql_rtos_semaphore_release': 0x06A53EBD,
    'ql_rtos_semaphore_delete': 0x06A53EC5,
    'ql_rtos_task_delete': 0x06A53E85,
    'ql_rtos_task_get_current_ref': 0x06A53E8D,
    'ql_rtos_mutex_create': 0x06A53EC9,
    'ql_rtos_mutex_lock': 0x06A53ECD,
    'ql_rtos_mutex_try_lock': 0x06A53ED1,
    'ql_rtos_mutex_unlock': 0x06A53ED5,
    'ql_rtos_mutex_delete': 0x06A53ED9,
    'ql_rtos_queue_create': 0x06A53EDD,
    'ql_rtos_queue_wait': 0x06A53EE1,
    'ql_rtos_queue_release': 0x06A53EE5,
    'ql_rtos_queue_get_cnt': 0x06A53EE9,
    'ql_rtos_queue_delete': 0x06A53EED,
    'ql_rtos_flag_create': 0x06A53F1B,
    'ql_rtos_flag_wait': 0x06A53F1F,
    'ql_rtos_flag_release': 0x06A53F2F,
    'ql_rtos_flag_delete': 0x06A53F43,
    'ql_rtos_get_systicks': 0x06A53F15,
    'ql_power_reset': 0x06AB64A3,
    'ql_power_down': 0x06AB6451,
    'ql_dev_get_modem_fun': 0x06AC9F81,
    'ql_dev_set_modem_fun': 0x06AC9FE1,
    'ql_uart_open': 0x06A54BE5,
    'ql_uart_write': 0x06A55293,
    'ql_uart_read': 0x06A5552B,
    'ql_uart_get_rx_data_len': 0x06A55639,
    'ql_gpio_init': 0x06A53F89,
    'ql_gpio_deinit': 0x06A5407B,
    'ql_gpio_set_level': 0x06A5409F,
    'ql_gpio_get_level': 0x06A540D7,
    'ql_gpio_set_direction': 0x06A540FB,
    'ql_gpio_get_direction': 0x06A5412D,
    'ql_gpio_set_pull': 0x06A54151,
    'ql_gpio_get_pull': 0x06A54183,
    'ql_eint_register': 0x06A541A9,
    'ql_eint_unregister': 0x06A5435D,
    'ql_eint_enable': 0x06A545F5,
    'ql_eint_disable': 0x06A54625,
    'ql_eint_enable_wakeup': 0x06A5465B,
    'ql_eint_disable_wakeup': 0x06A5468B,
    'ql_check_pin_net_mode': 0x06A546B9,
    'ql_uart_close': 0x06A54D85,
    'ql_uart_register_cb': 0x06A54E0F,
    'ql_uart_set_dcbconfig': 0x06A54E73,
    'ql_uart_get_dcbconfig': 0x06A54F1D,
    'ql_spi_init': 0x06AD9E75,
    'ql_spi_write': 0x06AD9EAD,
    'ql_spi_read': 0x06AD9F07,
    'ql_spi_write_read': 0x06AD9F67,
    'ql_i2c_init': 0x06AD953B,
    'ql_i2c_write_ext': 0x06AD999D,
    'ql_i2c_read_ext_delay': 0x06AD9A71,
    'ql_fota_image_verify': 0x06AD9C69,
    'ql_updater_fota_param': 0x06AD9C6D,
    'ql_fopen': 0x06AD9BE1,
    'ql_fclose': 0x06AD9BE5,
    'ql_fread': 0x06AD9BE9,
    'ql_fwrite': 0x06AD9BED,
    'ql_fseek': 0x06AD9BF1,
    'ql_remove': 0x06AD9BF5,
    'ql_rename': 0x06AD9BF9,
    'ql_stat': 0x06AD9BFD,
    'ql_autosleep_enable_safty': 0x06AB6441,
    'ql_sleep_flags_create': 0x06AB634D,
    'ql_sleep_flags_set': 0x06AB63A3,
    'ql_sleep_flags_group_delete': 0x06AB63E3,
    'ql_usb_get_connect_state': 0x06ADA971,
    'ql_usbdect_register_cb': 0x06ADA975,
    'ql_usbdect_unregister_cb': 0x06ADA979,
    'ql_sim_get_card_status': 0x06A56209,
    'ql_nw_get_reg_status': 0x06AB1FAB,
    'ql_nw_wait_register': 0x06AB3537,
    'ql_nw_get_apn': 0x06AB3961,
    'ql_nw_set_apn': 0x06AB3899,
    'ql_start_data_call': 0x06AB59A5,
    'ql_stop_data_call': 0x06AB5E5F,
    'ql_get_data_call_info': 0x06AB587F,
    'ql_set_auto_connect': 0x06AB5FBD,
    'ql_get_lwip_dns': 0x06AB603D,
    'ql_get_soc_errno': 0x06AD9C51,
    'lwip_socket': 0x065FD885,
    'lwip_bind': 0x065FBBBB,
    'lwip_connect': 0x065FC0C3,
    'lwip_send': 0x065FD6AF,
    'lwip_sendto': 0x065FD359,
    'lwip_recv': 0x065FCF67,
    'lwip_recvfrom': 0x065FC6B5,
    'lwip_close': 0x065FBEEB,
    'lwip_select': 0x065FDF5D,
    'lwip_fcntl': 0x06600893,
    'lwip_ioctl': 0x065FF7E3,
    'lwip_setsockopt': 0x06600345,
    'lwip_getsockopt': 0x065FF2E7,
    'lwip_getaddrinfo': 0x0664F901,
    'lwip_getaddrinfo_with_pcid': 0x0664F911,
    'lwip_freeaddrinfo': 0x0664EF2F,
    'lwip_getTcpState': 0x06600979,
    'netif_get_default_nw': 0x06ACB0A7,
    'ql_rtos_get_free_heap_size': 0x06A53F11,
    'ql_rtc_set_time': 0x06AB6787,
    'ql_rtc_get_time': 0x06AB6775,
    'ql_machine_wdt_init': 0x06ADA2F7,
    'ql_machine_wdt_feed': 0x06ADA365,
    'ql_machine_wdt_stop': 0x06ADA391,
    'ql_dev_get_imei': 0x06AC9EA5,
    'ql_dev_get_firmware_version': 0x06AC9EEB,
    'ql_dev_get_model': 0x06AC9F0D,
    'ql_dev_get_sn': 0x06AC9F35,
    'ql_sim_get_imsi': 0x06A562C7,
    'ql_sim_get_iccid': 0x06A56313,
    'ql_nw_get_signal_strength': 0x06AB2151,
    'ql_get_powerup_reason': 0x06AB64ED,
    'ql_get_powerdown_reason': 0x06AB655F,
    'ql_get_battery_vol': 0x06AB659D,
    'ql_get_pwrkey_status': 0x06AB623F,
    'ql_atcmd_send_sync': 0x06AB14A7,
    'ql_atcmd_get_para_value_str': 0x06AB1261,
    'ql_nw_get_nitz_time_info': 0x06AB1F07,
    'ql_nw_get_operator_name': 0x06AB1F41,
    'ql_nw_get_cell_info': 0x06AB217F,
    'ql_nw_get_csq': 0x06AB1E37,
    'ql_wan_start': 0x06AB5875,
    'ql_sim_add_event_handler': 0x06A56BB9,
    'ql_nw_add_event_handler': 0x06AB352D,
    'ql_set_sms_msg_mode': 0x06AB7AE9,
    'ql_sms_send_pdu_msg': 0x06AB82C3,
    'ql_sms_delete_msg': 0x06AB86AB,
    'ql_get_sms_center_address': 0x06AB8215,
    'ql_search_sms_pdu_message': 0x06AB8E5D,
    'ql_sms_add_event_handler': 0x06AB99EF,
    'ql_get_sms_msg_mode': 0x06AB7B33,
    'ql_get_sms_save_location_and_nums': 0x06AB8907,
    'ql_sms_get_msg_status': 0x06AB9083,
    'quectel_nv_fat_file_is_exist': 0x06A62079,
    'quectel_nv_fat_read_file': 0x06A622E3,
    'quectel_nv_fat_write_file': 0x06A6208B,
    'quectel_nv_fat_delete_file': 0x06A628CF,
    'lwip_accept': 0x065FB663,
    'lwip_listen': 0x065FC4C7,
    'lwip_shutdown': 0x065FE623,
    'lwip_getsockname': 0x065FE985,
    'ql_rtc_get_ticks': 0x06AB6799,
    'ql_pwm_enable': 0x06ADA041,
    'ql_pwm_disable': 0x06ADA0B1,
    'ql_pwm_config_plus_ex': 0x06ADA1DF,
    'ql_adc_init': 0x06AD9D21,
    'ql_adc_read': 0x06AD9DCB,
    'ql_adc_deinit': 0x06AD9D3B,
    'mbedtls_x509_crt_free': 0x06AC7F81,
    'mbedtls_ssl_free': 0x06A7AAF1,
    'mbedtls_ssl_config_free': 0x06A7AC9B,
    'mbedtls_ctr_drbg_free': 0x06AC2685,
    'mbedtls_entropy_free': 0x06AC27F5,
    'mbedtls_ssl_init': 0x06A79B67,
    'mbedtls_ssl_config_init': 0x06A7ABB7,
    'mbedtls_ctr_drbg_init': 0x06AC238D,
    'mbedtls_x509_crt_init': 0x06AC832D,
    'mbedtls_entropy_init': 0x06AC27B3,
    'mbedtls_ctr_drbg_seed': 0x06AC266D,
    'mbedtls_x509_crt_parse': 0x06AC83C3,
    'mbedtls_ssl_config_defaults': 0x06A7ABBD,
    'mbedtls_ssl_conf_authmode': 0x06A79D75,
    'mbedtls_ssl_conf_rng': 0x06A79D87,
    'mbedtls_ssl_conf_ca_chain': 0x06A79E39,
    'mbedtls_ssl_setup': 0x06A79BA9,
    'mbedtls_ssl_set_hostname': 0x06A79F45,
    'mbedtls_ssl_set_bio': 0x06A79D9F,
    'mbedtls_ssl_handshake': 0x06A7A125,
    'mbedtls_ssl_get_verify_result': 0x06A7A047,
    'mbedtls_ssl_close_notify': 0x06A7A8DF,
    'mbedtls_ssl_write': 0x06A7A847,
    'mbedtls_ssl_read': 0x06A7A2EF,
    'mbedtls_entropy_func': 0x06AC290F,
    'mbedtls_ctr_drbg_random': 0x06AC2773,
    'mbedtls_ssl_conf_max_version': 0x06A79FEB,
    'mbedtls_ssl_conf_min_version': 0x06A79FF3,
    'mbedtls_x509_crt_parse_der': 0x06AC8335,
    'cache_clean_invalidate': 0x0694763C,
}

LDR_PC = re.compile(r'^(\w+),\s*\[pc(?:,\s*#(-?0x[0-9a-f]+|-?\d+))?\]')
IMM2 = re.compile(r'^(\w+),\s*#(0x[0-9a-f]+|-?\d+)$')


class Insn:
    __slots__ = ('addr', 'mnem', 'op')

    def __init__(self, addr, mnem, op):
        self.addr = addr
        self.mnem = mnem
        self.op = op

    def __repr__(self):
        return '%#x: %s %s' % (self.addr, self.mnem, self.op)


def find_tool(env, names):
    v = os.environ.get(env)
    if v and os.path.exists(v):
        return v
    for n in names:
        p = shutil.which(n)
        if p:
            return p
    return None


def sha256(b):
    return hashlib.sha256(b).hexdigest()


class Checker:
    def __init__(self, report_path=None):
        self.lines = []
        self.results = []
        self.report_path = report_path

    def emit(self, s=''):
        print(s)
        self.lines.append(s)

    def check(self, ok, name, detail=''):
        self.results.append(bool(ok))
        self.emit('[%s] %s%s' % ('PASS' if ok else 'FAIL', name, (' -- ' + detail) if detail else ''))
        return bool(ok)

    def finish(self):
        passed = sum(1 for r in self.results if r)
        failed = len(self.results) - passed
        self.emit('')
        self.emit('=' * 96)
        self.emit('RESULT: %s (%d checks failed, %d passed)' % ('ALL PASS' if failed == 0 else 'FAIL', failed, passed))
        self.emit('=' * 96)
        if self.report_path:
            Path(self.report_path).write_text('\n'.join(self.lines) + '\n', encoding='utf-8')
        sys.exit(0 if failed == 0 else 1)


def load_symbols(nm, elf):
    r = subprocess.run([nm, '-S', '-n', str(elf)], capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit('ERROR: nm failed: %s' % r.stderr.strip())
    syms = {}
    for line in r.stdout.splitlines():
        p = line.split()
        if len(p) == 4:
            syms[p[3]] = (int(p[0], 16), int(p[1], 16), p[2])
        elif len(p) == 3:
            syms[p[2]] = (int(p[0], 16), 0, p[1])
    return syms


class Image:
    def __init__(self, raw, syms):
        self.raw = raw
        self.syms = syms

    def addr(self, name):
        return self.syms[name][0]

    def size(self, name):
        return self.syms[name][1]

    def find(self, *subs, kind=None):
        """First symbol whose name contains all substrings (any type by default)."""
        for n, (a, s, t) in self.syms.items():
            if (kind is None or t in kind) and all(x in n for x in subs):
                return n
        return None

    def find_code(self, *subs):
        """First real function symbol (t/T) whose name contains all substrings.

        `find()` also matches ARM long-branch thunks named after the callee
        (`__ARMv7ABSLongThunk_<callee>`) and drop glue/inner closure helpers
        whose mangled names embed the same substring; skip those."""
        for n, (a, s, t) in self.syms.items():
            if t not in 'tT' or not all(x in n for x in subs):
                continue
            if 'Thunk' in n or 'drop_glue' in n or 'write_in_place' in n or 'TaskStorage' in n:
                continue
            return n
        return None

    def find_addr(self, *subs):
        n = self.find(*subs)
        return self.addr(n) if n else None

    def u32(self, addr):
        off = addr - BASE
        if off < 0 or off + 4 > len(self.raw):
            raise ValueError('address %#x outside raw image' % addr)
        return struct.unpack_from('<I', self.raw, off)[0]

    def bytes_at(self, addr, n):
        off = addr - BASE
        return self.raw[off:off + n]

    def disasm(self, name, thumb=False, limit=None):
        if isinstance(name, str):
            a = self.addr(name)
            s = self.syms[name][1]
        else:
            a = name
            s = 0
            for (aa, ss, tt) in self.syms.values():
                if aa == a and tt in 'tT' and ss:
                    s = ss
                    break
        if s == 0:
            s = 0x100
        cs = capstone.Cs(capstone.CS_ARCH_ARM, capstone.CS_MODE_THUMB if thumb else capstone.CS_MODE_ARM)
        # Inline literal pools / jump tables inside a function body make a linear
        # sweep stop early (e.g. `dispatch` decodes only 208 of 6440 bytes), which
        # would report live callees as unreachable.  `skipdata` steps over the data
        # as `.byte`/`.word`; ARM is fixed 4-byte aligned so it cannot desynchronise
        # (Thumb has no such guarantee, so it stays off there).
        cs.skipdata = not thumb
        out = []
        for i in cs.disasm(self.bytes_at(a, s), a):
            if i.id == 0:  # emitted data (skipdata pseudo-instruction)
                continue
            out.append(Insn(i.address, i.mnemonic, i.op_str))
            if limit and len(out) >= limit:
                break
        return out

    def text_disasm(self):
        """Disassemble all text symbols (t/T) -> list of (name, insns)."""
        out = []
        for n, (a, s, t) in self.syms.items():
            if t in 'tT' and s > 0:
                out.append((n, self.disasm(n)))
        return out

    # ---- instruction helpers ------------------------------------------------
    def ldr_literals(self, insns):
        out = []
        for idx, i in enumerate(insns):
            if i.mnem.startswith('ldr') and '[pc' in i.op:
                m = LDR_PC.match(i.op)
                if m:
                    t = i.addr + 8 + (int(m.group(2), 0) if m.group(2) else 0)
                    out.append((idx, i, m.group(1), t, self.u32(t)))
        return out

    @staticmethod
    def ldr_values(insns):
        return [v for (_, _, _, _, v) in insns]

    @staticmethod
    def calls(insns):
        out = []
        for idx, i in enumerate(insns):
            if i.mnem in ('bl', 'blx') and i.op.startswith('#'):
                out.append((idx, i, int(i.op[1:], 16)))
        return out

    @staticmethod
    def branches(insns):
        out = []
        for idx, i in enumerate(insns):
            if i.mnem in ('b', 'b.w') and i.op.startswith('#'):
                out.append((idx, i, int(i.op[1:], 16)))
        return out

    @staticmethod
    def call_targets(insns):
        return set(t for (_, _, t) in Image.calls(insns))

    @staticmethod
    def movw_movt(insns):
        out = []
        pend = {}
        for idx, i in enumerate(insns):
            if i.mnem in ('movw', 'movt'):
                m = IMM2.match(i.op)
                if not m:
                    continue
                reg, v = m.group(1), int(m.group(2), 0)
                if i.mnem == 'movw':
                    pend[reg] = (idx, v & 0xffff)
                elif reg in pend:
                    pidx, lo = pend.pop(reg)
                    out.append((pidx, reg, (v << 16) | lo))
        return out

    @staticmethod
    def mov_imms(insns):
        out = []
        for idx, i in enumerate(insns):
            if i.mnem == 'mov':
                m = IMM2.match(i.op)
                if m:
                    out.append((idx, m.group(1), int(m.group(2), 0)))
        return out

    @staticmethod
    def cmp_imms(insns):
        out = []
        for idx, i in enumerate(insns):
            if i.mnem.startswith('cmp') and '#' in i.op:
                m = re.match(r'^(\w+),\s*#(0x[0-9a-f]+|\d+)$', i.op)
                if m:
                    out.append((idx, m.group(1), int(m.group(2), 0)))
        return out

    @staticmethod
    def stores(insns):
        out = []
        for idx, i in enumerate(insns):
            if i.mnem in ('str', 'strb', 'strh'):
                parts = i.op.split(',', 1)
                if len(parts) != 2:
                    continue
                src = parts[0].strip()
                m = re.match(r'^\[(\w+)\](?:,\s*#(-?0x[0-9a-f]+|-?\d+))?$', parts[1].strip()) or \
                    re.match(r'^\[(\w+)(?:,\s*#(-?0x[0-9a-f]+|-?\d+))?\]$', parts[1].strip())
                if m:
                    out.append((idx, i.mnem, src, m.group(1), int(m.group(2), 0) if m.group(2) else 0))
        return out


# ===========================================================================
# Generic checks (all apps)
# ===========================================================================

def outlined_prompt(img, body, start, reg, uart):
    """External fat LTO may outline the checked &PROMPT[sent..] slice.

    Match the complete prefix up to the UART call and the exact ARM success
    path of the slice helper. Caller already checked the literal and UART stub.
    """
    distance = uart - start
    if reg != 'r5' or distance not in (13, 15):
        return False
    ins = body[start:uart + 1]
    if any(i.addr != ins[0].addr + k * 4 for k, i in enumerate(ins)):
        return False
    # r4 = offset, r5 = prompt. A retained bounds-check location adds two
    # instructions and pushes the attempt counter from r6 to r7. Require the
    # exact loop, argument moves and branch destination for each form.
    if distance == 15:
        if ins[2].mnem != 'ldr' or not ins[2].op.startswith('r6, [pc'):
            return False
        expected = {1: 'r4, #0', 3: 'r7, #0', 5: 'r0, r4', 6: 'r1, r5',
                    7: 'r2, #0x21', 8: 'r3, r6'}
        loop = '010050e3 040000ba 044080e0 017087e2 200054e3 40005793 edffff3a f088bde8'
        branch = 4
    else:
        expected = {1: 'r4, #0', 2: 'r6, #0', 4: 'r0, r4', 5: 'r1, r5', 6: 'r2, #0x21'}
        loop = '010050e3 040000ba 044080e0 016086e2 200054e3 40005693 eeffff3a 708cbde8'
        branch = 3
    tail = ins[-1].addr + 4
    if ins[branch].mnem != 'b' or ins[branch].op != f'#{tail + 16:#x}':
        return False
    # Positive progress, advance r4, limit offset to 32 and jump to MOV r0,r4.
    if img.bytes_at(tail, 32) != bytes.fromhex(loop):
        return False
    expected.update({-6: 'r2, r0', -5: 'r3, r1', -4: 'r1, r2', -3: 'r0, #3', -2: 'r2, r3'})
    if any(ins[k].mnem != 'mov' or ins[k].op != op for k, op in expected.items()):
        return False
    helper = ins[-7]
    if helper.mnem != 'bl' or not helper.op.startswith('#'):
        return False
    # cmp len,off / addhs ptr,base,off / subhs len,len,off / movhs / bxhs lr
    addr = int(helper.op[1:], 0)
    return (any(a == addr and 'RangeFrom' in name and 'SliceIndex' in name
                for name, (a, _, kind) in img.syms.items() if kind in 'tT')
            and img.bytes_at(addr, 20) == bytes.fromhex(
                '000052e1 00308120 00104220 0300a021 1eff2f21'))


def generic_checks(img, ck, expect_bin, external=False):
    raw = img.raw
    # ---- layout -----------------------------------------------------------
    ck.emit('--- 0. image layout + heap region ---')
    hs = img.addr('__header_start')
    he = img.addr('__header_end')
    bs = img.addr('__bss_start')
    be = img.addr('__bss_end')
    ds = img.addr('__data_start')
    de = img.addr('__data_end')
    heap_start = img.addr('__heap_start')
    heap_end = img.addr('__heap_end')
    ck.check(hs == BASE and he == BASE + 0x10, 'L1 .header @ %#x..%#x (16 B)' % (hs, he), 'start=%#x end=%#x' % (hs, he))
    # link.ld sets `.bss : { __bss_start = .; ... }` right after `.data`, with
    # `. = ALIGN(8)` first (the link-time ASSERT keeps .data empty).  So
    # __bss_start == ALIGN8(__data_end): equal when __data_end is already 8-byte
    # aligned (typical), +4 B alignment gap when it is not (e.g. net_demo).
    # `raw` = objcopy -O binary = [_header_start, __bss_start).
    # `.bss : { . = ALIGN(8); __bss_start = .; ... }` only advances when
    # __data_end is not already 8-byte aligned (bringup: 0x73309e4 -> 0x73309e4
    # because __data_start/__data_end sit before the STT_SECTION `.data` symbol
    # that drives the ALIGN; net_demo: 0x73337024 -> 0x73337028).  Accept both.
    bs_exp = [de, (de + 7) & ~7]
    ck.check(len(raw) == de - BASE and bs in bs_exp,
             'L2 raw 长度 == __data_end - 0x07330000（文件仅含 header/text/rodata）；.bss 起始 == ALIGN8(__data_end)',
             'raw=%d, data_end-BASE=%d, bss_start=%#x expect=%s' % (len(raw), de - BASE, bs, ['%#x' % v for v in bs_exp]))
    ck.check(bs >= de and de == ds and be <= SAFE_RAM_LIMIT, 'L3 .data 为空、.bss 紧跟其后且 <= 0x07470000',
             'data=%#x..%#x bss=%#x..%#x' % (ds, de, bs, be))
    ck.check(heap_end == SAFE_RAM_LIMIT and heap_end < 0x07480000 and heap_start == (be + 7) & ~7 and heap_start < heap_end,
             'L4 heap 区 [__heap_start, __heap_end) = [%#x, %#x)，8B 对齐、严格低于 0x07480000（OSLO 数据）' % (heap_start, heap_end),
             'heap_start=%#x bss_end=%#x heap_end=%#x size=%d' % (heap_start, be, heap_end, heap_end - heap_start))
    ck.check(heap_end - heap_start >= 0x10000, 'L5 heap 大小 >= 64 KiB', '%d bytes' % (heap_end - heap_start))
    oslo_r0 = img.find_addr('ec200a_rt', 'OSLO_R0')
    task_h = img.find_addr('ec200a_rt', 'TASK_HANDLE')
    task_name = img.find_addr('ec200a_rt', 'TASK_NAME')
    ok_sym = None not in (oslo_r0, task_h, task_name)
    ck.check(ok_sym and bs <= task_h < be and bs <= oslo_r0 < be and BASE <= task_name < be,
             'L6 TASK_HANDLE/OSLO_R0 位于 .bss，TASK_NAME 位于低地址只读区（常量名）',
             'TASK_HANDLE=%s OSLO_R0=%s TASK_NAME=%s bss=%#x..%#x' % (
                 ('%#x' % task_h) if task_h else '?', ('%#x' % oslo_r0) if oslo_r0 else '?',
                 ('%#x' % task_name) if task_name else '?', bs, be))

    # ---- header + Thumb entry stubs ----------------------------------------
    ck.emit('')
    ck.emit('--- 1. APP header + Thumb entry stubs ---')
    words = struct.unpack_from('<4I', raw, 0)
    stubs = [('entry0_stub', 'entry0'), ('entry4_stub', 'entry4'), ('entry8_stub', 'entry8'), ('rust_task_stub', 'rust_main')]
    exp = [img.addr(s) | 1 for s, _ in stubs]
    ck.check(list(words[:3]) == exp[:3] and words[3] == 0,
             'H1 [app+0..+0xC] = [entry0_stub|1, entry4_stub|1, entry8_stub|1, 0]',
             'raw=%s' % ', '.join('%#x' % w for w in words))
    ok = True
    det = []
    for stub, fn in stubs:
        ins = img.disasm(stub, thumb=True, limit=3)
        mv = img.movw_movt(ins)
        bx = [i for i in ins if i.mnem == 'bx']
        target = None
        for _, reg, v in mv:
            if reg in ('r12', 'ip'):
                target = v
        good = len(ins) == 3 and target == img.addr(fn) and len(bx) == 1 and bx[0].op in ('ip', 'r12')
        ok = ok and good
        det.append('%s->%s(%s)' % (stub, fn, 'ok' if good else 'BAD'))
    ck.check(ok, 'S1 4 个 Thumb 入口 stub: movw/movt r12,#<fn>; bx r12（entry0/4/8、rust_main）', ' '.join(det))

    # ---- OSLO FFI stubs ------------------------------------------------------
    ck.emit('')
    ck.emit('--- 2. OSLO FFI stubs -> fixed BETA0905 addresses ---')
    ok = True
    det = []
    absent = []
    for name, want in FFI.items():
        if name not in img.syms:
            # link-time dead-code elimination drops unreferenced stubs; apps only
            # carry the subset they (transitively) call.
            absent.append(name)
            continue
        ins = img.disasm(name, thumb=(name != 'cache_clean_invalidate'), limit=3)
        got = None
        if name == 'cache_clean_invalidate':
            lits = img.ldr_literals(ins)
            bx = [i for i in ins if i.mnem == 'bx']
            if lits and bx and bx[0].op in ('ip', 'r12'):
                got = lits[0][4]
        else:
            for _, reg, v in img.movw_movt(ins):
                if reg in ('r12', 'ip'):
                    got = v
        good = got == want
        ok = ok and good
        det.append('%s=%s' % (name, ('%#x' % got) if got is not None else '?'))
    ck.check(ok, 'S2 %d 个 FFI stub 目标 == 预期 OSLO 地址（Thumb movw/movt，cache 为 ARM ldr literal；'
             '链接期未被引用的 stub 被裁剪，此处只核对镜像内存在的 %d 个）' % (len(FFI), len(FFI) - len(absent)),
             'absent=%d [%s]; %s' % (len(absent), ','.join(absent[:4]), '; '.join(det)))

    # ---- ARM entry shims -----------------------------------------------------
    ck.emit('')
    ck.emit('--- 3. ARM entry shims ---')
    ok = True
    det = []
    for fn, body in (('entry0', 'entry0_body'), ('entry4', 'entry4_body'), ('entry8', 'entry8_body')):
        ins = img.disasm(fn)
        mn = [i.mnem for i in ins]
        cl = img.calls(ins)
        good = mn[:1] == ['push'] and mn[-1] == 'bx' and len(cl) == 1 and cl[0][2] == img.addr(body)
        ok = ok and good
        det.append('%s: %s' % (fn, 'ok' if good else 'BAD'))
    ck.check(ok, 'S3 entry0/4/8: push {r4,lr}; bl <body>; pop {r4,lr}; bx lr', ' '.join(det))

    # ---- entry0_body ---------------------------------------------------------
    ck.emit('')
    ck.emit('--- 4. [app+0] payload: .bss clear + save r0 (no calls, no retained RAM) ---')
    ins = img.disasm('entry0_body')
    lits = img.ldr_literals(ins)
    lit_vals = [v for (_, _, _, _, v) in lits]
    calls = img.calls(ins)
    sts = img.stores(ins)
    has_strb = any(s[1] == 'strb' for s in sts)
    # register-tracked store addresses: r0 must land exactly on OSLO_R0
    regv = {}
    r0_to_oslo = False
    for i in ins:
        if i.mnem.startswith('ldr') and '[pc' in i.op:
            m = LDR_PC.match(i.op)
            if m:
                t = i.addr + 8 + (int(m.group(2), 0) if m.group(2) else 0)
                regv[m.group(1)] = img.u32(t)
        elif i.mnem in ('add', 'adds', 'sub', 'subs'):
            m = re.match(r'^(\w+),\s*(\w+),\s*#(0x[0-9a-f]+|\d+)$', i.op)
            if m and m.group(2) in regv:
                v = int(m.group(3), 0)
                regv[m.group(1)] = regv[m.group(2)] + (v if i.mnem.startswith('add') else -v)
        elif i.mnem == 'mov':
            m = IMM2.match(i.op)
            if m:
                regv[m.group(1)] = int(m.group(2), 0)
        if i.mnem in ('str', 'strb', 'strh'):
            m = re.match(r'^(\w+),\s*\[(\w+)(?:,\s*#(-?0x[0-9a-f]+|-?\d+))?\]$', i.op)
            if m and m.group(1) == 'r0' and m.group(2) in regv:
                off = int(m.group(3), 0) if m.group(3) else 0
                if regv[m.group(2)] + off == oslo_r0:
                    r0_to_oslo = True
    in_bss = all(bs <= v <= be for v in lit_vals)
    no_diag = all(not (0x07C7F000 <= v <= 0x07C7FFFF) for v in lit_vals)
    ck.check(not calls and has_strb and in_bss and no_diag and be in lit_vals and bs in lit_vals,
             'E0 entry0_body: 仅 .bss 范围字面量、strb 逐字节清零、无调用、不触碰保留 RAM',
             'calls=%d strb=%s lits=%s' % (len(calls), has_strb, ', '.join('%#x' % v for v in lit_vals)))
    ck.check(r0_to_oslo, 'E1 entry0_body 把 r0 存入 OSLO_R0 (%#x)' % (oslo_r0 or 0), 'tracked_store_to_oslo=%s' % r0_to_oslo)

    # ---- entry8_body ---------------------------------------------------------
    ck.emit('')
    ck.emit('--- 5. [app+8] payload: base guard + task creation (never resets) ---')
    ins = img.disasm('entry8_body')
    lits = img.ldr_literals(ins)
    lit_vals = [v for (_, _, _, _, v) in lits]
    calls = img.calls(ins)
    call_targets = sorted(set(t for (_, _, t) in calls))
    create_addr = img.addr('ql_rtos_task_create')
    reset_addr = img.addr('ql_power_reset')
    guard_ok = all(v in lit_vals for v in (HANDOFF_R0, RESOLVER_SLOT, RESOLVER_EXPECT))
    ck.check(guard_ok, 'E8a entry8_body 防呆字面量: r0==%#x 且 [%#x]==%#x' % (HANDOFF_R0, RESOLVER_SLOT, RESOLVER_EXPECT),
             'missing=%s' % ['%#x' % v for v in (HANDOFF_R0, RESOLVER_SLOT, RESOLVER_EXPECT) if v not in lit_vals])
    diag_ok = DIAG_BASE in lit_vals and DIAG_MAGIC in lit_vals
    ck.check(diag_ok, 'E8b entry8_body 记录保留区 0x07C7F100 (magic %#x)' % DIAG_MAGIC,
             'diag=%s magic=%s' % (DIAG_BASE in lit_vals, DIAG_MAGIC in lit_vals))
    stack_ok = any(i.mnem == 'mov' and i.op == 'r1, #0x4000' for i in ins)
    prio_ok = any(i.mnem == 'mov' and i.op == 'r2, #0x64' for i in ins)
    name_ok = task_name in lit_vals
    ck.check(stack_ok and prio_ok and name_ok,
             'E8c 建任务参数: stack=0x4000 (r1)、prio=100 (r2)、name="rust_main"（@%s）' % (('%#x' % task_name) if task_name else '?'),
             'stack=%s prio=%s name_lit=%s' % (stack_ok, prio_ok, name_ok))
    ck.check(call_targets == [create_addr], 'E8d entry8_body 唯一调用 == ql_rtos_task_create stub (%#x)' % create_addr,
             'calls=%s' % ['%#x' % t for t in call_targets])
    ck.check(reset_addr not in call_targets and reset_addr not in lit_vals,
             'E8e entry8_body 不引用 ql_power_reset（失败不复位，OSLO/AT 存活）', 'reset_stub=%#x' % reset_addr)
    ck.check(any(i.mnem == 'bx' and i.op == 'lr' for i in ins), 'E8f entry8_body 正常返回 (bx lr)',
             'tail=%s' % [str(i) for i in ins[-3:]])

    # ---- enter_download (shared by all apps) ---------------------------------
    ck.emit('')
    ck.emit('--- 6. enter_download: magic -> dsb -> dmb -> cache flush -> dsb -> isb -> prompt -> reset ---')
    ins = img.disasm('enter_download')
    lits = img.ldr_literals(ins)
    calls = img.calls(ins)
    call_targets = set(t for (_, _, t) in calls)
    sts = img.stores(ins)
    a_reg = b_reg = None
    for (_, i, r, t, v) in lits:
        if v == DL_MAGIC_ADDR:
            a_reg = r
        if v == DL_MAGIC:
            b_reg = r
    store_idx = None
    for (k, mn, src, base, off) in sts:
        if base == a_reg and src == b_reg:
            store_idx = k
    dsbs = [k for k, i in enumerate(ins) if i.mnem == 'dsb']
    dmbs = [k for k, i in enumerate(ins) if i.mnem == 'dmb']
    isbs = [k for k, i in enumerate(ins) if i.mnem == 'isb']
    cache_calls = [k for (k, i, t) in calls if t == img.addr('cache_clean_invalidate')]
    # Port3 also implements embedded_io::Write::write_all. Verify the
    # actual direct callee of enter_download, never the first substring hit.
    _wa_name = next((name for name, (addr, _, kind) in img.syms.items()
                     if kind in 'tT' and addr in call_targets and 'port3' in name
                     and 'write_all' in name and 'embedded_io' not in name), None)
    wa_body = img.disasm(_wa_name) if _wa_name else []
    wa_addr = img.addr(_wa_name) if _wa_name else None
    wa_calls = [k for (k, i, t) in calls if wa_addr and t == wa_addr]
    reset_calls = [k for (k, i, t) in calls if t == reset_addr]
    sleep_calls = [k for (k, i, t) in calls if t == img.addr('ql_rtos_task_sleep_ms')]
    prompt_addr = None
    for (_, i, r, t, v) in lits:
        if BASE <= v < SAFE_RAM_LIMIT and img.bytes_at(v, len(PROMPT)) == PROMPT:
            prompt_addr = v
    ck.check(store_idx is not None and a_reg is not None and b_reg is not None,
             'D1 写 magic: *(%#x) = %#x（store 在 dsb 之前）' % (DL_MAGIC_ADDR, DL_MAGIC),
             'a_reg=%s b_reg=%s store_idx=%s' % (a_reg, b_reg, store_idx))
    order_ok = (store_idx is not None and dsbs and dmbs and cache_calls and wa_calls and reset_calls and sleep_calls
                and store_idx < dsbs[0] < dmbs[0] < cache_calls[0]
                and [d for d in dsbs if d > cache_calls[0]][:1] and [s for s in isbs if s > cache_calls[0]][:1]
                and [d for d in dsbs if d > cache_calls[0]][0] < [s for s in isbs if s > cache_calls[0]][0] < wa_calls[0] < reset_calls[0] < sleep_calls[0])
    ck.check(order_ok, 'D2 顺序: store → dsb → dmb → cache_clean_invalidate → dsb → isb → write_all(prompt) → ql_power_reset → sleep 循环',
             'store@%s dsb@%s dmb@%s cache@%s wa@%s reset@%s sleep@%s' % (store_idx, dsbs, dmbs, cache_calls, wa_calls, reset_calls, sleep_calls))
    len_ok = any(i.mnem == 'mov' and i.op == 'r1, #0x21' for i in ins)
    if prompt_addr is None and wa_calls:
        # With one user of the raw writer, fat LTO specializes the slice.
        # Require the exact prompt literal, pointer + offset, 33 - offset,
        # port 3 and the actual UART stub, in that order in the callee.
        for start, _, reg, _, ptr in img.ldr_literals(wa_body):
            if not (BASE <= ptr < SAFE_RAM_LIMIT and img.bytes_at(ptr, len(PROMPT)) == PROMPT):
                continue
            for k, _, target in img.calls(wa_body):
                if target != img.addr('ql_uart_write') or k < start + 4:
                    continue
                add, size, port = wa_body[k - 3:k]
                offset = add.op.split(', ')[-1]
                if (add.mnem == 'add' and add.op == f'r1, {reg}, {offset}'
                        and size.mnem == 'rsb' and size.op == f'r2, {offset}, #0x21'
                        and port.mnem == 'mov' and port.op == 'r0, #3'):
                    prompt_addr, len_ok = ptr, True
                elif external and outlined_prompt(img, wa_body, start, reg, k):
                    prompt_addr, len_ok = ptr, True
    ck.check(prompt_addr is not None and len_ok,
             'D3 提示串 "DL magic set, reset to download\\r\\n" (33 B) @%s，长度 0x21' % (('%#x' % prompt_addr) if prompt_addr else '?'),
             'prompt=%s len_ok=%s' % (prompt_addr is not None, len_ok))
    loop_ok = bool(reset_calls and sleep_calls and reset_calls[0] < sleep_calls[0]
                   and any(i.mnem == 'b' and i.op.startswith('#') for i in ins[sleep_calls[0]:]))
    ck.check(loop_ok, 'D4 ql_power_reset 返回后停在 1s sleep 循环（不再回到应用循环）', 'loop_ok=%s' % loop_ok)

    # ---- write_all -----------------------------------------------------------
    ck.emit('')
    ck.emit('--- 7. write_all + reset-call confinement ---')
    # `write_all` may also `bl` pure-Rust helpers in .text (e.g. the slice
    # bounds-check `index` for `&buf[written..]`); what matters is that the only
    # OSLO export it reaches is `ql_uart_write`.  `Image.disasm` handles inline
    # literal pools via skipdata, so the full body is covered.
    ins = wa_body
    ffi_at = {img.syms[n][0]: n for n in FFI if n in img.syms}
    ct = sorted(set(ffi_at[t] for (_, _, t) in img.calls(ins) if t in ffi_at))
    ck.check(ct == ['ql_uart_write'], 'W1 write_all 只调用 ql_uart_write stub (%#x)' % img.addr('ql_uart_write'),
             'ffi_calls=%s' % ct)
    # Built-ins keep the strict download-only reset policy. Only external
    # projects may also link the explicit, non-inlined reboot wrapper.
    reset_callers = []
    for n, ins2 in img.text_disasm():
        for (_, _, t) in img.calls(ins2):
            if t == reset_addr:
                reset_callers.append(n)
    expected = ['enter_download']
    if external and 'ec200a_sys_reboot' in img.syms:
        expected.append('ec200a_sys_reboot')
    ck.check(sorted(reset_callers) == sorted(expected), 'X1 ql_power_reset 仅限已授权入口 ' + str(expected),
             'callers=%s' % [n[:50] for n in reset_callers])

    # ---- panic handler --------------------------------------------------------
    ck.emit('')
    ck.emit('--- 8. panic handler ---')
    panic_hits = []
    for n, ins2 in img.text_disasm():
        if any(i.mnem == 'bkpt' for i in ins2):
            cts = set(t for (_, _, t) in img.calls(ins2))
            panic_hits.append((n, cts))
    oslo_stub_addrs = set(img.addr(n) for n in FFI if n in img.syms)  # DCE drops unreferenced stubs
    good = [n for (n, cts) in panic_hits if not (cts & oslo_stub_addrs)]
    ck.check(bool(good), 'P1 panic 路径含 bkpt #0 自循环（绝不调用 OSLO）',
             'bkpt funcs=%s' % [n[:60] for n, _ in panic_hits][:4])

    # ---- LZMA app.bin ---------------------------------------------------------
    if expect_bin:
        ck.emit('')
        ck.emit('--- 9. LZMA-alone app.bin ---')
        app = Path(expect_bin).read_bytes()
        props = app[0] if len(app) > 0 else 0
        dic = struct.unpack_from('<I', app, 1)[0] if len(app) >= 5 else 0
        outsz = struct.unpack_from('<Q', app, 5)[0] if len(app) >= 13 else 0
        try:
            raw_dec = lzma.decompress(app[13:], format=lzma.FORMAT_RAW,
                                      filters=[{'id': lzma.FILTER_LZMA1, 'dict_size': 1 << 20, 'lc': 3, 'lp': 0, 'pb': 2}])
            dec_ok = raw_dec == raw
        except Exception:  # noqa: BLE001
            raw_dec = b''
            dec_ok = False
        ck.check(props == 0x5D and dic == (1 << 20) and outsz == len(raw) and len(app) <= 0x90000 and dec_ok,
                 'A1 LZMA-alone 头 + 解压 == raw（props=0x5D, dict=1MiB, outSize=%d, comp=%d <= 0x90000）' % (len(raw), len(app)),
                 'props=%#x dict=%#x outSize=%#x dec_ok=%s' % (props, dic, outsz, dec_ok))
        ck.emit('      app.bin: %d bytes sha256 %s' % (len(app), sha256(app)))


# ===========================================================================
# Example-specific checks
# ===========================================================================

def direct_targets(img, ins):
    return img.call_targets(ins) | {t for _, _, t in img.branches(ins)}


def startup(img, ck, app):
    """Follow only verified macro glue, never collect unrelated functions by name."""
    path = ['rust_main']
    bodies = [img.disasm(path[0])]

    def follow(*parts, suffix=''):
        targets = direct_targets(img, bodies[-1])
        matches = [n for n, (a, size, ty) in img.syms.items()
                   if ty in 'tT' and size and a in targets and n.endswith(suffix)
                   and all(k in n for k in parts)]
        if len(matches) != 1:
            return False
        path.append(matches[0])
        bodies.append(img.disasm(matches[0]))
        return True

    ok = follow(app, suffix='__ec200a_start4main')
    if app != 'bringup':
        ok = (ok and follow('ec200a_rt7embassy7adapter', '8Executor3run')
              and img.find_addr('ec200a_rt7embassy3run') in direct_targets(img, bodies[-1])
              and follow(app, '__ec200a_start4main'))
    poll = None
    if ok and app in ('embassy_demo', 'os_demo', 'periph_demo'):
        # The executor polls indirectly. Require the exact main poll address
        # and a direct call/tail call to raw Executor::spawn in its launcher.
        poll = img.find(app, 'TaskStorage', 'embassy_main_task', '4poll', kind='tT')
        launcher = bodies[-1]
        ok = (poll is not None and img.addr(poll) in img.ldr_values(img.ldr_literals(launcher))
              and img.find_addr('embassy_executor3raw', '8Executor5spawn') in direct_targets(img, launcher))
        if ok:
            bodies.append(img.disasm(poll))
    ck.check(ok, 'S4 rust_main → 宏入口及执行器启动路径（异步主任务核对 poll 地址和 spawn）',
             'edges=%d poll=%s' % (len(path) - 1, hex(img.addr(poll)) if poll else '-'))
    return [i for body in bodies for i in body], poll


def worker_trampoline(img, app, worker):
    """ThreadX receives the macro trampoline, which must enter the named worker."""
    name = img.find_code(app, '__ec200a_trampoline')
    if name and worker and img.addr(worker) in direct_targets(img, img.disasm(name)):
        return img.addr(name)
    return None


def output_targets(img, app, ins):
    targets = direct_targets(img, ins)
    put = img.find_code(app, '3put')
    if put and img.addr(put) in targets:
        targets.update(direct_targets(img, img.disasm(put)))
    return targets


def checks_bringup(img, ck):
    ck.emit('')
    ck.emit('--- A. bringup: rust_main gate -> open -> heartbeat -> BOOT -> download ---')
    ins, _ = startup(img, ck, 'bringup')
    lits = img.ldr_literals(ins)
    lit_vals = [v for (_, _, _, _, v) in lits]
    calls = img.calls(ins)
    call_targets = set(t for (_, _, t) in calls)
    stub = lambda n: img.addr(n)
    # gate: literal 0x06B32F54 -> ldrb + strb on same base register, then dsb, then open call
    gate_idx = None
    for (idx, i, r, t, v) in lits:
        if v == GATE_ADDR:
            gate_idx = (idx, r)
            break
    gate_ok = False
    gate_detail = 'gate literal missing'
    if gate_idx:
        gi, gr = gate_idx
        rd = [k for k, i in enumerate(ins) if i.mnem == 'ldrb' and ('[%s' % gr) in i.op]
        wr = [k for k, i in enumerate(ins) if i.mnem == 'strb' and ('[%s' % gr) in i.op]
        dsbs = [k for k, i in enumerate(ins) if i.mnem == 'dsb']
        opens = [k for (k, i, t) in calls if t == stub('ql_uart_open')]
        if rd and wr and dsbs and opens:
            gate_ok = gi < rd[0] < wr[0] < dsbs[0] < opens[0]
            gate_detail = 'ldr@%d ldrb@%d strb@%d dsb@%d open@%d' % (gi, rd[0], wr[0], dsbs[0], opens[0])
    ck.check(gate_ok, 'R1 先读旧值→写 1→dsb→ql_uart_open（gate=%#x）' % GATE_ADDR, gate_detail)
    mv_vals = [v for (_, _, v) in img.movw_movt(ins)]
    open_ok = (0x1C200 in mv_vals and any(i.mnem == 'mov' and i.op == 'r0, #3' for i in ins))
    ck.check(open_ok, 'R2 ql_uart_open(3, 115200, 0) 参数: r0=3, r1=0x1C200, r2=0', 'movw/movt=%s' % ['%#x' % v for v in mv_vals])
    alive_addr = None
    for (idx, i, r, t, v) in lits:
        if BASE <= v < SAFE_RAM_LIMIT and img.bytes_at(v, len(ALIVE)) == ALIVE:
            alive_addr = v
    wa_name = img.find_code('port3', 'write_all')
    wa_addr = img.addr(wa_name) if wa_name else None
    sleep_ok = stub('ql_rtos_task_sleep_ms') in call_targets and any(i.mnem == 'mov' and i.op == 'r0, #0x3e8' for i in ins)
    # LTO may specialize Task::sleep_ms(1000) and tail-call the Thumb stub.
    helper = img.find_code('4Task8sleep_ms')
    thunk = '__ARMv7ABSLongThunk_ql_rtos_task_sleep_ms'
    if helper and img.addr(helper) in call_targets and thunk in img.syms:
        body, jump = img.disasm(helper), img.disasm(thunk)
        sleep_ok |= (img.addr(thunk) in direct_targets(img, body)
                     and (0, 'ip', stub('ql_rtos_task_sleep_ms') | 1) in img.movw_movt(jump)
                     and len(jump) == 3 and jump[-1].mnem == 'bx' and jump[-1].op == 'ip'
                     and any(r == 'r0' and v == 1000 for _, r, v in img.mov_imms(body)))
    ck.check(alive_addr is not None and wa_addr in call_targets and sleep_ok,
             'R3 心跳闭环: rodata "pure rust alive #" @%s、调用 write_all、sleep 1000ms' % (('%#x' % alive_addr) if alive_addr else '?'),
             'alive=%s write_all=%s sleep=%s' % (alive_addr is not None, wa_addr in call_targets, sleep_ok))
    rx_ok = stub('ql_uart_get_rx_data_len') in call_targets and stub('ql_uart_read') in call_targets
    ck.check(rx_ok, 'R4 RX 轮询调用 ql_uart_get_rx_data_len + ql_uart_read',
             'rx_len=%s read=%s' % (stub('ql_uart_get_rx_data_len') in call_targets, stub('ql_uart_read') in call_targets))
    cmps = [v for (_, _, v) in img.cmp_imms(ins)]
    boot_ok = (0x42 in cmps and cmps.count(0x4F) >= 2 and 0x54 in cmps)
    ck.check(boot_ok, 'R5 BOOT 匹配: cmp #0x42(B) / #0x4F(O) x2 / #0x54(T)', 'cmp imms=%s' % ['%#x' % v for v in sorted(set(cmps))])
    dl_addr = img.addr('enter_download')
    reset_addr = img.addr('ql_power_reset')
    ck.check(dl_addr in call_targets and reset_addr not in call_targets and reset_addr not in lit_vals,
             'R6 收到 BOOT → 调用 enter_download (%#x)；rust_main 不引用 ql_power_reset' % dl_addr,
             'enter_download=%s reset_ref=%s' % (dl_addr in call_targets, reset_addr in call_targets or reset_addr in lit_vals))


def _rt_arm_consts(img, insns, target):
    """Track 32-bit address constants (PC-relative ldr literal / `add #imm`)
    through a function and return (load_indices, store_indices) for memory
    accesses whose absolute address is `target` (used for ARMED_WAIT)."""
    lits = {idx: (reg, v) for (idx, _i, reg, _t, v) in img.ldr_literals(insns)}
    consts = {}
    loads, stores = [], []
    call_clobber = ('r0', 'r1', 'r2', 'r3', 'r12', 'lr', 'ip')
    branch_re = re.compile(r'^(?:b|bx|b(?:eq|ne|hs|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|cc|cs))$')
    for idx, i in enumerate(insns):
        m, op = i.mnem, i.op
        if idx in lits:
            reg, v = lits[idx]
            consts[reg] = v
            continue
        ops = [x.strip() for x in op.split(',')] if op else []
        if m in ('add', 'adds') and len(ops) == 3 and ops[2].startswith('#') and ops[1] in consts:
            try:
                consts[ops[0]] = (consts[ops[1]] + int(ops[2][1:], 0)) & 0xFFFFFFFF
            except ValueError:
                consts.pop(ops[0], None)
            continue
        mbase = None
        if '[' in op and ']' in op:
            mem = op[op.index('[') + 1:op.index(']')]
            mp = [x.strip() for x in mem.split(',')]
            ok_mem = bool(mp) and mp[0] in consts
            off = 0
            if ok_mem and len(mp) > 1:
                if len(mp) == 2 and mp[1].startswith('#'):
                    try:
                        off = int(mp[1][1:], 0)
                    except ValueError:
                        ok_mem = False
                else:
                    ok_mem = False
            if ok_mem:
                mbase = mp[0]
                if ((consts[mp[0]] + off) & 0xFFFFFFFF) == target:
                    if m.startswith('ldrex') or (m.startswith('ldr') and m != 'ldrd'):
                        loads.append(idx)
                    elif m.startswith('strex') or m.startswith('str'):
                        stores.append(idx)
        if m.startswith('bl'):
            for r in call_clobber:
                consts.pop(r, None)
        elif branch_re.match(m):
            pass
        elif m.startswith('strex'):
            if ops:
                consts.pop(ops[0], None)      # status result; base is unchanged
        elif not m.startswith('str') and not m.startswith('cmp') and not m.startswith('cmn') \
                and not m.startswith('tst') and not m.startswith('teq') and not m.startswith('nop') \
                and not m.startswith('dmb') and not m.startswith('dsb') and not m.startswith('isb') \
                and not m.startswith('msr') and not m.startswith('mrs') and not m.startswith('clrex') \
                and not m.startswith('push') and not m.startswith('pop') and ops:
            consts.pop(ops[0], None)
            if m in ('ldrd', 'ldrexd') and len(ops) > 1:
                consts.pop(ops[1], None)
        if mbase is not None and '!' in op:        # writeback changes the base
            consts.pop(mbase, None)
    return loads, stores


def check_irq_calls(img, ck):
    """Follow ARM paths from cpsid i up to CPSR restoration, including callees.

    ThreadX may preempt on a semaphore *release*. Even a register-indirect
    Waker call in this window is unsafe (utilities.c:2167). The tick accessor
    only samples the OS counter. Thumb FFI stubs are checked at their targets.
    """
    code = {i.addr: i for _, body in img.text_disasm() for i in body}
    names = {a: name for name, (a, _, kind) in img.syms.items() if kind in 'tT'}
    starts = [a for a, i in code.items() if i.mnem == 'cpsid' and 'i' in i.op]
    pending = [a + 4 for a in starts]
    seen, bad = set(), []
    branch = re.compile(r'^b(lx|x|l)?(eq|ne|cs|hs|cc|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le)?$')
    while pending:
        a = pending.pop()
        if a in seen:
            continue
        seen.add(a)
        name = names.get(a, '')
        if 'ql_rtos_get_systicks' in name:
            continue
        prefixes = ('ql_', 'lwip_', 'mbedtls_', 'netif_', 'quectel_nv_fat_', '__pender')
        if name.startswith(prefixes) or any(('Thunk_' + p) in name for p in prefixes):
            bad.append('%#x %s' % (a, name))
            continue
        i = code.get(a)
        if i is None:
            continue  # assembler stubs without symbol size
        m, op = i.mnem, i.op
        if (m == 'msr' and op.startswith('cpsr_') and 'c' in op.split(',')[0][5:]) or (m == 'cpsie' and 'i' in op):
            continue
        if m in ('pop', 'ldm', 'ldmia') and 'pc' in op:
            continue
        jump = branch.match(m)
        if jump:
            kind, cond = jump.groups()
            if op.startswith('#'):
                target = int(op[1:], 0) & ~1
                pending.append(target)
                # Follow panic itself, but it never returns to the next
                # basic block (which can belong to a different IRQ state).
                if not cond and re.search(r'panicking\d+panic(?:_|$)', names.get(target, '')):
                    continue
            elif op != 'lr' or kind != 'x':
                bad.append('%#x %s %s' % (a, m, op))
            if not cond and kind not in ('l', 'lx'):
                continue
        # A non-returning call can end exactly at the next function (e.g.
        # panic_bounds_check). Only an explicit edge may enter that function.
        if a + 4 not in names:
            pending.append(a + 4)
    ck.check(not bad and (bool(starts) or '__pender' not in img.syms),
             'IRQ1 关 IRQ 路径无可调度 OS 调用、pender 或间接唤醒',
             'cpsid=%d bad=%s' % (len(starts), bad[:10]))


def checks_rt_wake(img, ck, label):
    """Cross-thread timer wake-up protocol (ARMED_WAIT), shared by B15 / O9:
    * schedule_wake loads ARMED_WAIT, 64-bit compares `at < armed` and calls
      __pender (or releases the wake-up semaphore) only on "earlier";
    * run() stores the next deadline into ARMED_WAIT before sem.wait, re-reads
      the deadline between store and wait, and conditionally `continue`s."""
    armed = img.find_addr('embassy', 'ARMED_WAIT')
    sw = img.find_addr('_embassy_time_schedule_wake')
    if sw is None:
        n = img.find('embassy', 'schedule_wake')
        sw = img.addr(n) if n else None
    pend = img.find_addr('__pender')
    rel = img.find_addr('ql_rtos_semaphore_release')

    def is_release_target(t):
        if t in (pend, rel) and t is not None:
            return True
        for n, (a, _s, ty) in img.syms.items():
            if a == t and ty in 'tT' and ('pender' in n or 'semaphore_release' in n):
                return True
        return False

    def calls_all(insns):
        # `bl<cc>` (e.g. Capstone "bllo") is not in Image.calls(); include it.
        return [(idx, i, int(i.op[1:], 16)) for idx, i in enumerate(insns)
                if i.mnem.startswith('bl') and i.op.startswith('#')]

    # ---- schedule_wake: ARMED_WAIT load -> 64-bit compare -> guarded pender
    sw_ins = img.disasm(sw) if sw is not None else []
    sw_loads, _sw_stores = _rt_arm_consts(img, sw_ins, armed) if armed is not None else ([], [])
    sw_load = sw_loads[0] if sw_loads else None
    sw_cmp = None
    if sw_load is not None:
        for k in range(sw_load + 1, min(len(sw_ins), sw_load + 10)):
            if sw_ins[k].mnem in ('subs', 'sub', 'cmp', 'cmn'):
                if any(sw_ins[j].mnem in ('sbcs', 'sbc')
                       for j in range(k + 1, min(len(sw_ins), k + 4))):
                    sw_cmp = k
                    break
    sw_wake, sw_wake_kind = None, None
    if sw_cmp is not None:
        for j in range(sw_cmp + 1, min(len(sw_ins), sw_cmp + 12)):
            i = sw_ins[j]
            if not ((i.mnem.startswith('bl') or i.mnem == 'b') and i.op.startswith('#')):
                continue
            if not is_release_target(int(i.op[1:], 16)):
                continue
            suffix = i.mnem[2:] if i.mnem.startswith('bl') else ''
            if suffix in ('lo', 'cc'):          # conditional call: at < armed
                sw_wake, sw_wake_kind = j, i.mnem
                break
            if i.mnem in ('b', 'bl', 'blx'):
                # Unconditional call or tail call must be guarded by a preceding
                # conditional branch on the compare (lower/cc into the call,
                # or hs/cs skipping over it).
                for q in range(max(sw_cmp + 1, j - 6), j):
                    qi = sw_ins[q]
                    ms = qi.mnem[1:] if qi.mnem.startswith('b') and not qi.mnem.startswith('bl') else ''
                    if ms in ('lo', 'cc', 'hs', 'cs') and qi.op.startswith('#'):
                        qt = int(qi.op[1:], 16)
                        if (ms in ('lo', 'cc') and qt <= i.addr) or (ms in ('hs', 'cs') and qt > i.addr):
                            sw_wake, sw_wake_kind = j, 'guard %s' % qi.mnem
                            break
                if sw_wake is not None:
                    break
            break

    # ---- run: store ARMED_WAIT -> re-check next_deadline -> cond continue -> wait
    run_name = img.find_code('ec200a_rt7embassy3run')
    run_ins = img.disasm(run_name) if run_name else []
    _run_loads, run_stores = _rt_arm_consts(img, run_ins, armed) if armed is not None else ([], [])
    sem_wait = img.addr('ql_rtos_semaphore_wait') if 'ql_rtos_semaphore_wait' in img.syms else None
    run_store, run_recheck, run_cont = None, None, None
    wait_idx = None
    if run_stores and sem_wait is not None:
        run_store = run_stores[0]
        wait_idx = next((idx for (idx, _i, t) in calls_all(run_ins)
                         if t == sem_wait and idx > run_store), None)
    if run_store is not None and wait_idx is not None:
        re_targets = {a for a in (img.find_addr('ec200a_rt', 'embassy', 'next_deadline'),
                                  img.find_addr('ec200a_rt', 'embassy', 'next_expiration')) if a is not None}
        for (idx, _i, t) in calls_all(run_ins):
            if run_store < idx < wait_idx and t in re_targets:
                run_recheck = idx
                break
        if run_recheck is not None and run_recheck + 1 < len(run_ins):
            store_addr = run_ins[run_store].addr
            for j in range(run_recheck + 1, wait_idx):
                i = run_ins[j]
                ms = i.mnem[1:] if i.mnem.startswith('b') and not i.mnem.startswith('bl') else ''
                if ms in ('eq', 'ne', 'hs', 'lo', 'mi', 'pl', 'vs', 'vc', 'hi', 'ls',
                          'ge', 'lt', 'gt', 'le', 'cc', 'cs') and i.op.startswith('#'):
                    # `continue`: backwards branch skipping the wait, taken on
                    # the re-check's (re-computed vs stored) comparison.
                    if int(i.op[1:], 16) < store_addr and any(
                            run_ins[q].mnem in ('eor', 'orrs', 'cmp', 'cmn', 'subs', 'teq')
                            for q in range(run_recheck + 1, j)):
                        run_cont = j
                        break

    ok = (armed is not None and sw is not None and sw_load is not None and sw_cmp is not None
          and sw_wake is not None and run_store is not None and run_recheck is not None
          and run_cont is not None)
    detail = 'armed=%s sw_load=%s sw_cmp=%s sw_wake=%s run_store=%s run_recheck=%s run_cont=%s' % (
        ('%#x' % armed) if armed else None,
        ('%#x' % sw_ins[sw_load].addr) if sw_load is not None else None,
        ('%#x' % sw_ins[sw_cmp].addr) if sw_cmp is not None else None,
        ('%s@%#x' % (sw_wake_kind, sw_ins[sw_wake].addr)) if sw_wake is not None else None,
        ('%#x' % run_ins[run_store].addr) if run_store is not None else None,
        ('%#x' % run_ins[run_recheck].addr) if run_recheck is not None else None,
        ('%s->%#x' % (run_ins[run_cont].mnem, int(run_ins[run_cont].op[1:], 16))) if run_cont is not None else None)
    ck.check(ok,
             '%s 跨线程定时器唤醒协议: schedule_wake 读 ARMED_WAIT → 64-bit 比较 at < armed → 仅更早时调用 __pender/释放信号量；'
             'run() 在 wait 前 store ARMED_WAIT → 重检 deadline → 变化时条件 continue' % label,
             detail)


def checks_embassy_demo(img, ck):
    ck.emit('')
    ck.emit('--- B. embassy_demo: heap init / __pender / run / time driver / tasks ---')
    raw = img.raw
    rodata_off = img.addr('__rodata_start') - BASE
    rodata_end = img.addr('__rodata_end') - BASE
    rodata = raw[rodata_off:rodata_end]

    # B1 rust_main: gate/open + heap_region + spawn + embassy::run
    rm, _ = startup(img, ck, 'embassy_demo')
    rm_lits = img.ldr_literals(rm)
    rm_vals = [v for (_, _, _, _, v) in rm_lits]
    rm_calls = img.call_targets(rm)
    heap_start = img.addr('__heap_start')
    heap_end = img.addr('__heap_end')
    run_name = img.find_code('ec200a_rt7embassy3run')
    run_addr = img.addr(run_name) if run_name else None
    hb_poll = img.find('heartbeat_task', 'poll')
    cm_poll = img.find('command_task', 'poll')
    heap_lits = heap_start in rm_vals and heap_end in rm_vals
    ck.check(heap_lits and GATE_ADDR in rm_vals and any(0x07C7F100 <= v < 0x07C7F120 for v in rm_vals),
             'B1 rust_main: 字面量含 __heap_start(%#x)/__heap_end(%#x)/gate(%#x)/diag' % (heap_start, heap_end, GATE_ADDR),
             'heap=%s gate=%s diag=%s' % (heap_lits, GATE_ADDR in rm_vals, [hex(v) for v in rm_vals if 0x07C7F100 <= v < 0x07C7F120]))
    rm_required = [img.addr('ql_uart_open'), img.addr('ql_rtos_semaphore_create'), run_addr]
    ok = all(a in rm_calls for a in rm_required if a)
    ck.check(ok and run_addr is not None and run_addr in rm_calls,
             'B2 rust_main 调用: ql_uart_open + ql_rtos_semaphore_create（embassy::init）+ embassy::run',
             'calls=%s' % [hex(t) for t in sorted(rm_calls) if t in rm_required or t == run_addr])
    ck.check(GATE_ADDR in rm_vals and img.addr('ql_power_reset') not in rm_calls and img.addr('ql_power_reset') not in rm_vals,
             'B3 rust_main 置 TX 门控且不引用 ql_power_reset（init 失败只 sleep 空转）', 'ok')
    # heap: HEAP static in .bss + LlffHeap allocator methods linked
    heap_sym = img.find_addr('embassy_demo', '4HEAP')
    bs, be = img.addr('__bss_start'), img.addr('__bss_end')
    glob_alloc = [n for n in img.syms if 'embedded_alloc' in n and 'llff' in n and ('alloc' in n)]
    ck.check(heap_sym is not None and bs <= heap_sym < be and glob_alloc,
             'B4 堆属应用层: static HEAP (LlffHeap) 位于 .bss 且 embedded-alloc 的 GlobalAlloc 方法已链接',
             'HEAP=%s bss=%#x..%#x alloc_syms=%d' % (('%#x' % heap_sym) if heap_sym else '?', bs, be, len(glob_alloc)))

    # B5 __pender: calls/tail-calls ql_rtos_semaphore_release; no poll call; returns
    pend = 'pender' if 'pender' in img.syms else None
    if pend is None:
        cand = [n for n in img.syms if n.endswith('pender') or n == '__pender']
        pend = cand[0] if cand else None
    ins = img.disasm(pend) if pend else []
    calls = img.calls(ins)
    brs = img.branches(ins)
    # resolve destination names (direct or through the long-call thunk)
    def dest_name(target):
        nm = None
        for n, (a, s, t) in img.syms.items():
            if a == target and t in 'tT':
                nm = n
                break
        if nm and 'Thunk' in nm:
            # thunk body: movw/movt ip,#(stub|1); bx ip
            tins = img.disasm(nm)
            mv = img.movw_movt(tins)
            if mv:
                a2 = mv[0][2] & ~1
                for n2, (aa, ss, tt) in img.syms.items():
                    if aa == a2 and tt in 'tT':
                        return n2
        return nm or ''
    dests = [dest_name(t) for (_, _, t) in calls] + [dest_name(t) for (_, _, t) in brs]
    rel_addr = img.addr('ql_rtos_semaphore_release')
    rel_ok = any('ql_rtos_semaphore_release' in d for d in dests) or rel_addr in [t for (_, _, t) in calls] or rel_addr in [t for (_, _, t) in brs]
    poll_bad = any('poll' in d for d in dests)
    returns_ok = any(i.mnem == 'bx' and i.op in ('lr', 'pc') for i in ins) or any(i.mnem == 'pop' for i in ins)
    ck.check(pend is not None and rel_ok and not poll_bad and returns_ok,
             'B5 __pender → ql_rtos_semaphore_release（经 long-call thunk），不调用 poll、不阻塞', 'dests=%s' % [d[:45] for d in dests if d])

    # B6 embassy::run: semaphore_wait + next_expiration + now/now_locked; wait = max(delta, 5) ms
    rn = img.find_code('ec200a_rt7embassy3run')
    ins = img.disasm(rn)
    calls = img.calls(ins)
    tgts = set(t for (_, _, t) in calls)
    need = {
        'sem_wait': img.addr('ql_rtos_semaphore_wait'),
        'now': img.addr('_embassy_time_now'),
        'next_exp': img.find_addr('ec200a_rt', 'embassy', 'next_expiration'),
        'now_locked': img.find_addr('ec200a_rt', 'embassy', 'now_locked'),
    }
    # The ARMED_WAIT store + re-check makes `run` read the deadline twice; the
    # compiler may outline `next_deadline` (which calls now_locked +
    # next_expiration).  Accept either direct calls from `run` or that
    # one-level helper (the helper must reach both).
    nd_name = img.find('ec200a_rt', 'embassy', 'next_deadline')
    nd_tgts = set(t for (_, _, t) in img.calls(img.disasm(nd_name))) if nd_name else set()
    direct = all(a is not None and a in tgts for a in need.values())
    via_nd = (nd_name is not None and img.addr(nd_name) in tgts
              and all(need[k] is not None and need[k] in nd_tgts for k in ('next_exp', 'now_locked')))
    ok = (need['sem_wait'] is not None and need['sem_wait'] in tgts and
          need['now'] is not None and need['now'] in tgts and (direct or via_nd))
    mult5 = any(i.mnem in ('cmp', 'mov') and i.op.endswith('#5') and i.op.split(',')[0] in ('r0', 'r1') for i in ins)
    forever = any(i.mnem == 'mvn' and i.op.endswith('#0') for i in ins)
    ck.check(ok and mult5 and forever,
             'B6 embassy::run: ql_rtos_semaphore_wait + next_expiration + now/now_locked（经 next_deadline 或内联）；timeout=max(next-now, 5) ms（OS tick 5 ms），无定时器用 0xFFFFFFFF（mvn #0）',
             'targets=%s next_deadline=%s via_nd=%s mult5=%s forever=%s' % (
                 {k: (('%#x' % v) if v else '?') for k, v in need.items()},
                 ('%#x' % img.addr(nd_name)) if nd_name else '?', via_nd, mult5, forever))
    reset_ref = img.addr('ql_power_reset') in tgts or img.addr('ql_power_reset') in [v for (_, _, _, _, v) in img.ldr_literals(ins)]
    ck.check(not reset_ref, 'B7 embassy::run 不引用 ql_power_reset', 'ok')

    # B8 time driver: now_locked calls ql_rtos_get_systicks() (5 ms tick); wrap-extended; counter NOT used
    nl = img.find('ec200a_rt', 'embassy', 'now_locked')
    ins = img.disasm(nl)
    lits = img.ldr_literals(ins)
    vals = [v for (_, _, _, _, v) in lits]
    wfe_bad = any(i.mnem in ('wfe', 'wfi') for i in ins)
    nl_calls = set(t for (_, _, t) in img.calls(ins))
    syst = img.addr('ql_rtos_get_systicks')
    wrap_ok = any(i.mnem in ('sub', 'subs') for i in ins)           # raw - last (wrapping u32 delta)
    acc_ok = any(i.mnem in ('umlal', 'mlal', 'umull', 'smull', 'adc', 'adcs') for i in ins)  # 64-bit accumulate
    ck.check(nl is not None and syst in nl_calls and HW_COUNTER not in vals and not wfe_bad and wrap_ok and acc_ok,
             'B8 time driver: now_locked 调用 ql_rtos_get_systicks()（5 ms ThreadX tick）；wrapping_sub 差值 + 64-bit 累加（umlal/adc）实现回绕安全；[%#x] 未作时间基准' % HW_COUNTER,
             'calls=%s lits=%s wrap=%s acc=%s' % (['%#x' % t for t in sorted(nl_calls)], ['%#x' % v for v in vals], wrap_ok, acc_ok))
    tn = '_embassy_time_now'
    ins_t = img.disasm(tn) if tn in img.syms else []
    tgt_t = set(t for (_, _, t) in img.calls(ins_t))
    sw = '_embassy_time_schedule_wake'
    ok = nl is not None and tgt_t and img.addr(nl) in tgt_t and sw in img.syms
    ck.check(ok, 'B9 embassy_time_driver 导出: _embassy_time_now → now_locked；_embassy_time_schedule_wake 存在',
             '_embassy_time_now calls=%s' % [('%#x' % t) for t in sorted(tgt_t)])

    # B10 heartbeat task poll: Timer + format! (alloc) + heap used/free + write_all + alive
    hp = hb_poll
    ins = img.disasm(hp)
    tgts = output_targets(img, 'embassy_demo', ins)
    fmt = img.find_addr('alloc', 'fmt', 'format')
    used = img.find_addr('embedded_alloc', 'used')
    free = img.find_addr('embedded_alloc', 'free')
    wa = img.find_addr('port3', 'write_all')
    etimer = img.find_addr('embassy_time', 'timer')
    nowa = img.addr('_embassy_time_now')
    req = {'format': fmt, 'used': used, 'free': free, 'write_all': wa, 'time_now': nowa}
    ok = all(a is not None and a in tgts for a in req.values()) and etimer is not None
    str_ok = all(s in rodata for s in (b'pure rust alive #', b'elapsed_ms=', b'alloc_len=', b'heap_used=', b'heap_free=', b'heap-probe-#'))
    ck.check(ok and str_ok, 'B10 heartbeat 任务: Timer + alloc::format! + LlffHeap used/free + write_all + elapsed',
             'missing=%s str_ok=%s' % ([k for k, v in req.items() if not v or v not in tgts], str_ok))
    ck.check(img.addr('ql_power_reset') not in tgts, 'B11 heartbeat 任务不引用 ql_power_reset', 'ok')

    # B12 command task poll: Timer + rx_len/read + dispatch + write_all
    cp = cm_poll
    ins = img.disasm(cp)
    tgts = set(t for (_, _, t) in img.calls(ins))
    disp = img.find_addr('embassy_demo', '8dispatch')
    req = {'rx_len': img.addr('ql_uart_get_rx_data_len'), 'read': img.addr('ql_uart_read'), 'dispatch': disp}
    ok = all(a is not None and a in tgts for a in req.values()) and disp is not None
    ck.check(ok, 'B12 command 任务: 轮询 ql_uart_get_rx_data_len + ql_uart_read → dispatch', 'missing=%s' % [k for k, v in req.items() if not v or v not in tgts])

    # B13 dispatch: PING/MEM/BOOT literals, enter_download, write_all, format!, LlffHeap used/free, PONG/MEM strings
    ins = img.disasm(disp)
    tgts = output_targets(img, 'embassy_demo', ins)
    vals = [v for (_, _, _, _, v) in img.ldr_literals(ins)]
    toks = all(v in vals for v in (0x474E4950, 0x4D454D, 0x544F4F42))  # "PING", "MEM", "BOOT"
    call_ok = all(a in tgts for a in (img.addr('enter_download'), img.find_addr('port3', 'write_all'),
                                      img.find_addr('alloc', 'fmt', 'format'),
                                      img.find_addr('embedded_alloc', 'used'), img.find_addr('embedded_alloc', 'free')))
    str_ok = all(s in rodata for s in (b'PONG\r\n', b'MEM start=', b'end=', b'total=', b'used=', b'free=', b'ERR unknown command'))
    ck.check(toks and call_ok and str_ok,
             'B13 dispatch: 匹配 "PING"/"MEM"/"BOOT" → PONG / 堆统计 / enter_download',
             'tokens=%s calls=%s strings=%s' % (toks, call_ok, str_ok))

    # B14: heap stats strings end/start formats: "MEM start=... end=... total=... used=... free=..."
    # covered by B13; check allocator wiring: dispatch calls format & LlffHeap methods linked.
    # B15: no WFE/WFI anywhere in text (no bare wait loop)
    wfe = 0
    for n, ins2 in img.text_disasm():
        wfe += sum(1 for i in ins2 if i.mnem in ('wfe', 'wfi'))
    ck.check(wfe == 0, 'B14 全镜像无 WFE/WFI 指令（等待由 ql_rtos_semaphore_wait 完成）', 'count=%d' % wfe)

    # B15: cross-thread timer wake-up (ARMED_WAIT + schedule_wake -> pender + run store/re-check)
    checks_rt_wake(img, ck, 'B15')



def check_no_alloc_or_idle(img, ck, label):
    bad_syms = [n for n in img.syms if any(k in n for k in (
        '__rust_alloc', '__rust_dealloc', '__rust_realloc', 'GlobalAlloc', 'LlffHeap',
        'alloc3fmt', '5alloc', 'raw_vec', '__rdl_', 'handle_alloc_error'))]
    wfe = 0
    for _n, ins2 in img.text_disasm():
        wfe += sum(1 for i in ins2 if i.mnem in ('wfe', 'wfi'))
    ck.check(not bad_syms and wfe == 0,
             label + ' 零分配：无 alloc/GlobalAlloc/LlffHeap 符号；全镜像无 WFE/WFI',
             'alloc_syms=%s wfe=%d' % (bad_syms[:6], wfe))


def checks_os_demo(img, ck):
    ck.emit('')
    ck.emit('--- O. os_demo: zero-alloc / Mutex+Queue contention / background ThreadX task / cross-thread block_on / stats shell ---')
    raw = img.raw
    rodata_off = img.addr('__rodata_start') - BASE
    rodata_end = img.addr('__rodata_end') - BASE
    rodata = raw[rodata_off:rodata_end]
    syms = img.syms

    def dest_name(target):
        nm = None
        for n, (a, s, t) in syms.items():
            if a == target and t in 'tT':
                nm = n
                break
        if nm and 'Thunk' in nm:
            tins = img.disasm(nm)
            mv = img.movw_movt(tins)
            if mv:
                a2 = mv[0][2] & ~1
                for n2, (aa, ss, tt) in syms.items():
                    if aa == a2 and tt in 'tT':
                        return n2
        return nm or ''

    def target_info(ins):
        ct = [t for (_, _, t) in img.calls(ins)]
        bt = [t for (_, _, t) in img.branches(ins)]
        ts = set(ct) | set(bt)
        return ts, [dest_name(t) for t in ct] + [dest_name(t) for t in bt]

    check_no_alloc_or_idle(img, ck, 'O1 os_demo')

    # O2 rust_main: uart gate/open + mutex/queue create + ThreadX bg task + embassy::run
    rm, _ = startup(img, ck, 'os_demo')
    rm_calls = set(t for (_, _, t) in img.calls(rm))
    rm_vals = [v for (_, _, _, _, v) in img.ldr_literals(rm)]
    rm_imms = [v for (_, _, v) in img.mov_imms(rm)]
    bg_name = 'os_bg_entry' if 'os_bg_entry' in syms else img.find('os_bg_entry')
    bg_addr = worker_trampoline(img, 'os_demo', bg_name)
    name_off = raw.find(b'os_bg\x00')
    name_addr = BASE + name_off if name_off >= 0 else None
    run_name = img.find_code('ec200a_rt7embassy3run')
    run_addr = img.addr(run_name) if run_name else None
    need = {
        'uart_open': img.addr('ql_uart_open'),
        'mutex_create': img.addr('ql_rtos_mutex_create'),
        'queue_create': img.addr('ql_rtos_queue_create'),
        'task_create': img.addr('ql_rtos_task_create'),
        'run': run_addr,
    }
    call_ok = all(a is not None and a in rm_calls for a in need.values())
    spawn_ok = (bg_addr is not None and bg_addr in rm_vals and name_addr is not None and name_addr in rm_vals
                and 0x2000 in rm_imms and 0x64 in rm_imms and GATE_ADDR in rm_vals
                and any(0x07C7F100 <= v < 0x07C7F120 for v in rm_vals))
    ck.check(call_ok and spawn_ok,
             'O2 rust_main: ql_uart_open + ql_rtos_mutex_create + ql_rtos_queue_create + ql_rtos_task_create'
             '（entry=trampoline → os_bg_entry, stack=0x2000, prio=0x64, name="os_bg"）+ embassy::run',
             'missing=%s spawn=%s imm=%s name=%s' % (
                 [k for k, v in need.items() if not v or v not in rm_calls], spawn_ok,
                 ['%#x' % v for v in rm_imms if v in (0x2000, 0x64)], hex(name_addr) if name_addr else None))

    # O3 background ThreadX thread: mutex lock (contention) + queue send + Timer + block_on (local Semaphore + wait)
    ins = img.disasm(bg_name)
    ts, names = target_info(ins)
    mutex_lock = img.find('ec200a_hal', '2os', 'mutex', '4lock')
    queue_send = img.find('ec200a_hal', '2os', '5queue', '4send')
    sem_new = img.find('ec200a_hal', '2os', 'semaphore', '3new')
    sem_drop = img.find('ec200a_hal', '2os', 'semaphore', 'drop')
    guard_drop = img.find('MutexGuard', 'drop_glue')
    timerish = [n for n in names if 'embassy_time' in n and 'timer' in n]
    req = {
        'mutex_lock': img.addr(mutex_lock) if mutex_lock else None,
        'queue_send': img.addr(queue_send) if queue_send else None,
        'guard_drop': img.addr(guard_drop) if guard_drop else None,
        'sem_wait': img.addr('ql_rtos_semaphore_wait'),
    }
    # Semaphore::new / Drop are either separate ec200a_hal::os symbols or
    # inlined into the caller (the block_on semaphore is stack-local); either
    # form must show the create / delete stub call in os_bg_entry.
    sem_create_ok = (img.addr(sem_new) in ts) if sem_new else (img.addr('ql_rtos_semaphore_create') in ts)
    sem_drop_ok = (img.addr(sem_drop) in ts) if sem_drop else (img.addr('ql_rtos_semaphore_delete') in ts)
    ck.check(all(a is not None and a in ts for a in req.values()) and sem_create_ok and sem_drop_ok
             and timerish and img.addr('ql_power_reset') not in ts,
             'O3 后台 ThreadX 线程 os_bg_entry: Mutex::lock + Queue::send + Timer（block_on 跨线程）'
             ' + Semaphore::new(create)/wait/delete + MutexGuard drop（ec200a_hal::os 封装，允许内联）',
             'missing=%s sem_create=%s sem_delete=%s timer=%s' % (
                 [k for k, v in req.items() if not v or v not in ts], sem_create_ok, sem_drop_ok,
                 [n[:44] for n in timerish[:3]]))

    # O4 block_on waker: RawWaker hierarchy (clone/wake_by_ref/drop_waker/VTABLE) + Semaphore create/release/delete wiring
    clone = img.find('ec200a_hal', '2os', '8block_on', '5clone')
    wake = img.find('ec200a_hal', '2os', '8block_on', '11wake_by_ref')
    wake_raw = img.find('ec200a_hal', '2os', '8block_on', '4wake')  # optional: merged into wake_by_ref
    dropw = img.find('ec200a_hal', '2os', '8block_on', '10drop_waker')
    vtab = img.find('ec200a_hal', '2os', '8block_on', 'VTABLE')
    vt_ok = False
    vt_vals = []
    drop_slot = ''
    if clone and wake and vtab:
        vt_vals = [img.u32(img.addr(vtab) + 4 * i) for i in range(4)]
        w1 = img.addr(wake_raw) if wake_raw else img.addr(wake)
        # The drop slot may be the dedicated `block_on::drop_waker` symbol or an
        # identical empty waker-drop function merged with another crate's drop
        # (LLVM mergefunc; both are no-op waker drops).  Either way it must be a
        # `*drop*` symbol, and the other three slots must be exact.
        for n, (a, _sz, t) in syms.items():
            if a == vt_vals[3] and t in 'tT':
                drop_slot = n
                break
        vt_ok = (vt_vals[:3] == [img.addr(clone), w1, img.addr(wake)]
                 and (bool(dropw) and vt_vals[3] == img.addr(dropw) or 'drop' in drop_slot))
    w_ts, w_names = target_info(img.disasm(wake)) if wake else (set(), [])
    rel_addr = img.addr('ql_rtos_semaphore_release')
    wake_ok = rel_addr in w_ts or any('ql_rtos_semaphore_release' in n for n in w_names)
    clone_refs_vt = bool(clone and vtab and img.addr(vtab) in [v for (_, _, _, _, v) in img.ldr_literals(img.disasm(clone))])
    # Semaphore::new -> semaphore_create; Semaphore::drop -> semaphore_delete;
    # __pender -> semaphore_release (thunk).  new/drop may be inlined into
    # os_bg_entry (stack-local block_on semaphore), in which case the same
    # create/delete stub calls appear directly in its targets.
    new_ts, new_names = target_info(img.disasm(sem_new)) if sem_new else (set(), [])
    drop_ts, drop_names = target_info(img.disasm(sem_drop)) if sem_drop else (set(), [])
    p_ts, p_names = target_info(img.disasm('__pender'))
    pend_ok = rel_addr in p_ts or any('ql_rtos_semaphore_release' in n for n in p_names)
    poll_bad = any('poll' in n for n in p_names)
    new_ok = (img.addr('ql_rtos_semaphore_create') in new_ts or any('ql_rtos_semaphore_create' in n for n in new_names)) if sem_new \
        else (img.addr('ql_rtos_semaphore_create') in ts)
    drop_ok = (img.addr('ql_rtos_semaphore_delete') in drop_ts or any('ql_rtos_semaphore_delete' in n for n in drop_names)) if sem_drop \
        else (img.addr('ql_rtos_semaphore_delete') in ts)
    ck.check(vt_ok and wake_ok and clone_refs_vt and pend_ok and not poll_bad and new_ok and drop_ok,
             'O4 block_on 零堆唤醒(fn/table 地址一致): VTABLE=[clone,wake,wake_by_ref,drop]；wake_by_ref→ql_rtos_semaphore_release；'
             'Semaphore::new→create / Drop→delete（允许内联）；__pender→release 且不 poll',
             'vt=%s vt_ok=%s drop_slot=%s wake_ok=%s clone_vt=%s pend=%s create=%s delete=%s' % (
                 ['%#x' % v for v in vt_vals], vt_ok, drop_slot[:44], wake_ok, clone_refs_vt, pend_ok, new_ok, drop_ok))

    # O5 stats_task (main-thread embassy task): Mutex lock + Queue send + try_recv (ql_rtos_queue_wait) + print_stats + Timer
    sp = img.find('stats_task', 'poll')
    ins = img.disasm(sp)
    ts, names = target_info(ins)
    ps = img.find('os_demo', '11print_stats')
    req = {
        'mutex_lock': img.addr(mutex_lock) if mutex_lock else None,
        'queue_send': img.addr(queue_send) if queue_send else None,
        'queue_wait': img.addr('ql_rtos_queue_wait'),
        'print_stats': img.addr(ps) if ps else None,
    }
    timerish = [n for n in names if 'embassy_time' in n and 'timer' in n]
    ck.check(all(a is not None and a in ts for a in req.values()) and timerish,
             'O5 stats_task: 主线程同样 Mutex::lock + Queue::send（与后台线程争抢）+ try_recv→ql_rtos_queue_wait'
             ' + print_stats + Timer',
             'missing=%s timer=%s' % ([k for k, v in req.items() if not v or v not in ts], [n[:40] for n in timerish[:2]]))

    # O6 print_stats: mutex read + queue_get_cnt + write_all + push_u32 + all stats field strings
    ins = img.disasm(ps)
    ts, _names = target_info(ins)
    wa = img.find_addr('port3', 'write_all')
    pu = img.find('os_demo', '8push_u32')
    req = {
        'mutex_lock': img.addr(mutex_lock) if mutex_lock else None,
        'queue_get_cnt': img.addr('ql_rtos_queue_get_cnt'),
        'write_all': wa,
        'push_u32': img.addr(pu) if pu else None,
    }
    fields = (b'os stats: mutex_val=', b' queue_rx=', b' block_on_cnt=', b' queue_tx=',
              b' main_adds=', b' bg_adds=', b' pending=', b' last_rx=')
    str_ok = all(f in rodata for f in fields)
    ck.check(all(a is not None and a in ts for a in req.values()) and str_ok,
             'O6 print_stats: Mutex 读 + ql_rtos_queue_get_cnt + push_u32 + write_all；字段 '
             'mutex_val/queue_rx/block_on_cnt/queue_tx/main_adds/bg_adds/pending/last_rx',
             'missing=%s strings=%s' % ([k for k, v in req.items() if not v or v not in ts], str_ok))

    # O7 dispatch: PING/STATS/BOOT tokens -> PONG / stats / enter_download; PONG + ERR strings
    disp = img.find('os_demo', '8dispatch')
    ins = img.disasm(disp)
    ts = output_targets(img, 'os_demo', ins)
    vals = [v for (_, _, _, _, v) in img.ldr_literals(ins)]
    toks = all(v in vals for v in (0x474E4950, 0x54415453, 0x544F4F42))  # "PING", "STATS", "BOOT"
    call_ok = img.addr('enter_download') in ts and wa in ts
    str_ok = all(s in rodata for s in (b'PONG\r\n', b'ERR unknown command (PING|STATS|BOOT)'))
    ck.check(toks and call_ok and str_ok,
             'O7 dispatch: "PING"/"STATS"/"BOOT" → PONG / print_stats / enter_download（软进下载）',
             'tokens=%s calls=%s strings=%s' % (toks, call_ok, str_ok))

    # O8 command_task: RX poll (rx_len/read) -> dispatch + Timer
    cp = img.find('command_task', 'poll')
    ins = img.disasm(cp)
    ts, names = target_info(ins)
    req = {
        'rx_len': img.addr('ql_uart_get_rx_data_len'),
        'read': img.addr('ql_uart_read'),
        'dispatch': img.addr(disp) if disp else None,
    }
    timerish = [n for n in names if 'embassy_time' in n and 'timer' in n]
    ck.check(all(a is not None and a in ts for a in req.values()) and timerish,
             'O8 command_task: 轮询 ql_uart_get_rx_data_len + ql_uart_read → dispatch；Timer 驱动',
             'missing=%s' % [k for k, v in req.items() if not v or v not in ts])

    # O9: cross-thread timer wake-up used by the background block_on(Timer) thread
    checks_rt_wake(img, ck, 'O9')


def checks_periph_demo(img, ck):
    ck.emit('')
    ck.emit('--- P. periph_demo: GPIO/ExtInt + UART1 + SPI0 + I2C0 + FS + PM shell (zero-alloc, no boot pin drive) ---')
    raw = img.raw
    rodata_off = img.addr('__rodata_start') - BASE
    rodata_end = img.addr('__rodata_end') - BASE
    rodata = raw[rodata_off:rodata_end]
    syms = img.syms

    # Every call *and tail-call* target anywhere in .text: at `opt-level=z` the
    # release build turns most wrappers into `b.w` tail calls, so counting only
    # `bl`/`blx` would report live code as unreachable.
    graph = {}
    conditional = re.compile(r'b(?:l)?(?:eq|ne|cs|hs|cc|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le)$')
    for name, body in img.text_disasm():
        edges = graph.setdefault(img.addr(name), set())
        edges.update(t for _, _, t in img.calls(body) + img.branches(body))
        edges.update(int(i.op[1:], 0) for i in body
                     if conditional.fullmatch(i.mnem) and i.op.startswith('#'))
    reach = set().union(*graph.values())

    def walk(roots, cut=()):
        # Task poll functions are indirect entry points. Seed them explicitly.
        blocked = {img.addr(n) for n in cut if n}
        todo = [img.addr(n) for n in roots if n]
        visited = set()
        while todo:
            addr = todo.pop()
            if addr not in visited and addr not in blocked:
                visited.add(addr)
                todo.extend(graph.get(addr, ()))
        return visited

    def touches(nodes, names):
        return [n for n in names if any(k in syms and img.addr(k) in nodes
                for k in (n, '__ARMv7ABSLongThunk_' + n))]

    def missing(names):
        # A `bl` out of +/-16 MiB goes through `__ARMv7ABSLongThunk_<name>`,
        # which tail-jumps to the stub, so count either the stub or its thunk
        # as "reached".
        out = []
        for n in names:
            if n not in syms:
                out.append(n + '(sym?)')
                continue
            thunk = '__ARMv7ABSLongThunk_' + n
            if img.addr(n) in reach or (thunk in syms and img.addr(thunk) in reach):
                continue
            out.append(n)
        return out

    # P1: zero-alloc + no bare WFE/WFI
    bad_syms = [n for n in syms if any(k in n for k in (
        '__rust_alloc', '__rust_dealloc', '__rust_realloc', 'GlobalAlloc', 'LlffHeap',
        'alloc3fmt', '5alloc', 'raw_vec', '__rdl_', 'handle_alloc_error'))]
    wfe = 0
    for _n, ins2 in img.text_disasm():
        wfe += sum(1 for i in ins2 if i.mnem in ('wfe', 'wfi'))
    ck.check(not bad_syms and wfe == 0,
             'P1 periph_demo 零分配：无 alloc/GlobalAlloc/LlffHeap 符号；全镜像无 WFE/WFI',
             'alloc_syms=%s wfe=%d' % (bad_syms[:6], wfe))

    # P2: rust_main only opens the REPL port + starts the executor; it must not
    #     touch any peripheral pin at power-up.  `embassy::init` is a small
    #     wrapper inlined into the adapter at opt-level=z, so accept
    #     either the symbol or its executor primitive (semaphore create).
    rm, main_poll = startup(img, ck, 'periph_demo')
    rm_calls = set(t for (_, _, t) in img.calls(rm))
    rm_brs = set(t for (_, _, t) in img.branches(rm))
    rm_all = rm_calls | rm_brs
    rm_vals = [v for (_, _, _, _, v) in img.ldr_literals(rm)]
    run_name = img.find_code('ec200a_rt7embassy3run')
    init_name = img.find('ec200a_rt', 'embassy', '4init')
    init_ok = ((init_name is not None and img.addr(init_name) in rm_all)
               or img.addr('ql_rtos_semaphore_create') in rm_all)
    boot_touch = [n for n in (
        'ql_gpio_init', 'ql_gpio_set_level', 'ql_eint_register',
        'ql_spi_init', 'ql_i2c_init', 'ql_fopen', 'ql_autosleep_enable_safty',
        'ql_sleep_flags_create', 'ql_adc_init', 'ql_rtc_set_time', 'ql_machine_wdt_init')
        if any(k in syms and img.addr(k) in rm_all for k in (n, '__ARMv7ABSLongThunk_' + n))]
    wiring = (img.addr('ql_uart_open') in rm_all and GATE_ADDR in rm_vals
              and run_name is not None and img.addr(run_name) in rm_all
              and init_ok)
    ck.check(wiring and not boot_touch,
             'P2 rust_main: 仅 port3 TX 门控 + ql_uart_open(3) + embassy::init/run（心跳/命令任务）；'
             '上电不驱动任何外部引脚（无 gpio/eint/spi/i2c/fs/pm 调用）',
             'wiring=%s init_ok=%s boot_touch=%s' % (wiring, init_ok, boot_touch))

    # P3: shell command tokens present in .rodata
    toks = (b'PING', b'GPIO', b'UART1', b'SPI0', b'I2C', b'FS_KEEP', b'FS_READ', b'PM', b'BOOT',
            b'periph alive #', b'periph_test.bin', b'periph_keep.bin', b'UART1-LOOPBACK-0123')
    toks_ok = all(t in rodata for t in toks)
    ck.check(toks_ok,
             'P3 shell 命令/数据字符串: PING/GPIO/UART1/SPI0/I2C/FS_KEEP/FS_READ/PM/BOOT + '
             '心跳 "periph alive #" + 文件名 periph_test.bin/periph_keep.bin + UART 校验帧',
             'missing=%s' % [t.decode('latin-1') for t in toks if t not in rodata])

    # P4: GPIO/ExtInt path reachable
    gpio_req = ['ql_gpio_init', 'ql_gpio_set_level', 'ql_gpio_get_level', 'ql_gpio_deinit',
                'ql_eint_register', 'ql_eint_unregister', 'ql_eint_enable_wakeup',
                'ql_eint_disable_wakeup', 'ql_check_pin_net_mode']
    gpio_bad = missing(gpio_req)
    ck.check(not gpio_bad,
             'P4 GPIO/ExtInt: ql_gpio_init/set_level/get_level/deinit + ql_eint_register/'
             'enable_wakeup/disable_wakeup/unregister + ql_check_pin_net_mode（GPIO5）；'
             'ExtiPin ISR 只做 AtomicU32 计数',
             'missing=%s' % gpio_bad)

    # P5: UART1 path reachable (port1 = pins 63/66; never port 0)
    uart_req = ['ql_uart_open', 'ql_uart_set_dcbconfig', 'ql_uart_write', 'ql_uart_read',
                'ql_uart_close', 'ql_uart_register_cb']
    uart_bad = missing(uart_req)
    ck.check(not uart_bad,
             'P5 UART1: ql_uart_open + ql_uart_set_dcbconfig(8N1) + write/read + close '
             '+ ql_uart_register_cb（异步 RX）；UartId 仅 Uart1/Uart2（UART0 调试口不出现在类型里）',
             'missing=%s' % uart_bad)

    # P6: SPI0 + I2C0 reachable
    bus_req = ['ql_spi_init', 'ql_spi_write_read', 'ql_i2c_init', 'ql_i2c_read_ext_delay']
    bus_bad = missing(bus_req)
    ck.check(not bus_bad,
             'P6 SPI0/I2C0: ql_spi_init + ql_spi_write_read（Spi0→ql port0，812.5 kHz mode0）；'
             'ql_i2c_init + ql_i2c_read_ext_delay（I2C0→ql port0，7 位地址扫描/读）',
             'missing=%s' % bus_bad)

    # P7: FS family reachable, and no raw-flash API is referenced anywhere
    fs_req = ['ql_fopen', 'ql_fclose', 'ql_fread', 'ql_fwrite', 'ql_stat', 'ql_remove', 'ql_rename']
    fs_bad = missing(fs_req)
    raw_flash = [n for n in syms if n.startswith(('ql_norflash_', 'ql_fat_'))]
    ck.check(not fs_bad and not raw_flash,
             'P7 FS: ql_fopen/fclose/fread/fwrite/stat/remove/rename 全部接线；'
             '不引用 ql_norflash_*/ql_fat_*（严禁裸 Flash 擦除）',
             'missing=%s raw_flash=%s' % (fs_bad, raw_flash[:6]))

    # P8: the dispatcher is the only boundary into pin/sleep/reset tests.
    # Distinguish the live poll bodies from future constructors and Drop glue.
    pm_writes = ('ql_autosleep_enable_safty', 'ql_sleep_flags_create',
                 'ql_sleep_flags_set', 'ql_sleep_flags_group_delete')
    pwm_writes = ('ql_pwm_config_plus_ex', 'ql_pwm_enable', 'ql_pwm_disable')
    dog = ('ql_machine_wdt_init', 'ql_machine_wdt_feed', 'ql_machine_wdt_stop')
    writes = pm_writes + pwm_writes + dog
    cp = img.find('command_task', 'poll')
    heart = img.find('heartbeat_task', 'poll')
    peer = img.find('peer_task', 'poll')
    gate = img.find_code('4Gate6select')
    vote = img.find_code('4vote4vote')
    wave = img.find_code('11poll_active', '5loops3pwm')
    stall = img.find_code('11poll_active', '6active5stall')
    smoke = img.find_code('periph_demo7cmd_wdt')
    snap = img.find_code('10ec200a_hal2pm13read_snapshot')
    guard = img.find_code('10ec200a_hal2pm14check_firmware')
    disp = img.find_code('periph_demo8dispatch0')
    protected = False
    if snap and guard and disp:
        body, test = img.disasm(snap), img.disasm(guard)
        sites = img.calls(body)
        # The mismatch edge must skip all PM loads, including counters read
        # via base+offset. Stop before ARM literal pool data after the return.
        end = next((i for i in body if i.mnem == 'pop' and 'pc' in i.op), None)
        reads = [i.addr for i in body if end and i.addr < end.addr and i.mnem.startswith('ldr')]
        branch = body[sites[0][0]+2] if sites and sites[0][0]+2 < len(body) else None
        # 55 BETA0905 code/literal words + resolver, each paired with its address.
        bases = img.ldr_values(img.ldr_literals(test))
        length = 56 * 8
        digest = '6e7ed17091aec0b3cbf96ceed638672e88240c4db7602c150045228a16ac2eb7'
        protected = (len(bases) == 1 and sha256(img.bytes_at(bases[0], length)) == digest
                     and length in {v for _, _, v in img.cmp_imms(test)}
                     and len(sites) == 1 and sites[0][2] == img.addr(guard)
                     and branch and branch.mnem == 'bne' and reads
                     and branch.addr < min(reads) and max(reads) < int(branch.op[1:], 0) <= end.addr
                     and {0x06B30564, 0x06BDF3A4, 0x06B32CC5, 0x06B37EBA}
                         <= set(img.ldr_values(img.ldr_literals(body)))
                     and img.addr(snap) in img.call_targets(img.disasm(disp))
                     and all(k in raw for k in (b'PMEnableSleep=', b'blocked_by', b'QSCLK',
                                                b'usb_busy=', b' D2=', b'Unsupported (BETA0905')))
    # Cancelling an active future can only shut down the waveform. The shell
    # also contains the destructor of the entire dispatch future. Verify these
    # cleanup paths separately, never filter ordinary function calls by name.
    cleanup = [n for n in syms if 'drop_glue' in n and
               ('periph_demo8dispatch' in n or '5loops3pwm' in n or '6active5stall' in n)]
    dirty_drop = touches(walk(cleanup), pm_writes + pwm_writes[:2] + dog[:2])
    start = walk(['rust_main', main_poll, heart, peer])
    pre_dispatch = walk([cp], [disp, *cleanup])
    boot_bad = touches(start | pre_dispatch, writes + ('ql_gpio_init', 'ql_gpio_set_level',
                       'ql_eint_register', 'ql_spi_init', 'ql_i2c_init', 'ql_adc_init'))
    bad = []
    for label, owner, required, others in (
        ('vote', vote, pm_writes + ('ql_usb_get_connect_state',), []),
        ('pwm', wave, pwm_writes, []),
        ('stall', stall, dog, [smoke]),
        ('smoke', smoke, dog, [stall]),
    ):
        inside = walk([owner])
        outside = walk([disp], [owner, *others, *cleanup])
        allowed = tuple(n for n in required if n in writes)
        if (not owner or not disp or img.addr(owner) not in graph[img.addr(disp)]
                or touches(inside, required) != list(required) or touches(outside, allowed)):
            bad.append(label)
    # The RTC setter is a separately linked stub. Reject even an address-only
    # reference, and also reject the unsafe #90 bypass of the vote mechanism.
    banned = [n for n in ('ql_rtc_set_time', 'ql_autosleep_enable') if n in syms]
    gated = (cp and heart and peer and gate and disp and img.addr(disp) not in start
             and snap and img.addr(snap) in walk([vote])
             and img.addr(gate) in graph[img.addr(cp)] and not (boot_bad or dirty_drop or bad or banned))
    ck.check(protected and gated,
             'P8 PM 56 条指纹先于读数，启动无写，PM VOTE / LOOP PWM / WDT 独立分支，全局禁 RTC SET',
             'guard=%s boot=%s drop=%s routes=%s banned=%s' % (protected, boot_bad, dirty_drop, bad, banned))

    # P9: command_task polls the REPL port and dispatch is reachable
    ins = img.disasm(cp)
    ts = set(t for (_, _, t) in img.calls(ins))
    timerish = [n for n in syms if 'embassy_time' in n and 'timer' in n]
    # UART and Port3 share RxFuture. Only follow the specific helpers on
    # command_task's RX path, never a ql_uart_read from another task.
    rx = img.find_code('4uart', '8RxFuture', '4poll')
    read = img.find_code('4uart9read_once')
    read_addr = img.addr('ql_uart_read')
    def reaches_read(calls):
        if read_addr in calls:
            return True
        return (read and img.addr(read) in calls and
                read_addr in img.call_targets(img.disasm(read)))

    rx_ok = reaches_read(ts) and (not rx or (img.addr(rx) in ts and
                                             reaches_read(img.call_targets(img.disasm(rx)))))
    req = {
        'callback': img.addr('ql_uart_register_cb'),
        'dispatch': img.addr(disp) if disp else None,
    }
    ck.check(all(a is not None and a in ts for a in req.values()) and rx_ok and timerish,
             'P9 command_task: port3 ql_uart_read + ql_uart_register_cb（超时轮询回退）→ dispatch；Timer 驱动',
             'missing=%s rx=%s timer=%d' % ([k for k, v in req.items() if not v or v not in ts], rx_ok, len(timerish)))

    # P10: BOOT → soft download
    dl = img.addr('enter_download') if 'enter_download' in syms else img.find_addr('enter_download')
    ck.check(dl is not None and dl in reach,
             'P10 BOOT → enter_download（0x07C7F048 magic + cache flush + reset）',
             'enter_download=%s' % (hex(dl) if dl else None))

    # Even release() can cause an immediate switch to the executor. Keep
    # the worker IRQ-enabled and reject the old lock-held wake implementation.
    worker = img.disasm('offload_worker_entry')
    wake = img.find_addr('ec200a_hal', 'WakerSlot', '4wake')
    transfers = ('ql_rtos_semaphore_wait', 'ql_spi_read', 'ql_spi_write', 'ql_spi_write_read',
                 'ql_i2c_write_ext', 'ql_i2c_read_ext_delay')
    calls = img.call_targets(worker)
    ck.check(wake is not None and wake in calls and not any(i.mnem == 'cpsid' for i in worker)
             and all(img.addr(name) in calls for name in transfers)
             and not img.find('embassy_sync', 'AtomicWaker', '4wake'),
             'IRQ2 worker 等待、传输和完成通知在关中断区外，使用 WakerSlot')

    # P11: The ASSERT patch crosses Thumb -> ARM -> Thumb. Check the linked
    # addresses and the BETA0905 prologue independently of the Rust installer.
    patch = img.disasm('periph_assert_patch0', thumb=True, limit=3)
    tramp = img.addr('periph_assert_trampoline')
    ins = img.disasm(tramp, limit=12)
    replay = img.addr('assert_orig') & ~1
    literals = img.ldr_literals(ins)
    # Independently check all three capture sites and the two words replayed
    # by the post-formatter against the literal loads in the startup task.
    hook_values = {0x0683DAFA, 0x0680958C, 0x069497A4, 0x0683DDC4, 0x06B21780, 0x21504113}
    ck.check(hook_values.issubset(rm_vals)
             and img.movw_movt(patch) == [(0, 'ip', tramp)] and patch[-1].mnem == 'bx'
             and patch[-1].op == 'ip' and tramp % 4 == 0
             and img.call_targets(ins) == {img.addr('crash_capture_assert')}
             and any(reg == 'pc' and val == (replay | 1) for _, _, reg, _, val in literals)
             and img.bytes_at(replay, 10) == bytes.fromhex('2de9f04106460f461546')
             and struct.pack('<I', 0x06809597) in img.bytes_at(replay + 10, 10),
             'P11 三处捕获地址、重放字面量、ASSERT 原 10 字节与 Thumb 回跳',
             'trampoline=%#x replay=%#x' % (tramp, replay))

    # Before the first PUSH, switch to an aligned stack in APP .bss. The
    # original SP can be invalid even when the hook code itself is intact.
    push = next((i for i, op in enumerate(ins) if op.mnem == 'push'), -1)
    ck.check(any(i < push and reg == 'sp' and val % 8 == 0
                 and img.addr('__bss_start') + 1024 <= val <= img.addr('__bss_end')
                 for i, _, reg, _, val in literals),
             'P12 ASSERT 首次压栈前切换到 8 字节对齐的独立栈')

    # P13: the only ADC read is timed on both OS and raw clocks. Require its
    # live helper and all other service entries from dispatch, not drop glue.
    services = ['ql_adc_init', 'ql_adc_deinit', 'ql_rtc_get_time', 'ql_rtc_get_ticks',
                'ql_get_powerup_reason', 'ql_get_powerdown_reason']
    targets = img.call_targets(img.disasm(disp)) if disp else set()
    absent = [n for n in services if not touches(targets, (n,))]
    register = img.find_code('8Progress8register')
    if (not register or not stall or sum(t == img.addr(register) for _, _, t in
            img.calls(img.disasm(stall))) != 2 or not peer):
        absent.append('two supervisor slots')
    timed = img.find_code('3adc', '10read_timed')
    clocks = ['ql_rtos_get_systicks', 'ql_rtc_get_ticks']
    if (not timed or img.addr(timed) not in targets or
            [t for _, _, t in img.calls(img.disasm(timed))] !=
            [img.addr(n) for n in clocks + ['ql_adc_read'] + clocks[::-1]]):
        absent.append('timed ADC')
    markers = [b'usage ADC [0|1]', b'single/avg10/max10', b'min10_ms/ticks=', b'invalid readback', b'elapsed_5ms_ticks=',
               b'once per boot', b'init and feed OK, stop requested', b'RNG PCG32', b'STATUS periph_demo',
               b'raw_start=', b'raw_end=', b'elapsed_rtc_ticks=', b'LOOP GPIO', b'LOOP PWM', b'LOOP UART',
               b'LOOP SPI', b'PM VOTE', b'WDT STALL CONFIRM', b'window 3 missing=2', b'cancel flush reuse']
    absent.extend(m.decode('ascii') for m in markers if m not in raw)
    ck.check(not absent,
             'P13 ADC 双时基、RTC #111、RNG、四路环回、WDT 单次保护与双任务确认',
             'missing=%s' % absent)


def checks_net_demo(img, ck):
    ck.emit('')
    ck.emit('--- N. net_demo: 4G flow (SIM/reg/PDP/IP+DNS) + sync worker + async reactor + shell (zero-alloc) ---')
    raw = img.raw
    rodata_off = img.addr('__rodata_start') - BASE
    rodata_end = img.addr('__rodata_end') - BASE
    rodata = raw[rodata_off:rodata_end]
    syms = img.syms

    # Rust code in this image is ARM state; large async state machines contain
    # inline jump tables, so use Capstone with skipdata over each function's
    # whole [addr, addr+size) range instead of the linear Image.disasm().
    a2n = {}
    for n, (a, _s, ty) in syms.items():
        if ty in 'tT' and a not in a2n:
            a2n[a] = n

    def short(n):
        for pre in ('Cs9nhIBS9aDcC_', 'Csc0ynso5bV2c_', 'CsiDoxKphApUE_', 'Csb8xGvHX81Kb_',
                    'CshxtmjPmi4E7_', 'CsjGK9tF3e2C0_', 'Cs4Lpcm5FPZ7h_'):
            n = n.replace(pre, '')
        return n.replace('_R', 'R')

    _cs = capstone.Cs(capstone.CS_ARCH_ARM, capstone.CS_MODE_ARM)
    _cs.skipdata = True

    def full(name):
        a = img.addr(name)
        sz = img.size(name)
        return [Insn(i.address, i.mnemonic, i.op_str)
                for i in _cs.disasm(raw[a - BASE:a - BASE + sz], a)]

    def cnames(ins):
        ts = set(t for (_, _, t) in Image.calls(ins)) | set(t for (_, _, t) in Image.branches(ins))
        out = set()
        for t in ts:
            nm = a2n.get(t)
            if nm:
                out.add(short(nm))
        return out

    def find1(sub):
        for n in syms:
            if sub in n and syms[n][2] in 'tT':
                return n
        return None

    def has(names, sub):
        return any(sub in c for c in names)

    def with_helpers(ins, *fragments):
        # LTO can outline helpers. Follow only named direct edges from this
        # caller, never unrelated copies of the helper or async drop glue.
        names = cnames(ins)
        for _, _, t in Image.calls(ins) + Image.branches(ins):
            name = a2n.get(t, '')
            if 'drop_glue' not in name and any(k in name for k in fragments):
                names.update(cnames(full(name)))
        return names

    # N0: shared cross-thread timer wake protocol (ARMED_WAIT; same runtime as
    # embassy_demo/os_demo; net_demo's heartbeat/shell/with_timeout rely on it)
    checks_rt_wake(img, ck, 'N0')

    # N1: zero allocation + no bare WFE/WFI
    bad = [n for n in syms if any(k in n for k in (
        '__rust_alloc', '__rust_dealloc', '__rust_realloc', 'GlobalAlloc', 'LlffHeap',
        'alloc3fmt', '5alloc', 'raw_vec', '__rdl_', 'handle_alloc_error'))]
    wfe = 0
    for _n, ins2 in img.text_disasm():
        wfe += sum(1 for i in ins2 if i.mnem in ('wfe', 'wfi'))
    ck.check(not bad and wfe == 0,
             'N1 net_demo 零分配：无 alloc/GlobalAlloc/LlffHeap 符号；全镜像无 WFE/WFI',
             'alloc_syms=%s wfe=%d' % (bad[:6], wfe))

    # N2: rust_main boot flow: port open/gate, net init, SIM/reg/dial, thread
    # spawns (background worker + reactor) and embassy::run.
    rm, _ = startup(img, ck, 'net_demo')
    worker = img.find_code('net_demo', '13net_bg_worker')
    rm_calls = cnames(rm)
    rm_vals = [v for (_, _, _, _, v) in img.ldr_literals(rm)]
    need_rm = ['ql_uart_open', 'ec200a_hal3net4init', 'Modem10sim_status', 'Modem14network_status',
               'ql_nw_wait_register', 'Modem16read_default_apn', 'Modem15start_data_call',
               'Task5spawn', 'embassy3run']
    miss_rm = [k for k in need_rm if not has(rm_calls, k)]
    if has(rm_calls, 'stop_data_call') or sum('Modem15start_data_call' in a2n.get(t, '')
                                             for _, _, t in Image.calls(rm)) != 1:
        miss_rm.append('one initial PDP activation without stop')

    def saddr(sub):
        o = raw.find(sub)
        return BASE + o if o >= 0 else None

    spawn_calls = sum(1 for (_, _, t) in Image.calls(rm) if 'Task5spawn' in (a2n.get(t) or ''))
    want = {
        'gate': GATE_ADDR,
        'bg_entry': worker_trampoline(img, 'net_demo', worker),
        'reactor_entry': img.addr('net_reactor_entry'),
        'name_bg': saddr(b'net_bg\x00'),
        'name_reactor': saddr(b'net_reactor\x00'),
        'boot_str': saddr(b'net demo: boot'),
    }
    lit_ok = all(v is not None and v in rm_vals for v in want.values()) and \
        any(0x07C7F100 <= v < 0x07C7F120 for v in rm_vals)
    ck.check(not miss_rm and lit_ok and spawn_calls == 2,
             'N2 rust_main 启动流程: ql_uart_open + ec200a_hal::net::init + Modem SIM/驻网/APN/拨号'
             ' + ql_nw_wait_register + 2×Task::spawn（net_bg / net_reactor）+ embassy::run',
             'missing=%s lits=%s spawn_calls=%d' % (miss_rm, lit_ok, spawn_calls))

    # N3: both stacks are now explicit arguments to the same spawn helper.
    tasks = set()
    for k, _, t in Image.calls(rm):
        name = a2n.get(t, '')
        if '4Task5spawn' not in name or not has(cnames(full(name)), 'ql_rtos_task_create'):
            continue
        args = rm[max(0, k - 8):k]
        entry = [v for _, _, r, _, v in img.ldr_literals(args) if r == 'r0']
        imm = {r: v for _, r, v in Image.mov_imms(args)}
        if entry:
            tasks.add((entry[-1], imm.get('r1'), imm.get('r2')))
    ck.check(tasks == {(want['bg_entry'], 0x8000, 100), (want['reactor_entry'], 0x3000, 101)},
             'N3 Task::spawn → ql_rtos_task_create，net_bg 32 KiB/prio 100，reactor 12 KiB/prio 101',
             'tasks=%s' % tasks)

    # N4: background ThreadX worker: resolve + blocking sync TCP GET + dial retry
    bg = full(worker) if worker else []
    bg_calls = with_helpers(bg, '9TcpStream7connect', 'Modem14stop_data_call')
    need_bg = ['Modem16read_default_apn', 'ql_stop_data_call', 'Modem15start_data_call',
               'sync10resolve_v4', 'lwip6socket', 'lwip15set_nonblocking', 'lwip13connect_start',
               'lwip13connect_check', 'lwip13send_nonblock', 'lwip13recv_nonblock',
               'lwip16wait_ready_since', 'lwip8close_fd', 'ql_rtos_task_sleep_ms']
    miss_bg = [k for k in need_bg if not has(bg_calls, k)]
    req_ok = b'GET / HTTP/1.0\r\nHost: ' in raw and b'\r\nUser-Agent: ec200a-net/1\r\n\r\n' in raw
    ck.check(not miss_bg and req_ok,
             'N4 net_bg_worker（同步路径, 后台 ThreadX 线程）: resolve_v4 → TcpStream::connect（非阻塞 connect + '
             'select/getTcpState）→ send/recv（select 分片）→ close；DIAL 重试；HTTP/1.0 GET 请求字面量存在',
             'missing=%s req=%s' % (miss_bg, req_ok))

    # N5: async reactor + async TCP path
    reactor_ok = 'net_reactor_entry' in syms
    rcalls = with_helpers(full('net_reactor_entry'), '4Task8sleep_ms') if reactor_ok else set()
    need_r = ['lwip_select', 'ql_get_soc_errno', 'ql_rtos_task_sleep_ms', 'lock_slots']
    miss_r = [k for k in need_r if not has(rcalls, k)]
    disp = find1('dispatch_line0B3_')
    dcalls = with_helpers(full(disp), '14AsyncTcpStream7connect', '14AsyncTcpStream13connect_inner',
                           '14AsyncTcpStream4read', '5Write9write_all') if disp else set()
    # PROXY also uses short writes. LTO now shares the write future with
    # write_all. Follow that exact extra edge, never an unrelated send stub.
    for _, _, target in Image.calls(full(disp)) if disp else []:
        name = a2n.get(target, '')
        if ('14AsyncTcpStream' in name and '5Write9write_all' in name and 'drop_glue' not in name):
            dcalls.update(with_helpers(full(name), '14AsyncTcpStream5write'))
    dtxt = ' '.join(sorted(dcalls))
    async_ev = {
        'connect': 'AsyncTcpStream7connect' in dtxt or 'AsyncTcpStream13connect_inner' in dtxt,
        'read': 'AsyncTcpStream4read' in dtxt,
        'write': 'embedded_io_async5Write' in dtxt,
        'timeout': 'TimeoutFuture' in dtxt or 'with_timeout' in dtxt,
        'ready': 'ReadyFuture' in dtxt,
        'lwip_connect': 'lwip13connect_start' in dtxt and 'lwip13connect_check' in dtxt,
        'lwip_rw': 'lwip13recv_nonblock' in dtxt and 'lwip13send_nonblock' in dtxt,
        'enter_download': 'enter_download' in dtxt,
        'request': 'build_request' in dtxt,
    }
    async_ok = all(async_ev.values())
    ck.check(reactor_ok and not miss_r and disp is not None and async_ok,
             'N5 异步路径: net_reactor_entry 调 lwip_select/ql_get_soc_errno（20 ms 分片 + 槽锁）；'
             'dispatch_line → AsyncTcpStream connect/read/write_all + with_timeout + ReadyFuture + lwip connect/recv/send',
             'reactor=%s missing=%s async=%s' % (reactor_ok, miss_r, {k: v for k, v in async_ev.items() if not v}))

    # N6: heartbeat + shell tasks, strings of the full command set
    hb = img.find('heartbeat_task', 'poll')
    sh = img.find('shell_task', 'poll')
    hbc = cnames(full(hb)) if hb else set()
    shc = cnames(full(sh)) if sh else set()
    hb_ok = has(hbc, 'Timer') and has(hbc, 'Line4send')
    sh_ok = (has(shc, 'ql_uart_get_rx_data_len') and has(shc, 'ql_uart_read')
             and has(shc, 'Timer') and has(shc, 'dispatch_line') and has(shc, 'Line4send'))
    strings = [b'net demo: boot', b'net: sim status=', b'net: wait_register err=', b'net: registered',
               b'net: registration wait timeout', b'net: dial apn="', b'net: dial ok ip=',
               b'net: dial failed rc=', b'net: shell ready', b'net alive #', b'net status: ',
               b'reg_a=', b'reg_b=', b'dns ', b' -> ', b'sync ', b'async ', b'resp="', b'PONG\r\n',
               b'ERR commands: ', b'PING STATUS INFO CELL NITZ PWR USBNET [MODE 1|3|OPEN|CLOSE] ',
               b'DNS SYNC ASYNC HTTPS HTTPS_ASYNC HTTPS_INSECURE [host] LISTEN [LAN [port]] DIAL BOOT',
               b'EVENTS SMS [READ|SEND|WATCH] NV [READ]', b'EVENTS registered=', b'SMS WATCH ON',
               b'SMS READ index=', b'SMS SEND ', b' CPMS', b' crc32=0x', b'rust_ab_test:2',
               b'LISTEN LAN 0.0.0.0:', b'EC200A peer=', b'HTTP/1.0 200 OK', b'Content-Length: ',
               b'CELL', b' neighbors=', b' RTC=', b'PWR VBAT=', b' worktype=', b' status=',
               b'INFO IMEI=', b' ICCID=', b' IMSI=', b' CSQ=', b' RSRP(dBm)=', b' RSRQ(dB)=', b' SINR(raw)=',
               b'LISTEN sync OK', b'LISTEN async OK', b':443 heap_before=', b' heap_after=', b'TLS1.2 verified ',
               b'GET / HTTP/1.0\r\nHost: ', b'\r\nUser-Agent: ec200a-net/1\r\n\r\n',
               b'example.com', b'net_bg\x00', b'net_reactor\x00']
    miss_s = [s for s in strings if s not in raw]
    ck.check(hb is not None and sh is not None and hb_ok and sh_ok and not miss_s,
             'N6 heartbeat/shell 任务: 心跳 Timer+Line；shell 轮询 ql_uart_get_rx_data_len/read → dispatch_line；'
             '全部诊断/命令/HTTP 字符串就位',
             'hb=%s shell=%s missing_strings=%s' % (hb_ok, sh_ok, [x[:28] for x in miss_s[:5]]))

    # N7: FFI wiring map (each net/lwIP stub called from the expected helper)
    pairs = [
        ('Modem10sim_status', 'ql_sim_get_card_status'),
        ('Modem14network_status', 'ql_nw_get_reg_status'),
        ('Modem16read_default_apn', 'ql_nw_get_apn'),
        # LTO can inline the only stop call into manual DIAL, checked in N4.
        ('Modem15start_data_call', 'ql_start_data_call'),
        ('Modem15query_data_call', 'ql_get_data_call_info'),
        ('lwip6socket', 'lwip_socket'),
        ('lwip15set_nonblocking', 'lwip_fcntl'),
        ('lwip13connect_start', 'lwip_connect'),
        ('lwip13connect_check', 'lwip_getTcpState'),
        ('lwip13connect_check', 'lwip8so_error'),
        ('lwip13send_nonblock', 'lwip_send'),
        ('lwip13recv_nonblock', 'lwip_recv'),
        ('lwip8close_fd', 'lwip_close'),
        ('lwip16wait_ready_since', 'lwip_select'),
        ('sync10resolve_v4', 'lwip_getaddrinfo'),
        ('sync10resolve_v4', 'lwip_getaddrinfo_with_pcid'),
        ('sync10resolve_v4', 'lwip_freeaddrinfo'),
        ('sync10resolve_v4', 'netif_get_default_nw'),
        ('lwip8so_error', 'lwip_getsockopt'),
        ('lwip8so_error', 'ql_get_soc_errno'),
    ]
    bad_pairs = []
    for fsub, tsub in pairs:
        fn = find1(fsub)
        if not fn or not has(cnames(full(fn)), tsub):
            bad_pairs.append('%s->%s' % (fsub, tsub))
    ck.check(not bad_pairs,
             'N7 网络 FFI 接线: Modem(SIM/驻网/APN/拨号/信息) + lwip(socket/fcntl/connect/getTcpState/send/recv/'
             'close/select) + connect_check→getTcpState 和 so_error→getsockopt/errno'
             ' + resolve(getaddrinfo/_with_pcid/freeaddrinfo/netif_get_default_nw)',
             'bad=%s' % bad_pairs)

    # N8: ASYNC deadlock regression diagnostics and reactor liveness contract.
    # The write-only snapshot bug made select_fds see no fd; these markers keep
    # the stage-by-stage ASYNC trace and the reactor heartbeat counter present
    # in the image so a field hang is immediately attributable.
    diag = (b'[async] 1:parse', b'[async] 2:dns', b'[async] 3:reactor',
            b'[async] 4:socket', b'[async] 5:connect', b'[async] 6:send',
            b'[async] 7:recv', b'[async] 8:done', b' reactor=')
    diag_missing = [x.decode('latin-1') for x in diag if x not in raw]
    ck.check(not diag_missing and has(rcalls, 'ql_rtos_task_sleep_ms'),
             'N8 ASYNC 诊断与 reactor 活性：1:parse→8:done 阶段日志 + net alive 的 reactor= 计数；'
             'reactor 每次 select 后显式 sleep 让出（写等待 fd 不错位）',
             'missing=%s sleep=%s' % (diag_missing, has(rcalls, 'ql_rtos_task_sleep_ms')))

    # N9: follow both listener paths to a shared nonblocking accept helper.
    info = with_helpers(bg, '10Identifier4read')
    async_accept = with_helpers(full(disp), '16AsyncTcpListener6accept', '16AsyncTcpListener4bind') if disp else set()
    accept = find1('11TcpListener13try_accept_fd')
    acalls = cnames(full(accept)) if accept else set()
    missing = [k for k in ('ql_dev_get_imei', 'ql_sim_get_iccid', 'ql_sim_get_imsi',
                            'ql_nw_get_csq', 'ql_nw_get_signal_strength') if not has(info, k)]
    for path in (bg_calls, async_accept):
        missing.extend(k for k in ('11TcpListener4bind', '11TcpListener6listen',
                                    '11TcpListener13try_accept_fd') if not has(path, k))
    missing.extend(k for k in ('16AsyncTcpListener6accept', '14AsyncTcpStream7from_fd',
                                'ReadyFuture10unregister') if not has(async_accept, k))
    missing.extend(k for k in ('lwip_accept', 'ql_get_soc_errno', 'lwip15set_nonblocking',
                                'lwip8close_fd') if not has(acalls, k))
    for helper, stub in [('11TcpListener4bind', 'lwip_bind'), ('11TcpListener6listen', 'lwip_listen')]:
        name = find1(helper)
        if not name or not has(cnames(full(name)), stub):
            missing.append(stub)
    ck.check(not missing, 'N9 INFO 五项查询、同步/异步 bind/listen/accept、非阻塞子连接与取消清理',
             'missing=%s' % missing)

    # N10: both sync modes and the async future share Session::new/step.
    # Require the actual call edges, not just unrelated symbols in the ELF.
    def body(fragment):
        name = img.find_code(fragment)
        return full(name) if name else []

    runner = body('9run_https')
    https = img.find_code('9https_get')
    hi = full(https) if https else []
    setup, step = body('7Session3new'), body('7Session4step')
    sync_tls = with_helpers(hi, '9TlsStream5drive')
    async_tls = with_helpers(runner, '14AsyncTlsStream5drive')
    hc = sync_tls | cnames(setup) | cnames(step)
    need = ['mbedtls_' + k for k in (
        'entropy_init', 'ctr_drbg_init', 'ctr_drbg_seed', 'x509_crt_init', 'x509_crt_parse',
        'ssl_config_init', 'ssl_init', 'ssl_config_defaults', 'ssl_conf_min_version',
        'ssl_conf_max_version', 'ssl_conf_rng', 'ssl_conf_authmode', 'ssl_conf_ca_chain',
        'ssl_setup', 'ssl_set_hostname', 'ssl_set_bio', 'ssl_handshake', 'ssl_get_verify_result',
        'ssl_write', 'ssl_read')]
    missing = [k for k in need + ['lwip16wait_ready_since', '9TcpStream7connect', '13build_request']
               if not has(hc, k)]
    for mode, path, required in [('sync', sync_tls, '9TlsStream5drive'),
                                 ('async', async_tls, '14AsyncTlsStream5drive')]:
        missing.extend(mode + ':' + k for k in ('7Session3new', '7Session4step', required, '13build_request')
                       if not has(path, k))
    missing.extend(k for k in ('14AsyncTcpStream7connect', 'ReadyFuture', 'ql_rtos_semaphore_wait')
                   if not has(async_tls, k))
    # On the verified branch authmode follows ca_chain with r1=2. LTO
    # may use a saved register to merge it with the explicit lab mode.
    def sites(ins, fn):
        return [k for k, _, t in Image.calls(ins) if a2n.get(t, '').split('Thunk_')[-1] == fn]

    for bound in ('min', 'max'):
        fn = 'mbedtls_ssl_conf_' + bound + '_version'
        at = sites(setup, fn)
        if len(at) != 1 or not {('r1', 3), ('r2', 3)} <= {
                (r, v) for _, r, v in Image.mov_imms(setup[max(0, at[0]-3):at[0]])}:
            missing.append(fn + ' args')
    ca = sites(setup, 'mbedtls_ssl_conf_ca_chain')
    auth = sites(setup, 'mbedtls_ssl_conf_authmode')
    args = {}
    if len(ca) == len(auth) == 1 and 0 < auth[0] - ca[0] <= 6:
        for i in setup[ca[0]+1:auth[0]]:
            if i.mnem != 'mov':
                args.clear()
                break
            dst, src = i.op.split(', ')
            args[dst] = int(src[1:], 0) if src.startswith('#') else args.get(src)
    if args.get('r1') != 2:
        missing.append('required auth after ca_chain')
    refs = {v for _, _, _, _, v in img.ldr_literals(setup)}
    for name in ('mbedtls_entropy_func', 'mbedtls_ctr_drbg_random'):
        if name not in syms or (img.addr(name) | 1) not in refs:  # Thumb stub
            missing.append(name)
    for sub, call in [('3tls8bio_send', 'lwip13send_nonblock'), ('3tls8bio_recv', 'lwip13recv_nonblock')]:
        name = find1(sub)
        if not name or img.addr(name) not in refs or not has(cnames(full(name)), call):
            missing.append(sub)
    samples = [a2n.get(t, '').split('Thunk_')[-1] for _, _, t in Image.calls(runner)]
    heap = 'ql_rtos_get_free_heap_size'
    order = [n for n in samples if n in (heap, https) or '7Session3new' in n or '14AsyncTlsStream5drive' in n]
    roots = (ROOT / 'examples/net_demo/src/demo-roots.pem').read_bytes().replace(b'\r\n', b'\n')
    roots_addr = saddr(b'-----BEGIN CERTIFICATE-----')
    # One literal for verified sync, one for async. Check the actual bundle
    # at that address independently of the source checkout's newline style.
    bundle_ok = (roots_addr is not None and sum(v == roots_addr for *_, v in img.ldr_literals(runner)) == 2
                 and raw[roots_addr-BASE:].split(b'\0', 1)[0].replace(b'\r\n', b'\n') == roots)
    bracketed = (has(bg_calls, '9run_https') and order.count(heap) == 2 and order.count(https) == 2
                 and order[0] == order[-1] == heap and has(order, '7Session3new'))
    ck.check(not missing and bracketed and bundle_ok
             and roots.count(b'-----BEGIN CERTIFICATE-----') == 19,
             'N10 同步和异步 TLS 1.2 共用认证、19 张根、BIO 与握手读写，两次堆采样包围请求',
             'missing=%s bracketed=%s bundle=%s' % (missing, bracketed, bundle_ok))

    # N11: include tail calls (the last free can jump via a linker thunk).
    def callees(name):
        if not name:
            return []
        ins = full(name)
        return [a2n[t].split('Thunk_')[-1] for _, _, t in sorted(Image.calls(ins) + Image.branches(ins))
                if t in a2n]

    drop = img.find('3tls', '7Session', '4Drop4drop')
    stream_drop = img.find('drop_glue', '3tls9TlsStream')
    teardown = [k for k in callees(drop) if k.startswith('mbedtls_')]
    expected = ['mbedtls_' + k for k in ('ssl_close_notify', 'ssl_free', 'ssl_config_free',
                                          'x509_crt_free', 'ctr_drbg_free', 'entropy_free')]
    release = callees(stream_drop)
    ck.check(teardown == expected and drop in callees(https) and stream_drop in callees(https)
             and drop in release and has(release[release.index(drop)+1:], 'lwip8close_fd'),
             'N11 HTTPS 错误回滚与正常 Drop 共用五个逆序 free，随后关闭 TCP',
             'teardown=%s stream_drop=%s' % (teardown, release))

    # Release the session before the async slot and socket. LLVM merges
    # identical stream/listener close glue, so inspect the callee's body.
    async_drop = img.find('drop_glue', '3tls14AsyncTlsStreamE')
    cleanup = callees(async_drop)
    tail = cleanup[cleanup.index(drop)+1:] if drop in cleanup else []
    close = tail + [k for name in tail if 'drop_glue' in name and name in syms for k in callees(name)]
    hs, verify = sites(step, 'mbedtls_ssl_handshake'), sites(step, 'mbedtls_ssl_get_verify_result')
    failed = False
    if len(hs) == len(verify) == 1:
        # cmn r0,#0x2700; beq <read flags> before the generic rc<0 path.
        for k in range(hs[0]+1, verify[0]-1):
            cmp, branch = step[k:k+2]
            if cmp.mnem == 'cmn' and cmp.op.endswith('#0x2700') and branch.mnem == 'beq':
                failed = int(branch.op[1:], 0) in {i.addr for i in step[verify[0]-2:verify[0]+1]}
    markers = (b' verify_flags=0x', b' BADCERT_NOT_TRUSTED', b' CN_MISMATCH', b' BAD_MD',
               b' EXPIRED', b'WARNING HTTPS_INSECURE', b'TLS1.2 UNVERIFIED ')
    release_order = [k.split('async_io')[-1] if 'release_slot' in k else k.split('lwip')[-1]
                     for k in close if 'release_slot' in k or 'lwip8close_fd' in k]
    ck.check(failed and all(m in raw for m in markers) and has(async_tls, '3tls14AsyncTlsStreamE')
             and release_order == ['12release_slot', '8close_fd'],
             'N12 握手 -0x2700 读取验证位，手动跳过有告警，异步析构依次释放会话、槽和 fd',
             'verify_branch=%s async_close=%s' % (failed, close))

    # Only the on-demand worker may reach USBNET. In particular neither
    # startup nor either read method may call the setter.
    onchip = with_helpers(bg, '6onchip4cell', '6onchip6usbnet')
    query, setter = body('6usbnet5query'), body('6usbnet3set')
    calls = with_helpers(query, '6usbnet4send')
    writes = with_helpers(setter, '6usbnet4send')
    need = ('ql_nw_get_operator_name', 'ql_nw_get_cell_info', 'ql_nw_get_nitz_time_info',
            'ql_rtc_get_time', 'ql_get_battery_vol', 'ql_get_powerup_reason', 'ql_get_powerdown_reason',
            '6onchip6usbnet', '6usbnet5query', '6usbnet3set')
    missing = [k for k in need if not has(onchip, k)]
    for path in (calls, writes):
        if not has(path, 'ql_atcmd_send_sync'):
            missing.append('ql_atcmd_send_sync')
    if not has(calls, 'ql_atcmd_get_para_value_str') or has(calls, '6usbnet3set'):
        missing.append('read-only AT query')
    forbidden = ('usbnet', 'ql_atcmd_send_sync', 'lwip_listen', 'ql_rtc_set_time')
    boot = [k for k in rm_calls if any(name in k for name in forbidden)]
    # Reject indirect startup paths through outlined helpers as well. Check
    # all incoming direct and tail calls for the worker and both AT paths.
    allowed = {'6onchip6usbnet': ('net_bg_worker',),
               '10run_status': ('net_bg_worker',),
               '6usbnet3set': ('6onchip6usbnet',), '6usbnet5query': ('6onchip6usbnet',),
               '6usbnet4send': ('6usbnet3set', '6usbnet5query'),
               'ql_atcmd_send_sync': ('6usbnet4send',),
               'ql_atcmd_get_para_value_str': ('6usbnet5query',)}
    for caller, (_, size, ty) in syms.items():
        if ty not in 'tT' or not size or 'Thunk' in caller:
            continue
        for callee in cnames(full(caller)):
            for sub, owners in allowed.items():
                if sub in callee and not any(owner in caller for owner in owners):
                    boot.append((caller, sub))
    commands = (b'AT+QCFG="usbnet"', b'AT+QCFG="usbnet",1', b'AT+QCFG="usbnet",3',
                b'AT+QNETDEVCTL?', b'AT+QNETDEVCTL=1,1,1', b'AT+QNETDEVCTL=0,1,1')
    missing.extend(c for c in commands if c + b'\r\n\0' not in raw)
    status = img.find_code('net_demo', '10run_status')
    live = cnames(full(status)) if status else set()
    if (not has(cnames(bg), '10run_status') or b'online=? pdp_err=' not in raw
            or not all(has(live, k) for k in ('Modem10sim_status', 'Modem14network_status', 'Modem15query_data_call'))):
        missing.append('STATUS on net_bg with live SIM, registration and PDP')
    ck.check(not missing and not boot, 'N13 蜂窝、电源、RTC 与 STATUS 实时 PDP 查询，USBNET 指令与启动边界',
             'missing=%s boot=%s' % (missing, boot))

    # Registration is single-slot. Check the actual callback literal loaded
    # into r0 for each call. Check every outgoing branch in the small callback
    # bodies, including tail calls. There is only one allowed indirect edge:
    # Waker::wake via the vtable after the slot lock has restored CPSR.
    callbacks = {'ec200a_pdp_event': 'ql_wan_start',
                 'ec200a_nw_event': 'ql_nw_add_event_handler',
                 'ec200a_sim_event': 'ql_sim_add_event_handler',
                 'ec200a_sms_event': 'ql_sms_add_event_handler'}
    errors = []
    for cb, registration in callbacks.items():
        sites = [k for k, _, t in Image.calls(rm) if registration == a2n.get(t)]
        if (len(sites) != 1 or cb not in syms or not any(
                r == 'r0' and v == img.addr(cb) for _, _, r, _, v in
                img.ldr_literals(rm[max(0, sites[0]-5):sites[0]]))):
            errors.append(registration)

    enqueue = find1('6events7enqueue')
    wake = find1('9WakerSlot4wake')
    take = img.find_code('CriticalSectionRawMutex', 'Waker', '4take')
    branch = re.compile(r'^b(?:lx|x|l)?(?:eq|ne|cs|hs|cc|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le)?$')
    for name, allowed_target in [*((cb, enqueue) for cb in callbacks),
                                 (enqueue, wake), (wake, take), (take, None)]:
        if not name or name not in syms:
            errors.append('missing callback/helper')
            continue
        start = img.addr(name)
        end = start + img.size(name)
        edges, indirect, masks = [], [], []
        for i in full(name):
            if i.mnem == 'cpsid' or (i.mnem == 'msr' and i.op.startswith('cpsr_c')):
                masks.append(i.mnem)
            if i.mnem.startswith(('ldr', 'mov', 'add')) and i.op.startswith('pc,'):
                errors.append('computed PC at %#x' % i.addr)
            if not branch.match(i.mnem):
                continue
            if i.op.startswith('#'):
                addr = int(i.op[1:], 0) & ~1
                if not start <= addr < end or i.mnem in ('bl', 'blx'):
                    edges.append(a2n.get(addr, hex(addr)))
                    if name == enqueue and masks != ['cpsid', 'msr']:
                        errors.append('wake before IRQ restore')
            elif i.op != 'lr' or not i.mnem.startswith('bx'):
                indirect.append(i.addr)
                if name == wake and edges != [take]:
                    errors.append('indirect wake before slot take')
        expected = [allowed_target] if allowed_target else []
        if (edges != expected or len(indirect) != int(name == wake)
                or masks != (['cpsid', 'msr'] if name in (enqueue, take) else [])):
            errors.append((name, edges, indirect, masks))
    poll = img.find('event_task_task', '4poll')
    if not poll or not has(cnames(full(poll)), 'try_recv_event') or img.addr(poll) not in rm_vals:
        errors.append('event consumer')
    ck.check(not errors, 'N14 四个静态回调仅入队 → 恢复 IRQ → WakerSlot::wake，任务异步消费',
             'errors=%s' % errors)

    # SMS and NV side effects belong exclusively to explicit worker jobs.
    # Require both directions of the edges, including any direct tail calls.
    # Check every edge across the isolated stack frames and reject any
    # other caller of the mutating primitives, including direct tail jumps.
    sms = '11diagnostics7sms_job'
    info = '11diagnostics8sms_info'
    read = '11diagnostics8read_sms'
    pdu = '3net3sms4read'
    nv = '11diagnostics6nv_job'
    verify = '11diagnostics12verify_saved'
    required = {
        'net_bg_worker': (sms, nv),
        sms: (info, read, 'ql_get_sms_msg_mode', 'ql_set_sms_msg_mode', 'ql_sms_send_pdu_msg'),
        info: ('ql_sms_get_msg_status', 'ql_get_sms_center_address', 'ql_get_sms_save_location_and_nums'),
        read: (pdu,),
        pdu: ('ql_search_sms_pdu_message', 'ql_get_sms_msg_mode', 'ql_set_sms_msg_mode'),
        nv: ('7NvStore4save', '7NvStore4load', verify),
        verify: ('7NvStore4load',),
    }
    missing = set()
    owners = {}
    for parent, children in required.items():
        calls = cnames(body(parent))
        for child in children:
            if not has(calls, child):
                missing.add(parent + ' -> ' + child)
            owners.setdefault(child, []).append(parent)
    for stub in ('quectel_nv_fat_read_file', 'quectel_nv_fat_write_file', 'quectel_nv_fat_file_is_exist'):
        if stub not in syms:
            missing.add(stub)
    owners.update({'quectel_nv_fat_write_file': ('7NvStore4save',),
                   'quectel_nv_fat_read_file': ('7NvStore4read',),
                   'ql_stop_data_call': ('net_bg_worker', 'Modem14stop_data_call'),
                   'Modem14stop_data_call': ('net_bg_worker',)})
    unexpected = [k for k in ('ql_sms_delete_msg', 'quectel_nv_fat_delete_file') if k in syms]
    netmgr_prefix = '10ec200a_hal3net6netmgr'
    netmgr_callers = []
    for caller, (_, size, ty) in syms.items():
        if ty not in 'tT' or not size or 'Thunk' in caller:
            continue
        for callee in cnames(full(caller)):
            if netmgr_prefix in callee and netmgr_prefix not in caller:
                if caller != disp or not callee.endswith(('6netmgr8firewall', '6netmgr12netstat_into')):
                    netmgr_callers.append((caller, callee))
            for sub, allowed in owners.items():
                if sub in callee and not any(owner in caller for owner in allowed):
                    unexpected.append((caller, sub))
    ck.check(not missing and not unexpected, 'N15 短信、NV 写入与停拨限后台命令，无删除入口',
             'missing=%s unexpected=%s' % (sorted(missing), unexpected))

    # N16: check the compiled BETA0905 probe table, explicit entry points,
    # foreign read primitive and the bounded table walk. Stores to the Rust
    # snapshot/stack are expected. Audit the sole unsafe boundary separately.
    problems = netmgr_callers
    netmgr = {n for n in a2n.values() if netmgr_prefix in n and 'Thunk' not in n}
    guard, load, table, dump, stats = [img.find_code(netmgr_prefix, part) for part in
        ('14check_firmware', '4word', '12sample_table', '8firewall', '12netstat_into')]
    if not all((guard, load, table, dump, stats, disp)):
        problems.append('missing netmgr symbols')
    else:
        probes = [(RESOLVER_SLOT, RESOLVER_EXPECT), (0x0664447C, 0xF04F0005),
                  (0x066444C8, 0x06B52138), (0x066444D0, 0x06ED1F28),
                  (0x0658B588, 0x06CC5D8C), (0x0658BB04, 0x06CC5EB0), (0x065873A8, 0x06CB74E8),
                  (0x066226B8, 0x06D7A460), (0x06B3475C, 0x06D7A3B8),
                  (0x06B34768, 0x06D7A408), (0x06B343A0, 0x06D7A458)]
        expected = b''.join(struct.pack('<II', *item) for item in probes)

        def literals(n):
            return set(img.ldr_values(img.ldr_literals(full(n))))

        def limits(n):
            return {v for _, _, v in Image.cmp_imms(full(n))}

        if (expected not in rodata or BASE + raw.find(expected) not in literals(guard)
                or len(expected) not in limits(guard) or load not in callees(guard)):
            problems.append('fingerprint')
        if [(i.mnem, i.op) for i in full(load) if i.mnem not in ('push', 'pop', 'mov', 'bx')] != [
                ('ldr', 'r0, [r0]')]:
            problems.append('foreign read')
        if (not {0x06B52138, 0x06ED1F28} <= literals(table) or not {28, 448} <= limits(table)
                or callees(dump).count(table) < 2 or load not in callees(table)):
            problems.append('table bounds or resampling')
        # LLVM derives ETH from USB+0x124 and the other two driver blocks
        # from USB_STATS. Verify the slot stride, names and input pointers too.
        constants = [int(i.op.split('#')[-1], 0) for i in full(stats)
                     if i.mnem in ('movw', 'add') and '#' in i.op]
        if (not {0x06CC5D8C, 0x06CB74E8, 0x06D7A3B8} <= literals(stats)
                or not {0x6370, 0x7465, 0x776E, 0x95D9, 0xD319, 0x50, 0xA0} <= set(constants)
                or constants.count(0x124) < 2 or 32 * 28 not in limits(stats)):
            problems.append('netif identity, stride or counter base')
        for entry in (dump, stats):
            if callees(entry)[:1] != [guard] or entry not in callees(disp):
                problems.append(('unguarded or unreachable', entry))
        for name in netmgr:
            ins = full(name)
            if Image.call_targets(ins) - a2n.keys():
                problems.append((name, 'unknown call'))
            for i in ins:
                if i.mnem.startswith(('blx', 'cps')) or (i.mnem == 'bx' and i.op != 'lr'):
                    problems.append((name, i.mnem))
            for target in callees(name):
                if target not in netmgr and target != 'memcmp' and not target.startswith(('__aeabi_memcpy', '__aeabi_memclr')):
                    problems.append((name, target))
    source = (ROOT / 'crates/ec200a-hal/src/net/netmgr.rs').read_text(encoding='utf-8')
    code = re.sub(r'//.*', '', source)
    if len(re.findall(r'\bunsafe\b', code)) != 1 or not re.search(
            r'unsafe\s*\{\s*core::ptr::read_volatile\(address as \*const u32\)\s*\}', code):
        problems.append('review foreign access')
    if (any(s in raw.upper() for s in (b'AT*LWIPCTRL', b'FW BLOCK', b'FW ALLOW_ONLY', b'FW RESTORE',
                                      b'FW TEST_BLOCK', b'FW TEST_ALLOW', b'FW RESET'))
            or any(s not in raw for s in (b'NETSTAT FW DUMP', b'FW END rows=16', b'WAN aggregate', b' raw='))):
        problems.append('command surface')
    ck.check(not problems, 'N16 netmgr 仅显式只读，BETA0905 指纹、16×28 B 双采样及流量计数',
             'problems=%s' % problems)

    # N17: LTO folds the relay into dispatch_line. Check its compiled endpoints,
    # actual I/O futures and cancellation path, then the source ordering of
    # the peer gate (other demo commands also call bind and connect).
    errors = []
    direct = callees(disp)
    ips = set(img.ldr_values(img.ldr_literals(full(disp)))) if disp else set()
    if not {0x012BA8C0, 0x642BA8C0} <= ips:
        errors.append('USB/PC IPv4')
    for k in ('16AsyncTcpListener4bind', '16AsyncTcpListener6accept', '14AsyncTcpStream7connect',
              '14AsyncTcpStream4read', '14AsyncTcpStream5write'):
        if not any(k in n and 'drop_glue' not in n for n in direct):
            errors.append(k)
    if not any('TimeoutFuture' in n and '5proxy5relay' in n for n in direct):
        errors.append('relay timeout cleanup')
    if any(s not in raw for s in (b'PROXY <lan_port> <dst_ipv4:port>', b'PROXY listen=',
                                  b'peer rejected', b'PROXY connected peer=', b'PROXY END ')):
        errors.append('shell markers')
    proxy = (ROOT / 'examples/net_demo/src/proxy.rs').read_text(encoding='utf-8')
    order = [proxy.find(s) for s in ('AsyncTcpListener::bind(SocketAddrV4::new(USB, self.port))',
             'listener.listen(1)', 'listener.accept()', 'if *peer.ip() != PC',
             'return Err(("peer rejected", Error::InvalidArg))', 'AsyncTcpStream::connect(self.dst, 10_000)',
             'server.local_addr()', 'relay(&mut client, &mut server, report)', 'drop(client)', 'drop(listener)')]
    if (min(order) < 0 or order != sorted(order) or proxy.count('::connect(') != 1
            or proxy.count('::bind(') != 1 or proxy.count('listener.accept()') != 1
            or 'UNSPECIFIED' in proxy):
        errors.append('one-shot source gate')
    # BETA0905 0x0663AC54 clears child->local_port at listener teardown.
    # A host TCP stack allows the opposite drop order. Guard both USB demos.
    lan = (ROOT / 'examples/net_demo/src/lan.rs').read_text(encoding='utf-8')
    if not (0 <= lan.find('client.write_all(') < lan.find('client.shutdown_write()')
            < lan.find('drop(client)') < lan.find('drop(listener)')):
        errors.append('LAN listener lifetime')
    if 'writer.shutdown_write()' not in proxy or 'client_eof && up_eof' not in proxy:
        errors.append('directional FIN')
    socket_calls = with_helpers(full(disp), 'shutdown_write', 'local_addr') if disp else set()
    for symbol in ('lwip_shutdown', 'lwip_getsockname'):
        if symbol not in syms or not has(socket_calls, symbol):
            errors.append(symbol)
    for marker in (b'upstream_connect_err', b'client_read_err', b'up_write_err', b'up_read_err',
                   b'client_write_err', b'client_eof', b'up_eof', b'relay_timeout', b' up_local=', b' errno='):
        if marker not in raw:
            errors.append(marker.decode())
    ck.check(not errors, 'N17 PROXY/LAN 监听生命周期、PC 来源、异步读写、半关闭和阶段诊断',
             'errors=%s' % errors)


# ===========================================================================
# main
# ===========================================================================

def main():
    ap = argparse.ArgumentParser(description='Assembly / ABI / image checks for EC200A apps')
    ap.add_argument('--example', default='bringup', choices=['bringup', 'embassy_demo', 'os_demo', 'net_demo', 'periph_demo', 'external'])
    ap.add_argument('--elf', default=None)
    ap.add_argument('--raw', default=None)
    ap.add_argument('--expect-bin', default=None, help='LZMA-alone app.bin to validate against --raw')
    ap.add_argument('--report', default=None)
    args = ap.parse_args()

    if args.example == 'external' and not (args.elf and args.raw and args.expect_bin):
        ap.error('external checks require --elf, --raw and --expect-bin')
    ck = Checker(args.report)
    nm = find_tool('EC200A_NM', ['arm-none-eabi-nm', 'llvm-nm'])
    if not nm:
        raise SystemExit('ERROR: nm not found (set EC200A_NM or put arm-none-eabi-nm on PATH)')
    elf = Path(args.elf) if args.elf else ROOT / 'target' / 'armv7r-none-eabi' / 'release' / args.example
    raw_path = Path(args.raw) if args.raw else ROOT / 'dist' / args.example / (args.example + '.raw.bin')
    if not elf.exists():
        source = '--project <dir>' if args.example == 'external' else '--example ' + args.example
        raise SystemExit('ERROR: ELF not found: %s (run cargo ec200a build %s)' % (elf, source))
    if not raw_path.exists():
        raise SystemExit('ERROR: raw image not found: %s' % raw_path)
    raw = raw_path.read_bytes()
    syms = load_symbols(nm, elf)
    if args.example == 'external':
        required = {'rust_main', 'enter_download', 'ql_power_reset', 'ql_uart_write'}
        missing = sorted(required.difference(syms))
        if missing:
            ap.error('external firmware requires the SDK entry and soft download path, missing: ' + ', '.join(missing))
    img = Image(raw, syms)

    ck.emit('=' * 96)
    ck.emit('check_image.py -- example=%s' % args.example)
    ck.emit('=' * 96)
    ck.emit('ELF : %s' % elf)
    ck.emit('raw : %s (%d bytes, sha256 %s)' % (raw_path, len(raw), sha256(raw)))
    ck.emit('nm  : %s' % nm)
    ck.emit('')

    generic_checks(img, ck, args.expect_bin, external=args.example == 'external')
    check_irq_calls(img, ck)
    if args.example == 'external':
        check_no_alloc_or_idle(img, ck, 'SDK1 external')
    elif args.example == 'bringup':
        checks_bringup(img, ck)
    elif args.example == 'embassy_demo':
        checks_embassy_demo(img, ck)
    elif args.example == 'os_demo':
        checks_os_demo(img, ck)
    elif args.example == 'net_demo':
        checks_net_demo(img, ck)
    elif args.example == 'periph_demo':
        checks_periph_demo(img, ck)

    ck.emit('')
    ck.finish()


if __name__ == '__main__':
    main()
