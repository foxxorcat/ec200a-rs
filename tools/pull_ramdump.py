"""Receive one BETA0905 USB Dump batch. Never switches modes or sends AT commands."""
import argparse
from binascii import crc_hqx
import hashlib
import json
from pathlib import Path
import re
import sys
import time

from ramdump import RamDump, SIZES, require

SOH, STX, EOT, ACK, NAK, C = 1, 2, 4, 6, 21, 67
CORE = {k.lower(): v for k, v in SIZES.items()}
# 0676CAAC uses the same placeholder for all callback-based writes.
CALLBACK = {'com_ipcdump.bin': 0x1008, 'com_gbdump.bin': 0x100000, 'com_rti.bin': None}
MAX_FILE, MAX_BATCH, MAX_FILES = 64 << 20, 128 << 20, 128
RETRIES = 9
BLOCK_TIMEOUT = 4


def select_port(ports, requested):
    matches = [p.device for p in ports if (p.vid, p.pid) == (0x2C7C, 0x6000)
               and (not requested or requested.casefold() == p.device.casefold())]
    require(len(matches) <= 1, 'multiple Dump ports, use --port')
    return matches[0] if matches else None


def wait_port(requested, seconds):
    from serial.tools.list_ports import comports
    end = time.monotonic() + seconds
    while True:
        port = select_port(comports(), requested)
        if port:
            return port
        if time.monotonic() >= end:
            raise ValueError(f'no 2C7C:6000 Dump port matching {requested or "auto"}')
        time.sleep(0.25)


def header(payload):
    name, sep, tail = payload.partition(b'\0')
    size = tail.partition(b'\0')[0]
    require(sep and re.fullmatch(rb'[A-Za-z0-9_][A-Za-z0-9_.-]{0,95}', name)
            and not name.endswith(b'.') and not re.fullmatch(
                rb'CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9]', name.split(b'.')[0].upper()),
            'unsafe or missing filename')
    require(b'\0' in tail and re.fullmatch(rb'[0-9]{1,10}', size) and int(size) <= MAX_FILE,
            'invalid length')
    return name.decode('ascii'), int(size)


def destination(out, name, used):
    key = name.lower()
    require(key not in CORE or key not in used, f'duplicate core file {name}')
    path = out / name
    number = 1
    while path.name.lower() in used:
        number += 1
        path = out / f'{Path(name).stem}.{number}{Path(name).suffix}'
    used.add(path.name.lower())
    return path


class BadFrame(Exception):
    pass


def frame(port):
    start = port.read(1)
    if start == bytes([EOT]):
        return None
    if not start or start[0] not in (SOH, STX):
        raise BadFrame('timeout' if not start else f'bad marker {start.hex()}')
    size = 128 if start[0] == SOH else 1024
    buf = bytearray()
    while len(buf) < size + 4:
        piece = port.read(size + 4 - len(buf))
        if not piece:
            raise BadFrame('short packet')
        buf.extend(piece)
    data = bytes(buf[2:-2])
    if (buf[0] ^ buf[1]) != 255 or crc_hqx(data, 0) != int.from_bytes(buf[-2:], 'big'):
        raise BadFrame('bad complement or CRC16')
    return buf[0], data


def send(port, code):
    require(port.write(bytes([code])) == 1, 'short control write')


class Receiver:
    def __init__(self, port, block_timeout=BLOCK_TIMEOUT):
        require(block_timeout > 0, 'block timeout must be positive')
        self.port = port
        self.block_timeout = block_timeout
        self.retries = 0
        self.total = 0

    def get(self, seq, previous=None, stream=False, first=False):
        # The device consumes one byte per RX completion. No extra C after ACK.
        for attempt in range(RETRIES + 1):
            try:
                pkt = frame(self.port)
                if pkt is None:
                    if previous is not None:
                        return None
                    if first:
                        raise BadFrame('unexpected initial EOT')
                    # Duplicate EOT if its ACK was lost.
                elif pkt[0] == seq or (stream and previous and pkt[0] == previous[0]):
                    return pkt
                elif pkt != previous:
                    raise BadFrame(f'expected sequence {seq}, received {pkt[0]}')
                reason, response = 'too many duplicates', ACK
            except BadFrame as exc:
                reason = str(exc)
                response = C if first and reason == 'timeout' else NAK
            if attempt == RETRIES:
                raise ValueError(f'retry limit: {reason}')
            self.retries += 1
            send(self.port, response)

    def file(self, path, head, name, declared):
        key = name.lower()
        size = CALLBACK.get(key, declared) if declared == 0xA00000 else declared
        raw = size is None  # RTI fragments can reuse a sequence and contain padding.
        digest = hashlib.sha256()
        count = payload = 0
        partial = path.with_name(path.name + '.part')
        with partial.open('xb') as f:
            send(self.port, ACK)
            prev = head
            while True:
                pkt = self.get((prev[0] + 1) & 255, prev, raw and prev is not head)
                if pkt is None:
                    break
                prev = pkt
                data = pkt[1]
                payload += len(data)
                if not raw:
                    require(count < size, f'{path.name}: extra block')
                    tail = data[size - count:]
                    require(tail == b'\x1a' * len(tail), f'{path.name}: invalid padding')
                    data = data[:size - count]
                count += len(data)
                require(count <= MAX_FILE and self.total + count <= MAX_BATCH, 'batch limit exceeded')
                digest.update(data)
                f.write(data)
                send(self.port, ACK)
            require(raw or count == size, f'{path.name}: early EOT ({count}/{size})')
        require(partial.stat().st_size == count and not path.exists(), 'output size or name conflict')
        partial.rename(path)
        self.total += count
        send(self.port, ACK)
        return dict(source=name, file=path.name, declared=declared, expected=size, payload=payload,
                    saved=count, sha256=digest.hexdigest())

    def batch(self, out):
        files, used = [], {'manifest.json'}
        send(self.port, C)
        while True:
            head = self.get(0, first=not files)
            require(len(head[1]) == 128, 'expected SOH header')
            if not any(head[1]):
                send(self.port, ACK)
                return files
            require(len(files) < MAX_FILES, 'too many files')
            name, declared = header(head[1])
            if not files:
                # Only the initial C/header exchange needs the long timeout.
                # Configure once, before ACK, including all later file headers.
                self.port.timeout = self.block_timeout
                self.port.write_timeout = self.block_timeout
            path = destination(out, name, used)
            print(f'{name} -> {path.name} header={declared}', file=sys.stderr, flush=True)
            files.append(self.file(path, head, name, declared))


def receive_batch(port, out, block_timeout=BLOCK_TIMEOUT):
    out = Path(out)
    out.mkdir(mode=0o700, parents=True, exist_ok=True)
    require(not out.is_symlink() and not any(out.iterdir()), 'expected empty output directory')
    rx = Receiver(port, block_timeout)
    files = rx.batch(out)
    # Finish the wire protocol before validating the capture. Retain the raw
    # files even if the device omitted a region or the EE checksum is bad.
    report = dict(files=files, total=rx.total, retries=rx.retries)
    try:
        sizes = {f['file'].lower(): f['saved'] for f in files}
        require(all(sizes.get(k) == n for k, n in CORE.items()), 'missing or wrong-sized DDR/EE/DTCM')
        require(sum((out / f['file']).stat().st_size for f in files) == rx.total, 'batch size mismatch')
        image = RamDump(out)
        report.update(ee_type=image.kind, checksum=image.checksum, warnings=image.warnings)
        if any(f['expected'] is None for f in files):
            report['warnings'].append('RTI kept with padding, logical fragment lengths unknown')
    except (OSError, ValueError) as exc:
        report['error'] = str(exc)
        raise
    finally:
        with (out / 'manifest.json').open('x', encoding='utf-8') as fp:
            json.dump(report, fp, indent=2)
    return report


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--port', help='only this Dump COM port (default: unique 2C7C:6000)')
    ap.add_argument('--wait', type=int, default=0, help='seconds to wait for enumeration')
    ap.add_argument('--timeout', type=int, default=5, help='seconds per initial C/header read or write')
    ap.add_argument('--block-timeout', type=int, default=BLOCK_TIMEOUT,
                    help='seconds per serial read/write after first valid header (default: 4)')
    ap.add_argument('--out', type=Path, required=True, help='new or empty private directory')
    args = ap.parse_args()
    if args.wait < 0 or args.timeout <= 0 or args.block_timeout <= 0:
        ap.error('expected --wait >= 0, --timeout > 0 and --block-timeout > 0')
    try:
        import serial
    except ImportError:
        ap.error('install pyserial to use the USB Dump port')
    if args.out.exists() and (args.out.is_symlink() or not args.out.is_dir() or any(args.out.iterdir())):
        ap.error('expected new or empty output directory')
    port = wait_port(args.port, args.wait)
    print(f'Opening {port} (2C7C:6000)', file=sys.stderr)
    with serial.Serial(port, 115200, timeout=args.timeout, write_timeout=args.timeout) as connection:
        report = receive_batch(connection, args.out, args.block_timeout)
    for warning in report['warnings']:
        print(f'WARNING: {warning}', file=sys.stderr)
    print(f"{len(report['files'])} files, {report['total']} bytes, retries={report['retries']}, "
          f"EE type={report['ee_type']} checksum={report['checksum']:#06x} OK")


if __name__ == '__main__':
    try:
        main()
    except (ValueError, OSError) as exc:
        sys.exit(f'pull_ramdump: {exc}')
