"""Serve the last EC200A CRASH record as one immutable ARM GDB snapshot."""
import argparse
from dataclasses import dataclass, field
import os
import re
import socket
import sys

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
        value = self.registers.get(REGS.get(num))
        return 'xxxxxxxx' if value is None else value.to_bytes(4, 'little').hex()

    def memory(self, addr, count):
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
    if cmd.startswith(('Hc', 'Hg', 'T')):
        return 'OK' if cmd in ('T1', 'Hg1', 'Hg0', 'Hg-1', 'Hc1', 'Hc0', 'Hc-1') else 'E01'
    if cmd.startswith(('M', 'X', 'P', 'G', 'Z', 'z', 'vFlash', 'vCont;', 'vRun', 'vKill',
                       'c', 's', 'C', 'S', 'R', 'qRcmd,')):
        return 'E01'
    return {'?': 'T05thread:1;', 'qC': 'QC1', 'qAttached': '1', 'qfThreadInfo': 'm1',
            'qsThreadInfo': 'l', 'qThreadExtraInfo,1': b'CRASH snapshot'.hex(),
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


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('log', nargs='?', default='-', help='UTF-8 serial log, default stdin to EOF')
    group = ap.add_mutually_exclusive_group()
    group.add_argument('--stdio', action='store_true', help='use binary RSP on stdin/stdout (requires log file)')
    group.add_argument('--port', type=int, default=PORT, help='loopback TCP port, 0 for automatic assignment')
    args = ap.parse_args()
    if args.stdio and args.log == '-':
        ap.error('--stdio needs a log file, stdin is reserved for GDB')
    if not 0 <= args.port <= 65535:
        ap.error('invalid port')
    if args.log == '-':
        snap = Snapshot.parse(sys.stdin)
    else:
        with open(args.log, encoding='utf-8-sig', errors='replace') as f:
            snap = Snapshot.parse(f)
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
        main()
    except (ValueError, OSError) as exc:
        sys.exit(f'crash_gdb: {exc}')
