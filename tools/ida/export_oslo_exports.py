#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Export the OSLO export table (474 entries on BETA0905) to docs/abi/oslo_exports.csv.

The table lives in OSLO (BREMAIN segment, p5) at 0x06BF4898:
    { u32 hash, u32 fn }   x 474   (+ runtime-sorted by ql_sym_lookup's boot init)
`fn` is the Thumb function address (bit0 = 1).  `hash = namehash(name)` where

    h = 0
    for c in name:
        h = (h * 0x1597 + 7*c) & 0xFFFFFFFF
        u = h & 0xFFFF
        h = ((u*u) & 0xFFFFFFFF) ^ h

Names are recovered ONLY by hash matching (a candidate name is accepted iff
namehash(name) == entry hash); nothing is guessed.  Candidate strings come from:
  * appabi/namehash.json            (246 names already matched in the archive)
  * ql/ql_full.json                 (271 `ql_*` wrapper names with hashes)
  * every identifier in the APP decompilation / OSLO segments (scan)
  * an optional --extra-names file  (e.g. a recovered-names JSON)

Usage (archive is the read-only reverse-engineering folder):
    python tools/ida/export_oslo_exports.py \
        --archive ../<archive> --extra-names tools/scratch/oslo_names.json \
        --out docs/abi/oslo_exports.csv

The archive is only read; nothing is written outside --out.
"""
import argparse
import glob
import json
import re
import struct
import sys

TABLE_BASE = 0x06BF4898
NSTAT = 474
PRESET_ADDR = 0x06BF5768          # 475th entry (preset), count becomes 1+474=475 at boot
COUNT_U16 = 0x06BF41B4


def namehash(s):
    h = 0
    for ch in s.encode('latin1'):
        h = (h * 0x1597) & 0xFFFFFFFF
        r2 = ((7 * ch) + h) & 0xFFFFFFFF
        u = r2 & 0xFFFF
        h = (((u * u) & 0xFFFFFFFF) ^ r2) & 0xFFFFFFFF
    return h


def category(n):
    if not n:
        return 'unknown'
    if n.startswith('ql_rtos_'):
        return 'rtos'
    if n.startswith('ql_uart_') or n.startswith('seagull_uart'):
        return 'uart'
    if n.startswith(('ql_gpio_', 'ql_eint_')):
        return 'gpio'
    if n.startswith('ql_spi_'):
        return 'spi'
    if n.startswith('ql_i2c_'):
        return 'i2c'
    if n.startswith('ql_adc_'):
        return 'adc'
    if n.startswith('ql_pwm_'):
        return 'pwm'
    if n.startswith(('ql_fat_', 'ql_fopen', 'ql_fclose', 'ql_fwrite', 'ql_fread', 'ql_fseek', 'ql_fsync',
                     'ql_remove', 'ql_rename', 'ql_stat', 'ql_norflash_', 'quectel_nv_', 'ql_fota_',
                     'ql_set_download_para', 'ql_updater_fota')):
        return 'flash_fs'
    if n.startswith(('ql_nw_', 'ql_sim_', 'ql_esim_', 'ql_sms_', 'ql_voice_', 'ql_csd_', 'ql_pcm_',
                     'ql_mute_voicecall', 'ql_get_sms', 'ql_set_sms', 'ql_search_sms', 'ql_pdu_',
                     'ql_datacall_', 'ql_start_data_call', 'ql_stop_data_call', 'ql_set_data_call',
                     'ql_set_auto_connect', 'ql_get_data_call', 'ql_get_netif', 'ql_wan_',
                     'ql_check_pin_net_mode', 'ql_netlight_', 'ql_register_lwm2m', 'quec_ecdsa')):
        return 'cellular'
    if n.startswith(('lwip_', 'netif_', 'mbedtls_', 'ql_ssl_', 'ql_set_lwip_dns', 'ql_get_lwip_dns',
                     'quec_wifi_', 'quec_wlan_', 'yt8512h_', 'parse_response_info', 'tlv_', 'inet_',
                     'ipaddr_', 'ip6addr_')):
        return 'network'
    if n.startswith(('ql_autosleep_', 'ql_sleep_', 'ql_power_', 'ql_pwrkey_', 'ql_set_AXI_in_idle',
                     'ql_machine_wdt_', 'ql_get_power', 'ql_get_pwrkey', 'ql_get_battery_vol')):
        return 'low_power'
    if n.startswith(('ql_dev_', 'ql_atcmd_', 'ql_debug_', 'ql_log_', 'ql_get_soc_errno', 'ql_get_report_process',
                     '_ql_', 'ql_rtc_', 'ql_tz', 'ql_usb', 'ql_set_volume', 'ql_get_volume', 'ql_securedata_')):
        return 'system'
    if n in ('malloc', 'calloc', 'free', 'realloc', 'debug_printf_lock', 'debug_printf_unlock'):
        return 'libc_mem'
    return 'other'


def read_table(archive):
    """Read the static {hash, fn} table from OSLO p5 (offset 0x06BF4898)."""
    p5 = None
    for cand in sorted(glob.glob(archive + '/oslo/oslo_p5.bin')):
        p5 = cand
    if p5 is None:
        raise SystemExit('ERROR: %s/oslo/oslo_p5.bin not found' % archive)
    raw = open(p5, 'rb').read()
    # p5 segment base = RW_CPZ_BREMAIN_ 0x06B02F58
    base = 0x06B02F58
    off = TABLE_BASE - base
    entries = []
    for i in range(NSTAT):
        h, fn = struct.unpack_from('<II', raw, off + 8 * i)
        entries.append((i, h, fn))
    # 475th entry: preset at 0x06BF5768; boot init (0x06ADAE24) writes count u16=1
    # so the runtime table has 474 + 1 = 475 entries (the boot init also sorts it).
    h, fn = struct.unpack_from('<II', raw, PRESET_ADDR - base)
    entries.append((NSTAT, h, fn))
    return entries


def collect_candidates(archive, extra):
    cands = set()
    # 1) archive namehash.json
    nhp = archive + '/appabi/namehash.json'
    try:
        for e in json.load(open(nhp, encoding='utf-8'))['entries']:
            for n in (e[3].split(',') if e[3] else []):
                cands.add(n)
    except FileNotFoundError:
        pass
    # 2) ql_full.json wrapper names
    try:
        for q in json.load(open(archive + '/ql/ql_full.json', encoding='utf-8')):
            cands.add(q['name'])
    except FileNotFoundError:
        pass
    # 3) identifier scan: APP decompilation + OSLO segments
    for f in [archive + '/decomp/app.dec'] + sorted(glob.glob(archive + '/oslo/oslo_p*.bin')):
        try:
            b = open(f, 'rb').read()
        except FileNotFoundError:
            continue
        for m in re.finditer(rb'[A-Za-z_][A-Za-z0-9_]{2,63}', b):
            cands.add(m.group().decode('latin1'))
    # 4) extra recovered names (JSON list / {entries:[[idx,hash,fn,[names]]]} / one per line)
    if extra:
        txt = open(extra, encoding='utf-8').read()
        try:
            d = json.loads(txt)
            if isinstance(d, list):
                for e in d:
                    if isinstance(e, str):
                        cands.add(e)
                    elif isinstance(e, dict) and e.get('name'):
                        cands.add(e['name'])
                    elif isinstance(e, (list, tuple)) and len(e) >= 4:
                        for n in (e[3] if isinstance(e[3], list) else [e[3]]):
                            if n:
                                cands.add(n)
            elif isinstance(d, dict) and 'entries' in d:
                for e in d['entries']:
                    for n in (e[3] if isinstance(e[3], list) else [e[3]]):
                        if n:
                            cands.add(n)
        except json.JSONDecodeError:
            for line in txt.splitlines():
                line = line.strip()
                if line and not line.startswith('#'):
                    cands.add(line)
    return cands


def main():
    ap = argparse.ArgumentParser(description='Export OSLO exports table to CSV')
    ap.add_argument('--archive', required=True, help='read-only reverse-engineering archive root')
    ap.add_argument('--extra-names', default=None, help='optional JSON/txt of candidate names (hash-verified)')
    ap.add_argument('--out', default=None, help='output CSV (default: docs/abi/oslo_exports.csv)')
    args = ap.parse_args()
    out = args.out or (globals().get('__file__') and
                       (__import__('os').path.join(__import__('os').path.dirname(__import__('os').path.dirname(
                           __import__('os').path.dirname(__import__('os').path.abspath(__file__)))), 'docs', 'abi', 'oslo_exports.csv')))
    entries = read_table(args.archive)
    cands = collect_candidates(args.archive, args.extra_names)
    byhash = {}
    for s in cands:
        byhash.setdefault(namehash(s), set()).add(s)
    rows = []
    named = 0
    for i, h, fn in entries:
        names = sorted(byhash.get(h, set()))
        if len(names) > 1:
            # ambiguous candidates: keep the ql_* one, record the ambiguity in a comment column
            prim = sorted(names, key=lambda s: (not s.startswith(('ql_', 'quec_', 'quectel_')), s))[0]
            nm = prim
            note = 'ambiguous:' + '|'.join(names)
        elif names:
            nm = names[0]
            note = ''
        else:
            nm = ''
            note = ''
        if nm:
            named += 1
        thumb = fn & 1
        rows.append((i, h, fn, fn & ~1, thumb, nm, category(nm), note))

    with open(out, 'w', encoding='utf-8', newline='\n') as f:
        f.write('# EC200A OSLO export table (BETA0002 / BETA0905): 474 static entries @ 0x06BF4898\n')
        f.write('# + 1 preset entry (idx 474 @ 0x06BF5768); runtime count = u16[0x06BF41B4]+474 = 1+474 = 475\n')
        f.write('# idx,hash,fn,oslo_addr,thumb,name,category,note\n')
        f.write('# oslo_addr = fn & ~1 (even entry); thumb = fn & 1 (all entries are Thumb, bit0=1)\n')
        f.write('# names are hash-verified (namehash(name) == hash); empty name = unresolved (no candidate string in firmware)\n')
        f.write('idx,hash,fn,oslo_addr,thumb,name,category,note\n')
        for (i, h, fn, a, t, nm, cat, note) in rows:
            f.write('%d,0x%08X,0x%08X,0x%08X,%d,%s,%s,%s\n' % (i, h, fn, a, t, nm, cat, note))
    print('wrote %s: %d rows (%d static + 1 preset), %d named, %d unknown' % (out, len(rows), NSTAT, named, len(rows) - named))
    cats = {}
    for r in rows:
        cats[r[6]] = cats.get(r[6], 0) + 1
    print('categories:', ', '.join('%s=%d' % (k, v) for k, v in sorted(cats.items(), key=lambda kv: -kv[1])))
    unk = [(i, h, fn) for (i, h, fn, a, t, nm, cat, note) in rows if not nm]
    print('unknown entries: %d' % len(unk))
    return 0


if __name__ == '__main__':
    sys.exit(main())
