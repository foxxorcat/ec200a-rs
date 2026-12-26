"""Read and validate an immutable BETA0905 EE/YModem capture. No device I/O."""
from dataclasses import dataclass
from pathlib import Path
import struct

DDR = 0x06000000
DTCM = 0xB0020000
EE = 0x079A6020
TX_CURRENT = 0x06B47A8C
TX_HEAD = 0x06B47A94
TCB_SIZE = 188
DDR_FILE = 'com_DDR_RW.bin'
DTCM_FILE = 'COM_DTCM.BIN'
EE_FILE = 'com_EE_Hbuf.bin'
SIZES = {DDR_FILE: 0x07FFFFFC - DDR, DTCM_FILE: 0x8000, EE_FILE: 780}
# Unpatched code in the EE checksum routine and ThreadX create routine.
SIGNATURES = {0x0676CBAE: bytes.fromhex('30b401467d4889b1021d00f540730021'),
              0x06941874: bytes.fromhex('ff5f2de93ca08de20040a0e138709de5')}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def read_file(directory, name, optional=False):
    paths = [p for p in directory.iterdir() if p.name.casefold() == name.casefold()]
    if optional and not paths:
        return None
    require(len(paths) == 1, f'missing or ambiguous {name}')
    path, = paths
    require(path.is_file() and not path.is_symlink(), f'invalid file: {name}')
    with path.open('rb') as f:
        data = f.read(SIZES[name] + 1)
    require(len(data) == SIZES[name], f'{name}: expected {SIZES[name]} bytes')
    return data


@dataclass(frozen=True)
class Thread:
    label: str
    regs: dict


def core(values):
    return dict(zip([f'r{i}' for i in range(13)] + ['sp', 'lr', 'pc', 'cpsr'], values))


def saved_frame(image, sp, low, high, runs):
    # The upper address in a ThreadX TCB is inclusive.
    if sp % 4 or not low <= sp <= high - 3:
        return 'bad SP', {}
    kind = image.words(sp, 1)[0]
    size = {0: 44, 1: 72}.get(kind)
    if not size or sp + size > high + 1:
        return 'invalid frame', {}
    w = image.words(sp, size // 4)
    if kind == 0:
        # BX LR consumes the Thumb bit. The saved PSR belongs to the switch routine.
        lr = w[10]
        regs = {f'r{i}': w[i - 2] for i in range(4, 12)}
        regs.update(sp=sp + 44, lr=lr, pc=lr & ~1, cpsr=(w[1] & ~32) | ((lr & 1) << 5))
        return 'switch/BX', regs
    # w[16] is scratch. The interrupted PC has already been adjusted by OSLO.
    regs = core([*w[2:15], sp + 72, w[15], w[17], w[1]])
    return ('new' if runs == 0 and w[17] == 0x3420 else 'IRQ'), regs


class RamDump:
    def __init__(self, directory):
        directory = Path(directory)
        self.warnings = []
        self.regions = {DDR: read_file(directory, DDR_FILE)}
        dtcm = read_file(directory, DTCM_FILE, optional=True)
        if dtcm is not None:
            self.regions[DTCM] = dtcm
        else:
            self.warnings.append('no DTCM file, DTCM addresses unavailable')
        for addr, expected in SIGNATURES.items():
            require(self.read(addr, len(expected)) == expected, f'BETA0905 mismatch at {addr:#x}')
        # Hbuf begins at EE+4. Its two validation halfwords exist only in DDR.
        hbuf = read_file(directory, EE_FILE)
        magic, self.checksum = struct.unpack('<HH', self.read(EE, 4))
        require(magic == 0x57E2, f'invalid DDR EE magic {magic:#x}')
        body = hbuf[:764]
        require((~sum(struct.unpack('<382H', body)) & 0xFFFF) == self.checksum,
                'EE_Hbuf checksum mismatch against DDR header')
        require(self.read(EE + 4, 764) == body, 'DDR and EE_Hbuf records differ')
        if self.read(EE + 768, 16) != hbuf[764:]:
            self.warnings.append('EE trailing 16 bytes differ outside the checksummed record')
        self.kind = struct.unpack_from('<H', body, 2)[0]
        require(self.kind in (350, 450), f'unsupported EE type {self.kind}, no verified frame')
        self.fatal = body[12:112].split(b'\0')[0].decode('utf-8', 'replace')
        self.ee_regs = core(struct.unpack_from('<17I', body, 112))
        self.ee_label = 'EE ASSERT handler' if self.kind == 350 else 'EE exception'
        self.stack_copy = body[193:705] if body[192] == 2 else None
        if self.stack_copy is not None:
            try:
                stack = self.read(self.ee_regs['sp'], len(self.stack_copy))
            except ValueError:
                self.warnings.append('EE stack copy has no matching RAM range')
            else:
                if stack != self.stack_copy:
                    self.warnings.append('EE stack copy differs from RAM, GDB uses the RAM image')
        self.threads = [Thread(self.ee_label, self.ee_regs)]
        try:
            self._threads()
        except ValueError as exc:
            # Never present a broken prefix of the ring as a complete task list.
            self.warnings.append(f'ThreadX list rejected: {exc}')

    def read(self, addr, size):
        for base, data in self.regions.items():
            off = addr - base
            if 0 <= off < len(data) and 0 <= size <= len(data) - off:
                return data[off:off + size]
        raise ValueError(f'unmapped address {addr:#x}+{size:#x}')

    def words(self, addr, count):
        require(addr % 4 == 0, f'unaligned address {addr:#x}')
        return struct.unpack(f'<{count}I', self.read(addr, count * 4))

    def _name(self, addr):
        try:
            data = self.read(addr, 32).split(b'\0')[0]
        except ValueError:
            return '?'
        return ''.join(chr(c) if 32 <= c < 127 else '?' for c in data) or '?'

    def _threads(self):
        current, = self.words(TX_CURRENT, 1)
        head, count = self.words(TX_HEAD, 2)
        require(bool(head) == bool(count) and count <= 1024, 'invalid head/count')
        tcbs = {}
        addr = head
        for _ in range(count):
            require(addr not in tcbs, 'premature cycle')
            w = self.words(addr, TCB_SIZE // 4)
            require(w[0] == 0x54485244, f'bad THRD at {addr:#x}')
            tcbs[addr] = w
            addr = w[34]
        require(addr == head, 'ring did not close')
        for addr, w in tcbs.items():
            require(tcbs[w[34]][35] == addr, f'bad prev at {w[34]:#x}')
        if current and current not in tcbs:
            self.warnings.append('current TCB absent from creation ring')
        # Thread 1 always represents the EE stop. Merge it with current only when
        # the stack agrees. In IRQ/EE context the current task's saved SP is stale.
        threads = [self.threads[0]]
        for addr, w in tcbs.items():
            sp, low, high, length = w[2:6]
            label = f'{self._name(w[10])} tcb={addr:#010x} prio={w[11]} state={w[12]}'
            valid = (length > 0 and high - low + 1 == length and
                     any(base <= low <= high < base + len(data) for base, data in self.regions.items()))
            if addr == current:
                if valid and low <= self.ee_regs['sp'] <= high + 1:
                    threads[0] = Thread(f'{label} {self.ee_label}', self.ee_regs)
                    continue
                source, regs = 'current, no saved context', {}
            elif not valid:
                source, regs = 'bad stack bounds', {}
            else:
                source, regs = saved_frame(self, sp, low, high, w[1])
            if not regs:
                self.warnings.append(f'{label}: {source}')
            threads.append(Thread(f'{label} {source}', regs))
        self.threads = threads
