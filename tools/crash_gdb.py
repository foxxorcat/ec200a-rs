"""Serve an EC200A CRASH text record or BETA0905 RAM dump to read-only ARM GDB."""
import argparse
from dataclasses import dataclass, field
from hashlib import sha256
import os
from pathlib import Path
import re
import shlex
import socket
import subprocess
import sys
import tempfile

from ramdump import DDR, RamDump, Thread

PORT = 2333
PACKET = 4096
REGS = {**{i: f'r{i}' for i in range(13)}, 13: 'sp', 14: 'lr', 15: 'pc', 25: 'cpsr'}
TYPES = {13: 'data_ptr', 14: 'code_ptr', 15: 'code_ptr'}
XML = ('<?xml version="1.0"?><!DOCTYPE target SYSTEM "gdb-target.dtd">'
       '<target><architecture>arm</architecture><feature name="org.gnu.gdb.arm.core">'
       + ''.join(f'<reg name="{name}" bitsize="32" regnum="{i}" type="{TYPES.get(i, "uint32")}"/>'
                 for i, name in REGS.items()) + '</feature></target>')
HEADER = re.compile(r'\bCRASH\s+generation=(\d+)(?:\s+text_len=(\d+))?', re.I)
REGISTER = re.compile(r'\b(PC|LR|SP|CPSR|SPSR|DFSR|DFAR|R1[0-5]|R\d)\s*=\s*(?:0x)?([\da-f]{1,8})\b', re.I)
STACK = re.compile(r'\[SP\+(?:0x)?([\da-f]{1,8})\]((?:\s+(?:0x)?[\da-f]{8}\b)+)', re.I)
FATAL = re.compile(r'\bFATAL text:\s?(.*)', re.I)


def insert(values, key, value):
    if values.setdefault(key, value) != value:
        raise ValueError(f'conflicting data at {key}, select a single crash')


@dataclass
class Snapshot:
    generation: str = 'unknown'
    text_len: str = 'unknown'
    registers: dict = field(default_factory=dict)
    stack: dict = field(default_factory=dict)  # sparse byte offsets from the original SP
    fatal: str = ''
    dump: RamDump = None
    selected: int = 1
    cursor: int = 0

    def __post_init__(self):
        self.threads = self.dump.threads if self.dump else [Thread('CRASH snapshot', self.registers)]

    def thread_page(self, restart):
        if restart:
            self.cursor = 0
        start = self.cursor
        self.cursor = min(start + 128, len(self.threads))
        if self.cursor == start:
            return 'l'
        return 'm' + ','.join(f'{i+1:x}' for i in range(start, self.cursor))

    @classmethod
    def parse(cls, lines):
        snap = cls()
        ended = False
        for line in lines:
            if header := HEADER.search(line):
                snap = cls(header[1], header[2] or 'unknown')
                ended = False
                continue
            if re.search(r'\bCRASH\s+no record\b', line, re.I):
                snap = cls()
                ended = True
                continue
            if ended:
                continue
            if fatal := FATAL.search(line):
                snap.fatal = fatal[1].rstrip('\r\n')
                ended = True
                continue
            if re.search(r'\bCRASH\s+no fatal text\b', line, re.I):
                ended = True
                continue
            if row := STACK.search(line):
                offset = int(row[1], 16)
                if offset % 4:
                    raise ValueError('unaligned stack offset')
                for word in row[2].split():
                    for byte in int(word, 16).to_bytes(4, 'little'):
                        insert(snap.stack, offset, byte)
                        offset += 1
                continue
            for key, value in REGISTER.findall(line):
                key = key.lower()
                if key in ('r13', 'r14', 'r15'):
                    key = REGS[int(key[1:])]
                insert(snap.registers, key, int(value, 16))
        if not {'pc', 'lr', 'sp'} <= snap.registers.keys():
            raise ValueError('no usable CRASH record (need PC/LR/SP in the last record)')
        sp = snap.registers['sp']
        if snap.stack and (not sp or sp % 4 or sp + max(snap.stack) >= 1 << 32):
            raise ValueError('invalid stack base or address overflow')
        return snap

    def reg(self, num):
        value = self.threads[self.selected - 1].regs.get(REGS.get(num))
        return 'xxxxxxxx' if value is None else value.to_bytes(4, 'little').hex()

    def memory(self, addr, count):
        if self.dump:
            try:
                return self.dump.read(addr, count).hex() if count <= PACKET // 2 else 'E14'
            except ValueError:
                return 'E14'
        offset = addr - self.registers['sp']
        if offset < 0 or count > PACKET // 2 or addr + count > 1 << 32:
            return 'E14'
        try:
            return bytes(self.stack[i] for i in range(offset, offset + count)).hex()
        except KeyError:
            return 'E14'


def reply(snap, cmd):
    if cmd.startswith('qSupported'):
        return f'PacketSize={PACKET:x};qXfer:features:read+'
    if match := re.fullmatch(r'qXfer:features:read:target\.xml:([\da-fA-F]+),([\da-fA-F]+)', cmd):
        off, size = (int(x, 16) for x in match.groups())
        end = off + min(size, PACKET - 1)
        return ('l' if end >= len(XML) else 'm') + XML[off:end]
    if cmd == 'g':
        return ''.join(snap.reg(i) for i in REGS)
    if re.fullmatch('p[0-9a-fA-F]+', cmd):
        return snap.reg(int(cmd[1:], 16))
    if match := re.fullmatch('m([0-9a-fA-F]+),([0-9a-fA-F]+)', cmd):
        return snap.memory(*(int(x, 16) for x in match.groups()))
    if cmd in ('qfThreadInfo', 'qsThreadInfo'):
        return snap.thread_page(cmd == 'qfThreadInfo')
    if match := re.fullmatch('(Hc|Hg|T|qThreadExtraInfo,)(-1|[0-9a-fA-F]+)', cmd):
        tid = int(match[2], 16)
        if match[1] in ('Hc', 'Hg') and tid in (0, -1):
            tid = 1
        if not 1 <= tid <= len(snap.threads):
            return 'E01'
        if match[1] == 'Hg':
            snap.selected = tid
        if match[1] == 'qThreadExtraInfo,':
            return snap.threads[tid - 1].label.encode('ascii').hex()
        return 'OK'
    if cmd.startswith(('M', 'X', 'P', 'G', 'Z', 'z', 'vFlash', 'vCont;', 'vRun', 'vKill',
                       'c', 's', 'C', 'S', 'R', 'qRcmd,')):
        return 'E01'
    return {'?': 'T05thread:1;', 'qC': 'QC1', 'qAttached': '1',
            'D': 'OK', 'D;1': 'OK'}.get(cmd, '')


def packet(payload):
    # All replies use ASCII without any RSP reserved bytes.
    data = payload.encode('ascii')
    return b'$' + data + b'#%02x' % (sum(data) & 255)


def serve(snap, source, dest):
    def send(data):
        dest.write(data)
        dest.flush()

    last = b''
    detached = False
    while marker := source.read(1):
        if marker == b'-':
            send(last)
            continue
        if detached:  # Consuming GDB's final ACK avoids closing a Windows pipe early.
            return
        if marker == b'\x03':
            last = packet(reply(snap, '?'))
            send(last)
            continue
        if marker != b'$':
            continue
        data = bytearray()
        while (ch := source.read(1)) != b'#':
            if not ch or len(data) >= PACKET:
                return
            data += ch
        if source.read(2).lower() != b'%02x' % (sum(data) & 255):
            send(b'-')
            continue
        send(b'+')
        # X (binary write) is rejected without interpreting or unescaping its data.
        cmd = data.decode('ascii', errors='replace')
        if cmd == 'k':
            return
        last = packet(reply(snap, cmd))
        send(last)
        detached = cmd in ('D', 'D;1')


def launch_gdb(args, image):
    """Use a private RSP pipe. No TCP listener and no GDB Python dependency."""
    import oslo_cfi

    elf = Path(args.elf).resolve(strict=True)
    oslo_cfi.check_app(image, elf)
    helper = oslo_cfi.build(image)
    root = Path(__file__).resolve().parents[1]
    scratch = root / 'tools/scratch'
    scratch.mkdir(exist_ok=True)
    # GDB pipes may invoke a shell. Keep untrusted capture paths out of the
    # command entirely. The local child gets the directory via its environment.
    python = Path(sys.executable).as_posix()
    if os.name == 'nt':
        if any(c in python for c in '%!"\r\n'):
            raise ValueError('unsupported Python executable path for GDB pipe')
        python = f'"{python}"'
    else:
        python = shlex.quote(python)
    # The pipe child reopens the capture. Reject a switched directory or
    # modified DDR before GDB can load rules for a different image.
    env = dict(os.environ, EC200A_GDB_DUMP=str(Path(args.ramdump).resolve(strict=True)),
               EC200A_GDB_DDR=sha256(image.regions[DDR]).hexdigest())
    with tempfile.TemporaryDirectory(prefix='gdb-', dir=scratch) as tmp:
        work = Path(tmp).relative_to(root)
        commands = ['set pagination off', 'set width 0', 'set remotetimeout 10',
                    f'target remote | {python} -B tools/crash_gdb.py --stdio --session']
        if helper:
            cfi = work / 'oslo.elf'
            (root / cfi).write_bytes(helper)
            commands.extend(['set trust-readonly-sections on', 'set confirm off',
                             f'add-symbol-file {cfi.as_posix()}', 'set confirm on'])
        if args.batch:
            # Use one command file so a later successful detach cannot mask a
            # failed setup or an invalid thread selection in batch mode.
            commands.extend(args.ex)
            commands.append('detach')
        else:
            commands.append('set pagination on')
        init = work / 'init.gdb'
        (root / init).write_text('\n'.join(commands) + '\n', encoding='utf8')
        cmd = ['arm-none-eabi-gdb', '-nx', '-nh', '-iex', 'set auto-load off']
        if args.batch:
            cmd.append('-batch')
        cmd.extend([str(elf), '-x', str(init)])
        if not args.batch:
            for op in args.ex:
                cmd.extend(['-ex', op])
        return subprocess.run(cmd, env=env, cwd=root).returncode


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('log', nargs='?', help='UTF-8 serial log, default stdin to EOF')
    ap.add_argument('--ramdump', metavar='DIR', help='BETA0905 DDR, EE_Hbuf and optional DTCM directory')
    group = ap.add_mutually_exclusive_group()
    group.add_argument('--elf', metavar='APP.ELF', help='launch ARM GDB with verified OSLO CFI (needs --ramdump)')
    group.add_argument('--stdio', action='store_true', help='binary RSP on stdin/stdout, needs log or --ramdump')
    group.add_argument('--port', type=int, default=PORT, help='loopback TCP port, 0 for automatic assignment')
    ap.add_argument('--batch', action='store_true', help='run GDB commands, detach and exit (with --elf)')
    ap.add_argument('-ex', action='append', default=[], help='run a local GDB command after setup (repeatable)')
    ap.add_argument('--session', action='store_true', help=argparse.SUPPRESS)
    args = ap.parse_args()
    if args.session:
        if not args.stdio or args.ramdump or not os.environ.get('EC200A_GDB_DUMP'):
            ap.error('missing private GDB session')
        args.ramdump = os.environ['EC200A_GDB_DUMP']
    if args.elf and not args.ramdump:
        ap.error('--elf needs --ramdump')
    if (args.batch or args.ex) and not args.elf:
        ap.error('--batch and -ex need --elf')
    if args.ramdump and args.log is not None:
        ap.error('choose --ramdump or a text log')
    if args.stdio and not args.ramdump and args.log in (None, '-'):
        ap.error('--stdio needs a log file or --ramdump, stdin is reserved for GDB')
    if not 0 <= args.port <= 65535:
        ap.error('invalid port')
    if args.ramdump:
        dump = RamDump(args.ramdump)
        if args.session and sha256(dump.regions[DDR]).hexdigest() != os.environ.get('EC200A_GDB_DDR'):
            raise ValueError('DDR changed after CFI verification')
        if args.elf:
            return launch_gdb(args, dump)
        snap = Snapshot(dump=dump)
        print(f'{dump.ee_label} checksum={dump.checksum:#06x} contexts={len(dump.threads)} '
              f'FATAL text: {dump.fatal!r}', file=sys.stderr, flush=True)
        for warning in dump.warnings:
            print(f'WARNING: {warning}', file=sys.stderr, flush=True)
    elif args.log in (None, '-'):
        snap = Snapshot.parse(sys.stdin)
    else:
        with open(args.log, encoding='utf-8-sig', errors='replace') as f:
            snap = Snapshot.parse(f)
    if not snap.dump:
        print(f'CRASH generation={snap.generation} text_len={snap.text_len} stack={len(snap.stack)} B '
              f'FATAL text: {snap.fatal!r}', file=sys.stderr, flush=True)
    if args.stdio:
        if os.name == 'nt':
            import msvcrt
            for stream in (sys.stdin, sys.stdout):
                msvcrt.setmode(stream.fileno(), os.O_BINARY)
        serve(snap, sys.stdin.buffer, sys.stdout.buffer)
    else:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as server:
            server.bind(('127.0.0.1', args.port))
            server.listen(1)
            print(f'target remote 127.0.0.1:{server.getsockname()[1]}', file=sys.stderr, flush=True)
            conn, _ = server.accept()
            with conn, conn.makefile('rb') as src, conn.makefile('wb') as dst:
                conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                serve(snap, src, dst)


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (ValueError, OSError) as exc:
        sys.exit(f'crash_gdb: {exc}')
