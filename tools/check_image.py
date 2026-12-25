#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""check_image.py -- assembly / ABI / image checks for the EC200A bring-up app.

Reads the built ELF (symbol table via `nm`) and the flat load image (`raw`,
produced by `llvm-objcopy -O binary`, base 0x07330000), disassembles selected
functions with Capstone (ARM and Thumb modes explicitly) and verifies the
contract that was proven on the real device:

  * APP header at 0x07330000 = [entry0_stub|1, entry4_stub|1, entry8_stub|1, 0]
  * entry Thumb stubs jump to the ARM shims entry0/entry4/entry8; the task stub
    jumps to `rust_main`
  * the 8 OSLO FFI stubs jump to the fixed BETA0905 addresses
  * `entry0_body`: clears .bss, stores r0 in OSLO_R0, no calls, no retained-RAM write
  * `entry8_body`: base guard (0x06B51BBC / 0x06BF2F84 / 0x06ACB071), DIAG block,
    task args (stack 0x4000, prio 100, name "rust_main", entry stub|1), call to
    `ql_rtos_task_create` only, returns normally, **never** references ql_power_reset
  * `rust_main`: gate 0x06B32F54 read->1 + dsb, `ql_uart_open(3,115200,0)`,
    heartbeat string, BOOT byte compares, calls write_all + enter_download,
    sleeps 1000 ms, never references ql_power_reset
  * `enter_download`: magic store 0x07C7F048 = 0x444B4E4F, dsb, dmb, cache flush,
    dsb, isb, prompt write, ql_power_reset, sleep loop (in that order)
  * `write_all`: calls only ql_uart_write
  * panic handler inlined into core's panic_fmt as `bkpt #0` + loop, no OSLO calls
  * optional `--app app.bin`: valid LZMA-alone header (props 0x5D, dict 1 MiB,
    outSize == raw length), decompresses back to `raw`, length <= 0x90000

Usage:
    python tools/check_image.py --elf target/armv7r-none-eabi/release/bringup \
        --raw dist/bringup/bringup.raw.bin --app dist/bringup/app.bin \
        --report dist/bringup/check.txt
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
RAM_END = 0x0747FFFC
HANDOFF_R0 = 0x06B51BBC
RESOLVER_SLOT = 0x06BF2F84
RESOLVER_EXPECT = 0x06ACB071
DIAG_BASE = 0x07C7F100
DIAG_MAGIC = 0x44494147
GATE_ADDR = 0x06B32F54
DL_MAGIC_ADDR = 0x07C7F048
DL_MAGIC = 0x444B4E4F
ALIVE = b'pure rust alive #'
PROMPT = b'DL magic set, reset to download\r\n'
TASK_NAME = b'rust_main\x00'

# name -> absolute target (Thumb |1 / ARM even); independent copy of ec200a-sys::addr
FFI = {
    'ql_rtos_task_create': 0x06A53E61,
    'ql_rtos_task_sleep_ms': 0x06A53EA7,
    'ql_power_reset': 0x06AB64A3,
    'ql_uart_open': 0x06A54BE5,
    'ql_uart_write': 0x06A55293,
    'ql_uart_read': 0x06A5552B,
    'ql_uart_get_rx_data_len': 0x06A55639,
    'cache_clean_invalidate': 0x0694763C,
}

LDR_PC = re.compile(r'^(\w+),\s*\[pc(?:,\s*#(-?0x[0-9a-f]+|-?\d+))?\]')
IMM2 = re.compile(r'^(\w+),\s*#(0x[0-9a-f]+|-?\d+)$')
MEM = re.compile(r'^(r\d+|sl|fp|ip|lr|sp)(?:,\s*#(-?0x[0-9a-f]+|-?\d+))?\]?$')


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
    """`nm -S -n` -> ({name: (addr, size, type)}, sorted text symbols)."""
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

    def find(self, needle):
        """Find the first text symbol whose name contains `needle`."""
        for n, (a, s, t) in self.syms.items():
            if needle in n and t in 'tT' and s > 0:
                return n
        return None

    def u32(self, addr):
        off = addr - BASE
        if off < 0 or off + 4 > len(self.raw):
            raise ValueError('address %#x outside raw image' % addr)
        return struct.unpack_from('<I', self.raw, off)[0]

    def bytes_at(self, addr, n):
        off = addr - BASE
        return self.raw[off:off + n]

    def disasm(self, name, thumb=False, limit=None):
        a = self.addr(name)
        s = self.size(name)
        if s == 0:
            s = 0x40
        cs = capstone.Cs(capstone.CS_ARCH_ARM, capstone.CS_MODE_THUMB if thumb else capstone.CS_MODE_ARM)
        code = self.bytes_at(a, s)
        out = []
        for i in cs.disasm(code, a):
            out.append(Insn(i.address, i.mnemonic, i.op_str))
            if limit and len(out) >= limit:
                break
        return out

    # ---- instruction helpers ------------------------------------------------
    def ldr_literals(self, insns):
        """[(idx, insn, dst_reg, target_addr, value)] for PC-relative LDRs."""
        out = []
        for idx, i in enumerate(insns):
            if i.mnem.startswith('ldr') and '[pc' in i.op:
                m = LDR_PC.match(i.op)
                if m:
                    t = i.addr + 8 + (int(m.group(2), 0) if m.group(2) else 0)
                    out.append((idx, i, m.group(1), t, self.u32(t)))
        return out

    @staticmethod
    def calls(insns):
        """[(idx, insn, target_addr)] for immediate BL / BLX."""
        out = []
        for idx, i in enumerate(insns):
            if i.mnem in ('bl', 'blx') and i.op.startswith('#'):
                out.append((idx, i, int(i.op[1:], 16)))
        return out

    @staticmethod
    def movw_movt(insns):
        """[(idx, reg, value)] for movw/movt pairs (movw first, movt later, same reg)."""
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
    def cmp_imms(insns):
        """[(idx, reg, imm)] for cmp <reg>, #imm (including conditional cmpeq...)."""
        out = []
        for idx, i in enumerate(insns):
            if i.mnem.startswith('cmp') and '#' in i.op:
                m = re.match(r'^(\w+),\s*#(0x[0-9a-f]+|\d+)$', i.op)
                if m:
                    out.append((idx, m.group(1), int(m.group(2), 0)))
        return out

    @staticmethod
    def stores(insns):
        """[(idx, mnem, src_reg, base_reg, off)] for str/strb/strh."""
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


def main():
    ap = argparse.ArgumentParser(description='Assembly / ABI / image checks for the EC200A bring-up app')
    ap.add_argument('--elf', default=str(ROOT / 'target' / 'armv7r-none-eabi' / 'release' / 'bringup'))
    ap.add_argument('--raw', default=str(ROOT / 'dist' / 'bringup' / 'bringup.raw.bin'))
    ap.add_argument('--app', default=None, help='LZMA-alone app.bin to validate against --raw')
    ap.add_argument('--report', default=None)
    args = ap.parse_args()

    ck = Checker(args.report)
    nm = find_tool('EC200A_NM', ['arm-none-eabi-nm', 'llvm-nm'])
    if not nm:
        raise SystemExit('ERROR: nm not found (set EC200A_NM or put arm-none-eabi-nm on PATH)')
    elf = Path(args.elf)
    raw_path = Path(args.raw)
    if not elf.exists():
        raise SystemExit('ERROR: ELF not found: %s (run cargo build --release)' % elf)
    if not raw_path.exists():
        raise SystemExit('ERROR: raw image not found: %s' % raw_path)
    raw = raw_path.read_bytes()
    syms = load_symbols(nm, elf)
    img = Image(raw, syms)

    ck.emit('=' * 96)
    ck.emit('check_image.py -- assembly / ABI / image checks')
    ck.emit('=' * 96)
    ck.emit('ELF : %s' % elf)
    ck.emit('raw : %s (%d bytes, sha256 %s)' % (raw_path, len(raw), sha256(raw)))
    ck.emit('nm  : %s' % nm)
    ck.emit('')

    # ---- 0. image / layout facts -------------------------------------------
    ck.emit('--- 0. image layout ---')
    hs = img.addr('__header_start')
    he = img.addr('__header_end')
    bs = img.addr('__bss_start')
    be = img.addr('__bss_end')
    ds = img.addr('__data_start')
    de = img.addr('__data_end')
    ck.check(hs == BASE and he == BASE + 0x10, 'L1 .header @ %#x..%#x (16 B)' % (hs, he), 'start=%#x end=%#x' % (hs, he))
    ck.check(len(raw) == bs - BASE, 'L2 raw 长度 == __bss_start - 0x07330000', 'raw=%d, bss_start-BASE=%d' % (len(raw), bs - BASE))
    ck.check(bs >= de and de == ds and be <= RAM_END, 'L3 .data 为空、.bss 紧跟其后且不超过 0x0747FFFC',
             'data=%#x..%#x bss=%#x..%#x' % (ds, de, bs, be))
    oslo_r0 = img.addr('_RNvCsiYCvXwePmlK_9ec200a_rt7OSLO_R0')
    task_h = img.addr('_RNvCsiYCvXwePmlK_9ec200a_rt11TASK_HANDLE')
    ck.check(bs <= task_h and oslo_r0 + 4 <= be and task_h == bs,
             'L4 TASK_HANDLE/OSLO_R0 位于 .bss 起始', 'TASK_HANDLE=%#x OSLO_R0=%#x bss=%#x..%#x' % (task_h, oslo_r0, bs, be))

    # ---- 1. header + Thumb entry stubs -------------------------------------
    ck.emit('')
    ck.emit('--- 1. APP header + Thumb entry stubs ---')
    words = struct.unpack_from('<4I', raw, 0)
    stubs = [('entry0_stub', 'entry0'), ('entry4_stub', 'entry4'), ('entry8_stub', 'entry8'), ('rust_task_stub', 'rust_main')]
    exp = [img.addr(s) | 1 for s, _ in stubs]
    ck.check(list(words[:3]) == exp[:3] and words[3] == 0,
             'H1 [app+0..+0xC] = [entry0_stub|1, entry4_stub|1, entry8_stub|1, 0]',
             'raw=%s' % ', '.join('%#x' % w for w in words))

    stub_ok = True
    stub_detail = []
    for stub, fn in stubs:
        ins = img.disasm(stub, thumb=True, limit=3)
        mv = img.movw_movt(ins)
        bx = [i for i in ins if i.mnem == 'bx']
        target = None
        for _, reg, v in mv:
            if reg in ('r12', 'ip'):
                target = v
        ok = (len(ins) == 3 and target == img.addr(fn) and len(bx) == 1 and bx[0].op in ('ip', 'r12'))
        stub_detail.append('%s->%s(%s)' % (stub, fn, 'ok' if ok else 'BAD'))
        stub_ok = stub_ok and ok
    ck.check(stub_ok, 'S1 4 个 Thumb 入口 stub: movw/movt r12, #<fn>; bx r12（目标 = entry0/4/8、rust_main）', ' '.join(stub_detail))

    # ---- 2. OSLO FFI stubs --------------------------------------------------
    ck.emit('')
    ck.emit('--- 2. OSLO FFI stubs -> fixed BETA0905 addresses ---')
    ffi_ok = True
    ffi_detail = []
    for name, want in FFI.items():
        ins = img.disasm(name, thumb=(name != 'cache_clean_invalidate'), limit=3)
        got = None
        if name == 'cache_clean_invalidate':
            lits = img.ldr_literals(ins)
            bx = [i for i in ins if i.mnem == 'bx']
            if lits and bx and bx[0].op in ('ip', 'r12'):
                got = lits[0][4]
        else:
            mv = img.movw_movt(ins)
            for _, reg, v in mv:
                if reg in ('r12', 'ip'):
                    got = v
        ok = (got == want)
        ffi_ok = ffi_ok and ok
        ffi_detail.append('%s=%s' % (name, ('%#x' % got) if got is not None else '?'))
    ck.check(ffi_ok, 'S2 8 个 FFI stub 目标 == 预期 OSLO 地址（7 Thumb movw/movt + 1 ARM ldr literal）', '; '.join(ffi_detail))
    ffi_want = '; '.join('%s=%#x' % (n, a) for n, a in FFI.items())
    ck.emit('      expected: ' + ffi_want)

    # ---- 3. ARM entry shims --------------------------------------------------
    ck.emit('')
    ck.emit('--- 3. ARM entry shims ---')
    shim_ok = True
    shim_detail = []
    for fn, body in (('entry0', 'entry0_body'), ('entry4', 'entry4_body'), ('entry8', 'entry8_body')):
        ins = img.disasm(fn)
        mn = [i.mnem for i in ins]
        cl = img.calls(ins)
        ok = (mn[:1] == ['push'] and mn[-1] == 'bx' and len(cl) == 1 and cl[0][2] == img.addr(body))
        shim_ok = shim_ok and ok
        shim_detail.append('%s: %s -> %s' % (fn, ' '.join(mn), body if ok else 'BAD'))
    ck.check(shim_ok, 'S3 entry0/4/8: push {r4,lr}; bl <body>; pop {r4,lr}; bx lr', ' | '.join(shim_detail))

    # ---- 4. entry0_body ------------------------------------------------------
    ck.emit('')
    ck.emit('--- 4. [app+0] payload: .bss clear + save r0 (no calls, no retained RAM) ---')
    ins = img.disasm('entry0_body')
    lits = img.ldr_literals(ins)
    lit_vals = [v for (_, _, _, _, v) in lits]
    calls = img.calls(ins)
    sts = img.stores(ins)
    has_strb = any(s[1] == 'strb' for s in sts)
    r0_to_oslo = any(s[2] == 'r0' and s[4] == 4 for s in sts)
    in_bss = all(bs <= v <= be for v in lit_vals)
    no_diag = all(not (0x07C7F000 <= v <= 0x07C7FFFF) for v in lit_vals)
    ck.check(not calls and has_strb and in_bss and no_diag and be in lit_vals and bs in lit_vals,
             'E0 entry0_body: 仅 .bss 范围字面量、strb 逐字节清零、无调用、不触碰保留 RAM',
             'calls=%d strb=%s lits=%s' % (len(calls), has_strb, ', '.join('%#x' % v for v in lit_vals)))
    ck.check(r0_to_oslo, 'E1 entry0_body 把 r0 存入 OSLO_R0 (.bss+4)', 'stores=%s' % [(s[1], s[2], s[3], s[4]) for s in sts])

    # ---- 5. entry8_body ------------------------------------------------------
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
             'guard lits=%s' % ', '.join('%#x' % v for v in (HANDOFF_R0, RESOLVER_SLOT, RESOLVER_EXPECT) if v in lit_vals))
    diag_ok = DIAG_BASE in lit_vals and DIAG_MAGIC in lit_vals
    ck.check(diag_ok, 'E8b entry8_body 记录保留区 0x07C7F100 (magic %#x)' % DIAG_MAGIC,
             'diag=%s magic=%s' % (DIAG_BASE in lit_vals, DIAG_MAGIC in lit_vals))
    stack_ok = any(i.mnem == 'mov' and i.op == 'r1, #0x4000' for i in ins)
    prio_ok = any(i.mnem == 'mov' and i.op == 'r2, #0x64' for i in ins)
    name_addr = img.addr('_RNvCsiYCvXwePmlK_9ec200a_rt9TASK_NAME')
    name_ok = name_addr in lit_vals
    ck.check(stack_ok and prio_ok and name_ok,
             'E8c 建任务参数: stack=0x4000 (r1)、prio=100 (r2)、name="rust_main"（rodata @%#x）' % name_addr,
             'stack=%s prio=%s name_lit=%s' % (stack_ok, prio_ok, name_ok))
    ck.check(call_targets == [create_addr], 'E8d entry8_body 唯一调用 == ql_rtos_task_create stub (%#x)' % create_addr,
             'calls=%s' % ['%#x' % t for t in call_targets])
    ck.check(reset_addr not in call_targets and reset_addr not in lit_vals,
             'E8e entry8_body 不引用 ql_power_reset（失败不复位，OSLO/AT 存活）', 'reset_stub=%#x' % reset_addr)
    ends = [i for i in ins if i.mnem in ('bx', 'pop')]
    ck.check(any(i.mnem == 'bx' and i.op == 'lr' for i in ins), 'E8f entry8_body 正常返回 (bx lr)',
             'tail=%s' % [str(i) for i in ins[-3:]])

    # ---- 6. rust_main --------------------------------------------------------
    ck.emit('')
    ck.emit('--- 6. rust_main: gate -> open(3,115200,0) -> heartbeat -> BOOT -> download ---')
    ins = img.disasm('rust_main')
    lits = img.ldr_literals(ins)
    lit_vals = [v for (_, _, _, _, v) in lits]
    calls = img.calls(ins)
    call_targets = set(t for (_, _, t) in calls)
    stub_addr = lambda n: img.addr(n)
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
        rd = [k for k, i in enumerate(ins) if i.mnem == 'ldrb' and gr in i.op and '[%s' % gr in i.op]
        wr = [k for k, i in enumerate(ins) if i.mnem == 'strb' and '[%s' % gr in i.op]
        dsbs = [k for k, i in enumerate(ins) if i.mnem == 'dsb']
        opens = [k for (k, i, t) in calls if t == stub_addr('ql_uart_open')]
        if rd and wr and dsbs and opens:
            gate_ok = gi < rd[0] < wr[0] < dsbs[0] < opens[0]
            gate_detail = 'ldr@%d ldrb@%d strb@%d dsb@%d open@%d' % (gi, rd[0], wr[0], dsbs[0], opens[0])
    ck.check(gate_ok, 'R1 先读旧值→写 1→dsb→ql_uart_open（顺序正确，gate=%#x）' % GATE_ADDR, gate_detail)
    mv_vals = [v for (_, _, v) in img.movw_movt(ins)]
    open_ok = (0x1C200 in mv_vals and any(i.mnem == 'mov' and i.op == 'r0, #3' for i in ins))
    ck.check(open_ok, 'R2 ql_uart_open(3, 115200, 0) 参数: r0=3, r1=0xC200|0x10000, r2=0',
             'movw/movt=%s' % ['%#x' % v for v in mv_vals])
    # alive string + write_all + sleep
    alive_addr = None
    for (idx, i, r, t, v) in lits:
        if BASE <= v < RAM_END and img.bytes_at(v, len(ALIVE)) == ALIVE:
            alive_addr = v
    wa_name = img.find('write_all')
    wa_addr = img.addr(wa_name) if wa_name else None
    sleep_ok = stub_addr('ql_rtos_task_sleep_ms') in call_targets and any(i.mnem == 'mov' and i.op in ('r0, #0x3e8', 'r0, #1000') for i in ins)
    ck.check(alive_addr is not None and wa_addr in call_targets and sleep_ok,
             'R3 心跳闭环: rodata "pure rust alive #" @%s、调用 write_all、sleep 1000ms' % (('%#x' % alive_addr) if alive_addr else '?'),
             'alive=%s write_all=%s sleep=%s' % (alive_addr is not None, wa_addr in call_targets, sleep_ok))
    rx_ok = stub_addr('ql_uart_get_rx_data_len') in call_targets and stub_addr('ql_uart_read') in call_targets
    ck.check(rx_ok, 'R4 RX 轮询调用 ql_uart_get_rx_data_len + ql_uart_read',
             'rx_len=%s read=%s' % (stub_addr('ql_uart_get_rx_data_len') in call_targets, stub_addr('ql_uart_read') in call_targets))
    cmps = [v for (_, _, v) in img.cmp_imms(ins)]
    boot_ok = (0x42 in cmps and cmps.count(0x4F) >= 2 and 0x54 in cmps)
    ck.check(boot_ok, 'R5 BOOT 匹配: cmp #0x42(B) / #0x4F(O) x2 / #0x54(T)', 'cmp imms=%s' % ['%#x' % v for v in sorted(set(cmps))])
    dl_addr = img.addr('enter_download')
    reset_addr = img.addr('ql_power_reset')
    ck.check(dl_addr in call_targets and reset_addr not in call_targets and reset_addr not in lit_vals,
             'R6 收到 BOOT → 调用 enter_download (%#x)；rust_main 自身不调用/不引用 ql_power_reset' % dl_addr,
             'enter_download=%s reset=%s' % (dl_addr in call_targets, reset_addr in call_targets or reset_addr in lit_vals))

    # ---- 7. enter_download ---------------------------------------------------
    ck.emit('')
    ck.emit('--- 7. enter_download: magic -> dsb -> dmb -> cache flush -> dsb -> isb -> prompt -> reset ---')
    ins = img.disasm('enter_download')
    lits = img.ldr_literals(ins)
    lit_vals = [v for (_, _, _, _, v) in lits]
    calls = img.calls(ins)
    call_targets = set(t for (_, _, t) in calls)
    sts = img.stores(ins)
    # magic store: literal 0x07C7F048 -> regA, literal 0x444B4E4F -> regB, str regB,[regA]
    a_reg = b_reg = None
    for (idx, i, r, t, v) in lits:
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
    wa_addr = img.addr(img.find('write_all'))
    wa_calls = [k for (k, i, t) in calls if t == wa_addr]
    reset_calls = [k for (k, i, t) in calls if t == img.addr('ql_power_reset')]
    sleep_calls = [k for (k, i, t) in calls if t == img.addr('ql_rtos_task_sleep_ms')]
    prompt_addr = None
    for (idx, i, r, t, v) in lits:
        if BASE <= v < RAM_END and img.bytes_at(v, len(PROMPT)) == PROMPT:
            prompt_addr = v
    magic_ok = store_idx is not None and a_reg is not None and b_reg is not None
    ck.check(magic_ok, 'D1 写 magic: *(%#x) = %#x（store 在 dsb 之前）' % (DL_MAGIC_ADDR, DL_MAGIC),
             'a_reg=%s b_reg=%s store_idx=%s' % (a_reg, b_reg, store_idx))
    order_ok = (store_idx is not None and dsbs and dmbs and cache_calls and wa_calls and reset_calls and sleep_calls
                and store_idx < dsbs[0] < dmbs[0] < cache_calls[0] < [d for d in dsbs if d > cache_calls[0]][0]
                < [s for s in isbs if s > cache_calls[0]][0] < wa_calls[0] < reset_calls[0] < sleep_calls[0])
    ck.check(order_ok, 'D2 顺序: store → dsb → dmb → cache_clean_invalidate → dsb → isb → write_all(prompt) → ql_power_reset → sleep 循环',
             'store@%s dsb@%s dmb@%s cache@%s dsb2@%s isb@%s write@%s reset@%s sleep@%s'
             % (store_idx, dsbs, dmbs, cache_calls, [d for d in dsbs if cache_calls and d > cache_calls[0]],
                isbs, wa_calls, reset_calls, sleep_calls))
    len_ok = any(i.mnem == 'mov' and i.op == 'r1, #0x21' for i in ins)
    ck.check(prompt_addr is not None and len_ok,
             'D3 提示串 "DL magic set, reset to download\\r\\n" (33 B) @%s，长度 0x21' % (('%#x' % prompt_addr) if prompt_addr else '?'),
             'prompt=%s len_ok=%s' % (prompt_addr is not None, len_ok))
    # after ql_power_reset: unconditional loop back to sleep
    loop_ok = bool(reset_calls and sleep_calls and reset_calls[0] < sleep_calls[0]
                   and any(i.mnem == 'b' and i.op.startswith('#') for i in ins[sleep_calls[0]:]))
    ck.check(loop_ok, 'D4 ql_power_reset 返回后停在 1s sleep 循环（不再回到应用循环）', 'loop_ok=%s' % loop_ok)

    # ---- 8. write_all --------------------------------------------------------
    ck.emit('')
    ck.emit('--- 8. write_all ---')
    ins = img.disasm(img.find('write_all'))
    ct = sorted(set(t for (_, _, t) in img.calls(ins)))
    ck.check(ct == [img.addr('ql_uart_write')], 'W1 write_all 只调用 ql_uart_write stub (%#x)' % img.addr('ql_uart_write'),
             'calls=%s' % ['%#x' % t for t in ct])

    # ---- 9. panic handler ----------------------------------------------------
    ck.emit('')
    ck.emit('--- 9. panic handler ---')
    pf = img.find('panic_fmt')
    ins = img.disasm(pf)
    bk = any(i.mnem == 'bkpt' for i in ins)
    loop = any(i.mnem == 'b' and i.op.startswith('#') for i in ins)
    ct = sorted(set(t for (_, _, t) in img.calls(ins)))
    ck.check(bk and loop and not ct, 'P1 panic_handler 内联进 panic_fmt: bkpt #0 + 自循环，无 OSLO 调用',
             'bkpt=%s loop=%s calls=%s' % (bk, loop, ct))
    pb = img.find('panic_bounds_check')
    sif = img.find('slice_index_fail')
    ok2 = True
    det2 = []
    for n in (pb, sif):
        if n is None:
            ok2 = False
            det2.append('missing')
            continue
        ins2 = img.disasm(n)
        ct2 = set(t for (_, _, t) in img.calls(ins2))
        ok2 = ok2 and img.addr(pf) in ct2
        det2.append('%s->%s' % (n.split('_')[-1], img.addr(pf) in ct2))
    ck.check(ok2, 'P2 边界检查失败路径 (panic_bounds_check / slice_index_fail) 调用 panic_fmt', ' '.join(det2))

    # ---- 10. LZMA app.bin ----------------------------------------------------
    if args.app:
        ck.emit('')
        ck.emit('--- 10. LZMA-alone app.bin ---')
        app = Path(args.app).read_bytes()
        props = app[0]
        dic = struct.unpack_from('<I', app, 1)[0]
        outsz = struct.unpack_from('<Q', app, 5)[0]
        try:
            d = lzma.LZMADecompressor(format=lzma.FORMAT_ALONE)
            dec = d.decompress(app)
            dec_ok = d.eof and dec == raw
        except Exception as e:  # noqa: BLE001
            dec = b''
            dec_ok = False
        ck.check(props == 0x5D and dic == (1 << 20) and outsz == len(raw) and len(app) <= 0x90000,
                 'A1 LZMA-alone 头: props=0x5D, dict=1MiB, outSize=%d, 压缩长度 %d <= 0x90000' % (len(raw), len(app)),
                 'props=%#x dict=%#x outSize=%#x comp=%d' % (props, dic, outsz, len(app)))
        ck.check(dec_ok, 'A2 解压结果 == raw 镜像（%d B）' % len(raw), 'decompressed=%d' % len(dec))
        ck.emit('      app.bin: %d bytes sha256 %s' % (len(app), sha256(app)))

    ck.emit('')
    ck.finish()


if __name__ == '__main__':
    main()
