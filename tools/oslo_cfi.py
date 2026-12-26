"""Symbol-only ARM ELF for seven verified BETA0905 unwind sites (toolchain §3.5.2)."""
from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path
import struct
import sys

from ramdump import require


@dataclass(frozen=True)
class Site:
    name: str
    entry: int
    pc: int
    thumb: bool
    pushed: tuple
    digest: str

    @property
    def source(self):
        # Boot copies p5 to address zero. Low RAM itself is absent from the batch.
        return self.entry + (0x06B02F58 if self.entry < 0xD6BC else 0)


# Hash [entry, pc + 4), including the prologue, call and resume site. Limit
# each FDE to [pc - 4, pc + 4): earlier branches may have different frames.
SITES = (
    Site('tx_wait', 0x7398, 0x7460, False, (4, 14),
         '3dc6ab531288525ce16bf46677a223a47ac37c37f7db7602288c2608eeb14866'),
    Site('ee_entry', 0x0676E1E6, 0x0676E216, True, (2, 3, 4, 5, 6, 14),
         'aed1153ef81e68886c5e90d1332c8ca4fba839861cc84300e3d0ec533c46440e'),
    Site('assert_entry', 0x0680958C, 0x068095DC, True, (4, 5, 6, 7, 8, 14),
         '62335cb2cd167da9ab0dbb41c95ba4b476250bb35600fcac8f5cf45a81a9721d'),
    Site('osa_wait', 0x0680AE54, 0x0680AE84, True, (1, 2, 3, 4, 5, 14),
         'cff33e744534fd68cdda02e4e9f67f6e09f047744ff3374532ff61307dd38b79'),
    Site('tx_sleep', 0x0693D348, 0x0693D3D4, False, (4, 14),
         '5d4e1370ac4d9dff0db899cb732bb1667183f0be4678a0c2ed6a4cf39ffc79fe'),
    Site('ee_save', 0x06949820, 0x06949828, False, (),
         '0ace48ab578bc669db60e118884a136926ea5bf152e28ea7f3944a13238d1fac'),
    Site('ql_wait', 0x06A86096, 0x06A860B4, True, (4, 14),
         '7646c61de46a3630aef5f67c32efb47a4336973d3c470872122864e275ef8f32'),
)


def check_app(image, elf):
    """GDB may read read-only sections locally. Require matching APP bytes."""
    data = Path(elf).read_bytes()
    require(len(data) >= 52 and data[:7] == b'\x7fELF\x01\x01\x01' and
            struct.unpack_from('<HH', data, 16) == (2, 40), 'expected ARM ELF32 executable')
    offset, = struct.unpack_from('<I', data, 28)
    width, count = struct.unpack_from('<HH', data, 42)
    require(width == 32 and offset + width * count <= len(data), 'invalid ELF program headers')
    executable = False
    for i in range(count):
        kind, start, addr, _, size, _, flags, _ = struct.unpack_from('<8I', data, offset + i * width)
        if kind != 1 or not size or flags & 2:  # PT_LOAD, exclude mutable data
            continue
        require(0x07330000 <= addr and addr + size <= 0x07470000 and start + size <= len(data),
                'invalid APP load range')
        require(image.read(addr, size) == data[start:start + size], f'APP ELF mismatch at {addr:#x}')
        executable |= bool(flags & 1)
    require(executable, 'no read-only APP code in ELF')


def _record(body):
    body += bytes(-len(body) % 4)  # DW_CFA_nop padding
    return struct.pack('<I', len(body)) + body


def _fde(site):
    # CIE at offset 0. All LEB operands here fit in a single byte. Stack slots
    # for volatile arguments affect CFA size but are not caller values.
    depth = len(site.pushed)
    ops = bytearray([0x0C, 13, depth * 4])  # DW_CFA_def_cfa SP, size
    for i, reg in enumerate(site.pushed):
        if reg >= 4:
            ops.extend((0x80 | reg, depth - i))  # DW_CFA_offset, data alignment -4
    return _record(struct.pack('<III', 0, site.pc - 4, 8) + ops)


def _elf(windows):
    # ELF32, ET_EXEC with fixed section addresses and no loadable segments.
    blob = bytearray(52)
    headers = [bytes(40)]
    names = bytearray(b'\0')  # share the section and symbol string tables
    symbols = bytearray(16)

    def string(name):
        offset = len(names)
        names.extend(name.encode('ascii') + b'\0')
        return offset

    def section(name, kind, contents, addr=0, flags=0, link=0, info=0, entsize=0):
        blob.extend(bytes(-len(blob) % 4))
        label = string(name)
        headers.append(struct.pack('<10I', label, kind, flags, addr, len(blob), len(contents),
                                   link, info, 4, entsize))
        blob.extend(contents)

    # v1 CIE, no augmentation, code alignment 2, data alignment -4, LR=14.
    frames = bytearray(_record(b'\xff\xff\xff\xff\x01\0\x02\x7c\x0e\x0c\x0d\0'))
    for i, (site, code) in enumerate(windows, 1):
        addr = site.pc - 4
        section('.text' if i == 1 else '.text.' + site.name, 1, code, addr, 6)
        mapping = '$t' if site.thumb else '$a'
        symbols.extend(struct.pack('<IIIBBH', string(mapping), addr, 0, 0, 0, i))
        symbols.extend(struct.pack('<IIIBBH', string(site.name), addr | site.thumb, 8, 2, 0, i))
        frames.extend(_fde(site))
    section('.debug_frame', 1, frames)
    section('.symtab', 2, symbols, link=len(headers) + 1, info=len(symbols) // 16, entsize=16)
    section('.strtab', 3, names)
    blob.extend(bytes(-len(blob) % 4))
    struct.pack_into('<16sHH5I6H', blob, 0, b'\x7fELF\x01\x01\x01', 2, 40, 1,
                     0, 0, len(blob), 0x05000000, 52, 0, 0, 40, len(headers), len(headers) - 1)
    return bytes(blob) + b''.join(headers)


def build(image):
    """Skip mismatches. Copy only verified eight-byte instruction windows."""
    windows = []
    for site in SITES:
        data = image.read(site.source, site.pc + 4 - site.entry)
        if sha256(data).hexdigest() != site.digest:
            print(f'WARNING: skipping {site.name} CFI: BETA0905 mismatch at {site.source:#x}',
                  file=sys.stderr)
            continue
        windows.append((site, data[-8:]))
    print(f'OSLO CFI: {len(windows)}/{len(SITES)} sites verified', file=sys.stderr, flush=True)
    return _elf(windows) if windows else None
