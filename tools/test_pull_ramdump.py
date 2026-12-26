"""ACK-driven, in-memory BETA0905 sender. Never imports pyserial."""
from binascii import crc_hqx
import hashlib
import io
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest

from pull_ramdump import Receiver, header, receive_batch, select_port
from ramdump import DDR_FILE, DTCM_FILE, EE_FILE, RamDump, SIZES
from test_ramdump import fixture, ROOT


def block(n, data):
    start = {128: 1, 1024: 2}[len(data)]
    return bytes([start, n, 255 - n]) + data + crc_hqx(data, 0).to_bytes(2, 'big')


def head(name, size):
    return block(0, f'{name}\0{size}'.encode().ljust(128, b'\0'))


def chunks(f, remaining):
    n = 1
    while remaining:
        size = 1024 if remaining >= 1024 else 128
        data = f.read(min(remaining, size))
        if not data:
            raise AssertionError('short test input')
        yield 6, block(n, data.ljust(size, b'\x1a'))
        n = (n + 1) & 255
        remaining -= len(data)
    yield 6, b'\4'


def batch(source):
    for i, name in enumerate((DDR_FILE, EE_FILE, DTCM_FILE)):
        yield 67 if i == 0 else 6, head(name, SIZES[name])
        with (source / name).open('rb') as f:
            yield from chunks(f, SIZES[name])
    yield 6, block(0, bytes(128))
    yield 6, b''


class Sender:
    def __init__(self, script):
        self.script = iter(script)
        self.pending = b''
        self.timeout = self.write_timeout = 15

    def read(self, n):
        n = min(n, 171)  # intentionally fragmented USB reads
        result, self.pending = self.pending[:n], self.pending[n:]
        return result

    def write(self, data):
        required, payload = next(self.script)
        if self.pending or data != bytes([required]):
            raise AssertionError(f'wrong handshake {data!r}, expected {required}')
        self.pending = payload
        return 1


class PullTests(unittest.TestCase):
    def setUp(self):
        base = ROOT / 'tools/scratch'
        base.mkdir(exist_ok=True)
        tmp = tempfile.TemporaryDirectory(dir=base)
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / 'out'

    def test_full_batch(self):
        fixture(self.root, 350)
        port = Sender(batch(self.root))
        report = receive_batch(port, self.out, block_timeout=3)
        self.assertEqual((port.timeout, port.write_timeout), (3, 3))
        self.assertIsNone(next(port.script, None))
        self.assertEqual(report, json.loads((self.out / 'manifest.json').read_text()))
        self.assertEqual(report['total'], 33587976)
        self.assertEqual(report['retries'], 0)
        self.assertEqual(report['warnings'], [])
        self.assertEqual(RamDump(self.out).threads[0].label.split()[-2:], ['ASSERT', 'handler'])
        for entry in report['files']:
            self.assertEqual(entry['sha256'], hashlib.sha256((self.root / entry['file']).read_bytes()).hexdigest())
            self.assertEqual(entry['saved'], entry['declared'])

    def test_timeout_and_duplicate_at_wrap(self):
        # Replay the 646th block stall without waiting or using any device data.
        def traffic():
            yield 67, b''
            yield 67, head('stall.bin', 647 * 1024)
            for index in range(1, 648):
                pkt = block(index & 255, bytes([index & 255]) * 1024)
                yield 6, pkt
                if index == 646:
                    yield 6, b''
                    yield 21, pkt
            yield 6, b'\x04'
            yield 6, b''
            yield 21, block(0, bytes(128))
            yield 6, b''

        class CheckedPort(Sender):
            def write(port, data):
                seconds = 15 if data == b'C' else 4
                self.assertEqual((port.timeout, port.write_timeout), (seconds, seconds))
                return super().write(data)

        port = CheckedPort(traffic())
        rx = Receiver(port)
        entry, = rx.batch(self.root)
        self.assertIsNone(next(port.script, None))
        self.assertEqual((rx.retries, entry['saved']), (4, 647 * 1024))
        self.assertEqual((self.root / 'stall.bin').read_bytes()[-2048:],
                         b'\x86' * 1024 + b'\x87' * 1024)
        for invalid in (0, -1):
            with self.assertRaisesRegex(ValueError, 'timeout'):
                Receiver(Sender([]), invalid)

    def test_bad_ee_after_transfer(self):
        fixture(self.root)
        (self.root / EE_FILE).write_bytes(bytes(780))
        port = Sender(batch(self.root))
        with self.assertRaisesRegex(ValueError, 'checksum'):
            receive_batch(port, self.out)
        self.assertIsNone(next(port.script, None))
        self.assertIn('checksum', json.loads((self.out / 'manifest.json').read_text())['error'])

    def test_handshake(self):
        # CRC16/XMODEM check value, initial timeout, duplicate header, corrupt
        # inverse and CRC, retransmit, repeated EOT and two names for a split log.
        self.assertEqual(crc_hqx(b'123456789', 0), 0x31C3)
        h = head('com_errlog.bin', 2)
        p = block(1, b'X'.ljust(128, b'\x1a'))
        rti = block(1, b'hello'.ljust(128, b'\x1a'))
        port = Sender([(67, b''), (67, h), (6, h), (6, p[:2] + b'\0' + p[3:]),
                       (21, p[:-1] + bytes([p[-1] ^ 1])), (21, p), (6, p), (6, b'\4'),
                       (6, b'\4'), (6, h), (6, p), (6, b'\4'),
                       (6, head('com_rti.bin', 0xA00000)), (6, p), (6, rti), (6, b'\4'),
                       (6, block(0, bytes(128))), (6, b'')])
        rx = Receiver(port)
        self.assertEqual(len(rx.batch(self.root)), 3)
        self.assertIsNone(next(port.script, None))
        self.assertEqual(rx.retries, 6)
        for name in ('com_errlog.bin', 'com_errlog.2.bin'):
            self.assertEqual((self.root / name).read_bytes(), b'X\x1a')
        self.assertEqual((self.root / 'com_rti.bin').read_bytes(), p[3:-2] + rti[3:-2])

    def test_callback_and_retransmit(self):
        h = head('com_IPCDump.bin', 0xA00000)
        data = bytes(0x1008)
        port = Sender([(67, h), (6, block(2, bytes(1024))), (21, b'\x02\x01'),
                       (21, block(1, bytes(1024))), *list(chunks(io.BytesIO(data), len(data)))[1:],
                       (6, block(0, bytes(128))), (6, b'')])
        rx = Receiver(port)
        entry, = rx.batch(self.root)
        self.assertEqual((entry['declared'], entry['saved'], rx.retries), (0xA00000, 0x1008, 2))
        self.assertEqual((self.root / 'com_IPCDump.bin').read_bytes(), data)

    def test_rejects(self):
        for name in ('', '..', '../out', 'CON.bin', 'COM1', 'nul.A', 'dir/exe', 'x:y', 'a.', 'a\\b'):
            with self.assertRaises(ValueError):
                header(head(name, 10)[3:-2])
        for size in ('x', -1, 1 << 29):
            with self.assertRaises(ValueError):
                header(head('ok.bin', size)[3:-2])
        with self.assertRaisesRegex(ValueError, 'retry limit'):
            Receiver(Sender([(67, b'')] * 10)).batch(self.root)
        with self.assertRaisesRegex(ValueError, 'early EOT'):
            Receiver(Sender([(67, head('tiny.bin', 1)), (6, b'\4')])).batch(self.root)
        with self.assertRaisesRegex(ValueError, 'empty output'):
            receive_batch(Sender([]), self.root)
        with self.assertRaisesRegex(ValueError, 'missing'):
            receive_batch(Sender([(67, block(0, bytes(128))), (6, b'')]), self.out)
        with self.assertRaisesRegex(ValueError, 'padding'):
            Receiver(Sender([(67, head('bad.bin', 1)), (6, block(1, bytes(128)))])).batch(self.root)

    def test_port_filter(self):
        def port(number, pid):
            return SimpleNamespace(vid=0x2C7C, pid=pid, device=f'COM{number}')
        ports = [port(19, 0x6005), port(59, 0x6000)]
        self.assertIsNone(select_port(ports, 'COM19'))
        self.assertEqual(select_port(ports, None), 'COM59')
        ports.append(port(99, 0x6000))
        with self.assertRaisesRegex(ValueError, 'multiple'):
            select_port(ports, None)
        self.assertEqual(select_port(ports, 'com99'), 'COM99')


if __name__ == '__main__':
    unittest.main(verbosity=2)
