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
    13 OSLO FFI stubs -> fixed BETA0905 addresses of `ec200a_sys::addr`
  * `entry0_body`: `.bss` clear + save `r0` (no calls, no retained-RAM writes)
  * `entry8_body`: base guard (0x06B51BBC / 0x06BF2F84 / 0x06ACB071), diagnostic
    block 0x07C7F100, task args (0x4000 / 100 / "rust_main" / stub|1), only
    call = `ql_rtos_task_create`, never touches `ql_power_reset`, returns
  * `enter_download`: magic store 0x07C7F048=0x444B4E4F -> dsb -> dmb -> cache
    flush -> dsb -> isb -> prompt -> ql_power_reset -> sleep loop (in order)
  * `ql_power_reset`: called ONLY from `enter_download` (no reset-on-failure
    anywhere else in the image)
  * `write_all`: calls only `ql_uart_write`
  * panic handler: `bkpt #0` + self-loop present in a panic routine, no OSLO calls
  * optional `--expect-bin`: LZMA-alone app.bin header/decompress == raw

App-specific (`--app bringup` | `embassy_demo`):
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
    python tools/check_image.py --app bringup --expect-bin dist/bringup/app.bin \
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

ROOT = Path(__file__).resolve().parent.parent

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
    'ql_rtos_task_delete': 0x06A53E85,
    'ql_rtos_task_get_current_ref': 0x06A53E8D,
    'ql_rtos_task_sleep_ms': 0x06A53EA7,
    'ql_rtos_semaphore_create': 0x06A53EB5,
    'ql_rtos_semaphore_wait': 0x06A53EB9,
    'ql_rtos_semaphore_release': 0x06A53EBD,
    'ql_rtos_semaphore_delete': 0x06A53EC5,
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
    'ql_rtos_get_systicks': 0x06A53F15,
    'ql_rtos_flag_create': 0x06A53F1B,
    'ql_rtos_flag_wait': 0x06A53F1F,
    'ql_rtos_flag_release': 0x06A53F2F,
    'ql_rtos_flag_delete': 0x06A53F43,
    'ql_power_reset': 0x06AB64A3,
    'ql_uart_open': 0x06A54BE5,
    'ql_uart_write': 0x06A55293,
    'ql_uart_read': 0x06A5552B,
    'ql_uart_get_rx_data_len': 0x06A55639,
    'cache_clean_invalidate': 0x0694763C,   # ARM (even)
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
        out = []
        for i in cs.disasm(self.bytes_at(a, s), a):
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

def generic_checks(img, ck, expect_bin):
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
    ck.check(len(raw) == de - BASE and bs == (de + 7) & ~7,
             'L2 raw 长度 == __data_end - 0x07330000（文件仅含 header/text/rodata）；.bss 起始 = ALIGN8(__data_end)',
             'raw=%d, data_end-BASE=%d, bss_start=%#x' % (len(raw), de - BASE, bs))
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
    for name, want in FFI.items():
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
    ck.check(ok, 'S2 %d 个 FFI stub 目标 == 预期 OSLO 地址（Thumb movw/movt，cache 为 ARM ldr literal）' % len(FFI), '; '.join(det))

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
    wa_addr = img.find_addr('write_all')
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
    ck.check(prompt_addr is not None and len_ok,
             'D3 提示串 "DL magic set, reset to download\\r\\n" (33 B) @%s，长度 0x21' % (('%#x' % prompt_addr) if prompt_addr else '?'),
             'prompt=%s len_ok=%s' % (prompt_addr is not None, len_ok))
    loop_ok = bool(reset_calls and sleep_calls and reset_calls[0] < sleep_calls[0]
                   and any(i.mnem == 'b' and i.op.startswith('#') for i in ins[sleep_calls[0]:]))
    ck.check(loop_ok, 'D4 ql_power_reset 返回后停在 1s sleep 循环（不再回到应用循环）', 'loop_ok=%s' % loop_ok)

    # ---- write_all -----------------------------------------------------------
    ck.emit('')
    ck.emit('--- 7. write_all + reset-call confinement ---')
    ins = img.disasm(img.find('write_all'))
    ct = sorted(set(t for (_, _, t) in img.calls(ins)))
    ck.check(ct == [img.addr('ql_uart_write')], 'W1 write_all 只调用 ql_uart_write stub (%#x)' % img.addr('ql_uart_write'),
             'calls=%s' % ['%#x' % t for t in ct])
    # ql_power_reset may only be called from enter_download
    reset_callers = []
    for n, ins2 in img.text_disasm():
        for (_, _, t) in img.calls(ins2):
            if t == reset_addr:
                reset_callers.append(n)
    ck.check(reset_callers == ['enter_download'], 'X1 ql_power_reset 全镜像仅 enter_download 调用（无失败复位路径）',
             'callers=%s' % [n[:50] for n in reset_callers])

    # ---- panic handler --------------------------------------------------------
    ck.emit('')
    ck.emit('--- 8. panic handler ---')
    panic_hits = []
    for n, ins2 in img.text_disasm():
        if any(i.mnem == 'bkpt' for i in ins2):
            cts = set(t for (_, _, t) in img.calls(ins2))
            panic_hits.append((n, cts))
    oslo_stub_addrs = set(img.addr(n) for n, _ in FFI.items())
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
# App-specific checks
# ===========================================================================

def checks_bringup(img, ck):
    ck.emit('')
    ck.emit('--- A. bringup: rust_main gate -> open -> heartbeat -> BOOT -> download ---')
    ins = img.disasm('rust_main')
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
    wa_name = img.find('write_all')
    wa_addr = img.addr(wa_name) if wa_name else None
    sleep_ok = stub('ql_rtos_task_sleep_ms') in call_targets and any(i.mnem == 'mov' and i.op == 'r0, #0x3e8' for i in ins)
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


def checks_embassy_demo(img, ck):
    ck.emit('')
    ck.emit('--- B. embassy_demo: heap init / __pender / run / time driver / tasks ---')
    raw = img.raw
    rodata_off = img.addr('__rodata_start') - BASE
    rodata_end = img.addr('__rodata_end') - BASE
    rodata = raw[rodata_off:rodata_end]

    # B1 rust_main: gate/open + heap_region + spawn + embassy::run
    rm = img.disasm('rust_main')
    rm_lits = img.ldr_literals(rm)
    rm_vals = [v for (_, _, _, _, v) in rm_lits]
    rm_calls = img.call_targets(rm)
    heap_start = img.addr('__heap_start')
    heap_end = img.addr('__heap_end')
    run_name = img.find('ec200a_rt', 'embassy', '3run')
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
    rn = img.find('embassy', '3run')
    ins = img.disasm(rn)
    calls = img.calls(ins)
    tgts = set(t for (_, _, t) in calls)
    need = {
        'sem_wait': img.addr('ql_rtos_semaphore_wait'),
        'now': img.addr('_embassy_time_now'),
        'next_exp': img.find_addr('embassy_time_queue_utils', 'next_expiration'),
        'now_locked': img.find_addr('ec200a_rt', 'embassy', 'now_locked'),
    }
    ok = all(a is not None and a in tgts for a in need.values())
    mult5 = any(i.mnem in ('cmp', 'mov') and i.op.endswith('#5') and i.op.split(',')[0] in ('r0', 'r1') for i in ins)
    forever = any(i.mnem == 'mvn' and i.op.endswith('#0') for i in ins)
    ck.check(ok and mult5 and forever,
             'B6 embassy::run: ql_rtos_semaphore_wait + next_expiration + now/now_locked；timeout=max(next-now, 5) ms（OS tick 5 ms），无定时器用 0xFFFFFFFF（mvn #0）',
             'targets=%s mult5=%s forever=%s' % ({k: (('%#x' % v) if v else '?') for k, v in need.items()}, mult5, forever))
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
    tgts = set(t for (_, _, t) in img.calls(ins))
    fmt = img.find_addr('alloc', 'fmt', 'format')
    used = img.find_addr('embedded_alloc', 'used')
    free = img.find_addr('embedded_alloc', 'free')
    wa = img.find_addr('write_all')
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
    tgts = set(t for (_, _, t) in img.calls(ins))
    vals = [v for (_, _, _, _, v) in img.ldr_literals(ins)]
    toks = all(v in vals for v in (0x474E4950, 0x4D454D, 0x544F4F42))  # "PING", "MEM", "BOOT"
    call_ok = all(a in tgts for a in (img.addr('enter_download'), img.find_addr('write_all'),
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

    # O1: zero-alloc + no bare WFE/WFI
    bad_syms = [n for n in syms if any(k in n for k in (
        '__rust_alloc', '__rust_dealloc', '__rust_realloc', 'GlobalAlloc', 'LlffHeap',
        'alloc3fmt', '5alloc', 'raw_vec', '__rdl_', 'handle_alloc_error'))]
    wfe = 0
    for _n, ins2 in img.text_disasm():
        wfe += sum(1 for i in ins2 if i.mnem in ('wfe', 'wfi'))
    ck.check(not bad_syms and wfe == 0,
             'O1 os_demo 零分配：无 alloc/GlobalAlloc/LlffHeap 符号；全镜像无 WFE/WFI',
             'alloc_syms=%s wfe=%d' % (bad_syms[:6], wfe))

    # O2 rust_main: uart gate/open + mutex/queue create + ThreadX bg task + embassy::run
    rm = img.disasm('rust_main')
    rm_calls = set(t for (_, _, t) in img.calls(rm))
    rm_vals = [v for (_, _, _, _, v) in img.ldr_literals(rm)]
    rm_imms = [v for (_, _, v) in img.mov_imms(rm)]
    bg_name = 'os_bg_entry' if 'os_bg_entry' in syms else img.find('os_bg_entry')
    bg_addr = img.addr(bg_name) if bg_name else None
    name_off = raw.find(b'os_bg\x00')
    name_addr = BASE + name_off if name_off >= 0 else None
    run_name = img.find('ec200a_rt', 'embassy', '3run')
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
             '（entry=os_bg_entry, stack=0x2000, prio=0x64, name="os_bg"）+ embassy::run',
             'missing=%s spawn=%s imm=%s name=%s' % (
                 [k for k, v in need.items() if not v or v not in rm_calls], spawn_ok,
                 ['%#x' % v for v in rm_imms if v in (0x2000, 0x64)], hex(name_addr) if name_addr else None))

    # O3 background ThreadX thread: mutex lock (contention) + queue send + Timer + block_on (local Semaphore + wait)
    ins = img.disasm(bg_name)
    ts, names = target_info(ins)
    mutex_lock = img.find('ec200a_os', 'mutex', '4lock')
    queue_send = img.find('ec200a_os', '5queue', '4send')
    sem_new = img.find('ec200a_os', 'semaphore', '3new')
    sem_drop = img.find('ec200a_os', 'semaphore', 'drop')
    guard_drop = img.find('MutexGuard', 'drop_glue')
    timerish = [n for n in names if 'embassy_time' in n and 'timer' in n]
    req = {
        'mutex_lock': img.addr(mutex_lock) if mutex_lock else None,
        'queue_send': img.addr(queue_send) if queue_send else None,
        'sem_new': img.addr(sem_new) if sem_new else None,
        'sem_drop': img.addr(sem_drop) if sem_drop else None,
        'guard_drop': img.addr(guard_drop) if guard_drop else None,
        'sem_wait': img.addr('ql_rtos_semaphore_wait'),
    }
    ck.check(all(a is not None and a in ts for a in req.values()) and timerish
             and img.addr('ql_power_reset') not in ts,
             'O3 后台 ThreadX 线程 os_bg_entry: Mutex::lock + Queue::send + Timer（block_on 跨线程）'
             ' + Semaphore::new/wait/drop + MutexGuard drop（均经 ec200a-os 封装）',
             'missing=%s timer=%s' % ([k for k, v in req.items() if not v or v not in ts], [n[:44] for n in timerish[:3]]))

    # O4 block_on waker: RawWaker hierarchy (clone/wake_by_ref/drop_waker/VTABLE) + Semaphore create/release/delete wiring
    clone = img.find('ec200a_os', 'block_on', '5clone')
    wake = img.find('ec200a_os', 'block_on', '11wake_by_ref')
    wake_raw = img.find('ec200a_os', 'block_on', '4wake')  # optional: merged into wake_by_ref
    dropw = img.find('ec200a_os', 'block_on', '10drop_waker')
    vtab = img.find('ec200a_os', 'block_on', 'VTABLE')
    vt_ok = False
    vt_vals = []
    if clone and wake and dropw and vtab:
        vt_vals = [img.u32(img.addr(vtab) + 4 * i) for i in range(4)]
        w1 = img.addr(wake_raw) if wake_raw else img.addr(wake)
        vt_ok = vt_vals == [img.addr(clone), w1, img.addr(wake), img.addr(dropw)]
    w_ts, w_names = target_info(img.disasm(wake)) if wake else (set(), [])
    rel_addr = img.addr('ql_rtos_semaphore_release')
    wake_ok = rel_addr in w_ts or any('ql_rtos_semaphore_release' in n for n in w_names)
    clone_refs_vt = bool(clone and vtab and img.addr(vtab) in [v for (_, _, _, _, v) in img.ldr_literals(img.disasm(clone))])
    # Semaphore::new -> semaphore_create; Semaphore::drop -> semaphore_delete; __pender -> semaphore_release (thunk)
    new_ts, new_names = target_info(img.disasm(sem_new)) if sem_new else (set(), [])
    drop_ts, drop_names = target_info(img.disasm(sem_drop)) if sem_drop else (set(), [])
    p_ts, p_names = target_info(img.disasm('__pender'))
    pend_ok = rel_addr in p_ts or any('ql_rtos_semaphore_release' in n for n in p_names)
    poll_bad = any('poll' in n for n in p_names)
    new_ok = img.addr('ql_rtos_semaphore_create') in new_ts or any('ql_rtos_semaphore_create' in n for n in new_names)
    drop_ok = img.addr('ql_rtos_semaphore_delete') in drop_ts or any('ql_rtos_semaphore_delete' in n for n in drop_names)
    ck.check(vt_ok and wake_ok and clone_refs_vt and pend_ok and not poll_bad and new_ok and drop_ok,
             'O4 block_on 零堆唤醒: VTABLE=[clone,wake,wake_by_ref,drop]；wake_by_ref→ql_rtos_semaphore_release；'
             'Semaphore::new→create / Drop→delete；__pender→release 且不 poll',
             'vt=%s vt_ok=%s wake_ok=%s clone_vt=%s pend=%s create=%s delete=%s' % (
                 ['%#x' % v for v in vt_vals], vt_ok, wake_ok, clone_refs_vt, pend_ok, new_ok, drop_ok))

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
    wa = img.find_addr('write_all')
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
    ts, _names = target_info(ins)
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


# ===========================================================================
# main
# ===========================================================================

def main():
    ap = argparse.ArgumentParser(description='Assembly / ABI / image checks for EC200A apps')
    ap.add_argument('--app', default='bringup', choices=['bringup', 'embassy_demo', 'os_demo'])
    ap.add_argument('--elf', default=None)
    ap.add_argument('--raw', default=None)
    ap.add_argument('--expect-bin', default=None, help='LZMA-alone app.bin to validate against --raw')
    ap.add_argument('--report', default=None)
    args = ap.parse_args()

    ck = Checker(args.report)
    nm = find_tool('EC200A_NM', ['arm-none-eabi-nm', 'llvm-nm'])
    if not nm:
        raise SystemExit('ERROR: nm not found (set EC200A_NM or put arm-none-eabi-nm on PATH)')
    elf = Path(args.elf) if args.elf else ROOT / 'target' / 'armv7r-none-eabi' / 'release' / args.app
    raw_path = Path(args.raw) if args.raw else ROOT / 'dist' / args.app / (args.app + '.raw.bin')
    if not elf.exists():
        raise SystemExit('ERROR: ELF not found: %s (run cargo build --release -p %s)' % (elf, args.app))
    if not raw_path.exists():
        raise SystemExit('ERROR: raw image not found: %s' % raw_path)
    raw = raw_path.read_bytes()
    syms = load_symbols(nm, elf)
    img = Image(raw, syms)

    ck.emit('=' * 96)
    ck.emit('check_image.py -- app=%s' % args.app)
    ck.emit('=' * 96)
    ck.emit('ELF : %s' % elf)
    ck.emit('raw : %s (%d bytes, sha256 %s)' % (raw_path, len(raw), sha256(raw)))
    ck.emit('nm  : %s' % nm)
    ck.emit('')

    generic_checks(img, ck, args.expect_bin)
    if args.app == 'bringup':
        checks_bringup(img, ck)
    elif args.app == 'embassy_demo':
        checks_embassy_demo(img, ck)
    elif args.app == 'os_demo':
        checks_os_demo(img, ck)

    ck.emit('')
    ck.finish()


if __name__ == '__main__':
    main()
