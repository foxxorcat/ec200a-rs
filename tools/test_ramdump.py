"""Synthetic images and ARM GDB. Set EC200A_TEST_RAMDUMP for the 20261227 capture."""
from contextlib import redirect_stderr
import io
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import unittest

from crash_gdb import Snapshot, reply
import oslo_cfi
from ramdump import DDR, DDR_FILE, DTCM_FILE, EE, EE_FILE, RamDump, SIZES, SIGNATURES, TX_CURRENT

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / 'dist/net_demo'
TCB = 0x07000000
SP = 0x07101000
PC = 0x0733D7B8


def put(f, addr, data):
    f.seek(addr - DDR)
    f.write(data)


def words(*args):
    return struct.pack(f'<{len(args)}I', *args)


def fixture(folder, kind=450):
    # Miniature sparse fixture: allocate only relevant pages, preserve real offsets
    # and logical size. Never relax the production file length check for tests.
    raw = (APP / 'net_demo.raw.bin').read_bytes()
    body = bytearray(764)
    struct.pack_into('<H', body, 2, kind)
    body[12:22] = b'synthetic!'
    regs = [*range(13), SP, PC, PC, 0x13]
    regs[11] = SP + 1200
    body[112:180] = words(*regs)
    body[192] = 2
    checksum = ~sum(struct.unpack('<382H', body)) & 0xFFFF
    (folder / EE_FILE).write_bytes(body + bytes(16))
    (folder / DTCM_FILE).write_bytes(words(0xD7C01234) + bytes(0x8000 - 4))
    with (folder / DDR_FILE).open('wb') as f:
        f.truncate(SIZES[DDR_FILE])
        for addr, data in SIGNATURES.items():
            put(f, addr, data)
        put(f, 0x07330000, raw)
        put(f, 0x07330000 + len(raw), words(0xCAFED00D))  # __bss_start
        put(f, EE, struct.pack('<HH', 0x57E2, checksum) + body)
        put(f, TX_CURRENT, words(TCB, TCB, TCB, 3))
        for i, name in enumerate((b'rust_mai', b'writer', b'reactor')):
            sp = SP + 0x4000 * i
            ptr = TCB + 0x100 * i
            tcb = [0] * 47
            tcb[:6] = [0x54485244, 8, sp - (44 if i == 1 else 72), sp - 0x1000, sp + 0x2FFF, 0x4000]
            tcb[10:13] = [ptr + 0xC0, 100+i, 0 if i == 0 else 3]
            tcb[34:36] = [TCB + (i+1) % 3 * 256, TCB + (i-1) % 3 * 256]
            put(f, ptr, words(*tcb))
            put(f, ptr + 0xC0, name + b'\0')
            put(f, sp + 1204, words(0x06809617))
            if i == 1:
                put(f, sp - 44, words(0, 0x13, *range(0x44, 0x4C), 0x07330039))
            if i == 2:
                put(f, sp - 72, words(1, 0x13, *range(11), sp + 1200, 0x99, PC, 0xDEADBEEF, PC))


class ImageTests(unittest.TestCase):
    def setUp(self):
        base = ROOT / 'tools/scratch'
        base.mkdir(exist_ok=True)
        tmp = tempfile.TemporaryDirectory(dir=base)
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        fixture(self.folder)

    def overwrite(self, addr, data):
        with (self.folder / DDR_FILE).open('r+b') as f:
            put(f, addr, data)

    def test_frames(self):
        image = RamDump(self.folder)
        self.assertEqual(image.warnings, [])
        snap = Snapshot(dump=image)
        self.assertEqual(reply(snap, 'qfThreadInfo'), 'm1,2,3')
        self.assertEqual(reply(snap, 'qsThreadInfo'), 'l')
        self.assertEqual(reply(snap, 'pd'), words(SP).hex())
        self.assertEqual(reply(snap, 'Hg2'), 'OK')
        self.assertEqual(reply(snap, 'p0'), 'xxxxxxxx')
        self.assertEqual(reply(snap, 'p4'), words(0x44).hex())
        self.assertEqual(reply(snap, 'p19'), words(0x33).hex())
        self.assertEqual(reply(snap, 'pf'), words(0x07330038).hex())
        self.assertEqual(reply(snap, 'Hg3'), 'OK')
        self.assertEqual(reply(snap, 'pc'), words(0x99).hex())
        self.assertEqual(reply(snap, 'pf'), words(PC).hex())
        self.assertEqual(reply(snap, 'Hg4'), 'E01')
        self.assertEqual(reply(snap, 'mb0020000,4'), '3412c0d7')
        for request in ('m7fffffc,1', 'm7fffffb,2', 'mb0027fff,2', 'm5ffffff,2'):
            self.assertEqual(reply(snap, request), 'E14')
        self.assertEqual(reply(snap, 'M7000000,1:ab'), 'E01')

    def test_invalid_images(self):
        self.overwrite(EE, b'\0\0')
        with self.assertRaisesRegex(ValueError, 'magic'):
            RamDump(self.folder)
        self.overwrite(EE, b'\xe2\x57')
        self.overwrite(EE + 16, b'!')
        with self.assertRaisesRegex(ValueError, 'differ'):
            RamDump(self.folder)
        (self.folder / EE_FILE).write_bytes(bytes(780))
        with self.assertRaisesRegex(ValueError, 'checksum'):
            RamDump(self.folder)
        (self.folder / DDR_FILE).write_bytes(bytes(64))
        with self.assertRaisesRegex(ValueError, 'expected'):
            RamDump(self.folder)

    def test_regions_and_origin(self):
        self.overwrite(SP, words(0x55AA))
        self.overwrite(TX_CURRENT, words(TCB + 256))
        (self.folder / DTCM_FILE).unlink()
        image = RamDump(self.folder)
        self.assertIn('stack copy differs', ' '.join(image.warnings))
        self.assertEqual(image.words(SP, 1), (0x55AA,))
        self.assertEqual(len(image.threads), 4)
        self.assertEqual(image.threads[2].regs, {})  # stale current task SP
        self.assertEqual(reply(Snapshot(dump=image), 'mb0020000,1'), 'E14')
        self.overwrite(0x0676CBAE, bytes(16))
        with self.assertRaisesRegex(ValueError, 'BETA0905 mismatch'):
            RamDump(self.folder)

    def test_thread_pages(self):
        image = RamDump(self.folder)
        image.threads *= 43
        snap = Snapshot(dump=image)
        self.assertEqual(len(reply(snap, 'qfThreadInfo').split(',')), 128)
        self.assertEqual(reply(snap, 'qsThreadInfo'), 'm81')
        self.assertEqual(reply(snap, 'qsThreadInfo'), 'l')
        self.assertEqual(reply(snap, 'T81'), 'OK')
        self.assertEqual(reply(snap, 'T82'), 'E01')
        self.assertEqual(reply(snap, 'Hg81'), 'OK')
        self.assertIn(b'reactor', bytes.fromhex(reply(snap, 'qThreadExtraInfo,81')))

    def test_invalid_tasks(self):
        self.overwrite(TCB + 0x108, words(0xD4000000))
        image = RamDump(self.folder)
        self.assertEqual(image.threads[1].regs, {})
        self.assertIn('bad SP', image.warnings[0])
        self.overwrite(TCB + 0x88, words(TCB))
        image = RamDump(self.folder)
        self.assertEqual(len(image.threads), 1)
        self.assertIn('cycle', image.warnings[0])

    def test_cfi_guards(self):
        image = RamDump(self.folder)
        oslo_cfi.check_app(image, APP / 'net_demo.elf')
        self.assertEqual(oslo_cfi.SITES[0].source, 0x06B02F58 + 0x7398)
        self.assertEqual(len(oslo_cfi.SITES), 7)
        with redirect_stderr(io.StringIO()) as warnings:
            self.assertIsNone(oslo_cfi.build(image))
        for site in oslo_cfi.SITES:
            self.assertIn('skipping ' + site.name, warnings.getvalue())
        # A single genuine leaf site must not authorize any other rule.
        save = 0x06949820
        self.overwrite(save, bytes.fromhex('ffffa0e800100fe1001080e5'))
        with redirect_stderr(io.StringIO()):
            blob = oslo_cfi.build(RamDump(self.folder))
        self.assertIn(b'ee_save', blob)
        self.assertNotIn(b'tx_wait', blob)
        self.assertIn(words(0x06949824, 8), blob)
        helper = self.folder / 'sample.elf'
        helper.write_bytes(blob)
        frames = subprocess.check_output(['arm-none-eabi-readelf', '--debug-dump=frames', helper])
        self.assertIn(b'pc=06949824..0694982c', frames)
        self.assertEqual(frames.count(b' FDE '), 1)
        self.overwrite(save, b'\x00')  # corrupt prologue outside the eight-byte FDE
        self.overwrite(0x07330010, b'\xff' * 8)
        image = RamDump(self.folder)
        with redirect_stderr(io.StringIO()):
            self.assertIsNone(oslo_cfi.build(image))
        with self.assertRaisesRegex(ValueError, 'APP ELF mismatch'):
            oslo_cfi.check_app(image, APP / 'net_demo.elf')
        with self.assertRaisesRegex(ValueError, 'ELF32'):
            oslo_cfi.check_app(image, self.folder / EE_FILE)

    def launch(self, directory, *commands):
        cmd = [sys.executable, '-B', 'tools/crash_gdb.py', '--ramdump', str(directory),
               '--elf', 'dist/net_demo/net_demo.elf', '--batch']
        for op in commands:
            cmd += ['-ex', op]
        run = subprocess.run(cmd, cwd=ROOT, timeout=150, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        output = run.stdout.decode('utf-8', 'replace')
        self.assertEqual(run.returncode, 0)
        self.assertNotIn('Error in sourced command file', output)
        self.assertIn('detached]', output)
        return output

    def test_gdb_fallback(self):
        directory = self.folder / 'sample & spaces'
        directory.mkdir()
        fixture(directory)
        output = self.launch(directory, 'bt 3')
        self.assertIn('0/7 sites verified', output)
        self.assertNotIn('add symbol table', output)
        self.assertIn('net_demo::rust_main', output)

    def test_gdb(self):
        cmd = ['arm-none-eabi-gdb', '-nx', '-nh', '-batch', '-iex', 'set auto-load off']
        folder = self.folder.relative_to(ROOT).as_posix()
        for op in ('file dist/net_demo/net_demo.elf', 'set remotetimeout 5',
                   f'target remote | python -B tools/crash_gdb.py --stdio --ramdump {folder}',
                   'info threads', 'bt 3', 'x/wx $sp+1204', 'set language c', 'x/wx &__bss_start',
                   'set language auto', 'x/wx 0xb0020000',
                   'thread 2', 'info registers sp r4 r0', 'thread 3', 'info registers sp r12',
                   'bt 3', 'thread 1', 'detach'):
            cmd += ['-ex', op]
        run = subprocess.run(cmd, cwd=ROOT, timeout=120, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        out = run.stdout.decode('utf-8', 'replace')
        print(out, flush=True)
        self.assertEqual(run.returncode, 0)
        for marker in ('rust_mai tcb=', 'writer tcb=', 'reactor tcb=', '0xcafed00d', '0xd7c01234',
                       '0x06809617', '0x7105000', '0x7109000', 'detached]'):
            self.assertIn(marker, out)
        self.assertRegex(out, r'(?m)^r0\s+<unavailable>')
        self.assertRegex(out, r'(?m)^r4\s+0x44\b')
        self.assertRegex(out, r'(?m)^r12\s+0x99\b')
        self.assertGreaterEqual(out.count('net_demo::rust_main'), 2)
        self.assertGreaterEqual(out.count('#2  0x06809616'), 2)

    @unittest.skipUnless(os.environ.get('EC200A_TEST_RAMDUMP'), 'optional private 20261227 sample')
    def test_real_net_demo(self):
        out = self.launch(os.environ['EC200A_TEST_RAMDUMP'], 'info threads', 'thread 1', 'bt 4',
                          'x/wx $sp+44', 'thread 184', 'bt 6', 'frame 4', 'x/wx $sp+1204',
                          'thread 186', 'bt 4', 'thread 187', 'bt 4')
        # Keep the full private thread list and registers out of test logs.
        tasks = re.findall(r'(?m)^\*? *([0-9]+) +Thread +\d+ +\(.*? tcb=', out)
        self.assertEqual(list(map(int, tasks)), list(range(1, 188)))
        sections = re.split(r'\[Switching to thread (\d+) ', out)
        self.assertEqual(sections[1::2], ['1', '184', '186', '187'])
        markers = [('7/7 sites verified', 'contexts=187'),
                   ('ee_save', 'ee_entry', 'assert_entry', '0x06a21b9a', '0x06a21b9b'),
                   ('tx_wait', 'osa_wait', 'ql_wait', 'net_demo::rust_main', 'main.rs:1326',
                    'embassy.rs:425', '0x715830c:', '0x00003460'),
                   ('tx_sleep', 'net_reactor_entry', 'async_io.rs:408'),
                   ('tx_sleep', 'net_bg_worker', 'main.rs:427')]
        for section, expected in zip(sections[::2], markers):
            for token in expected:
                self.assertTrue(token in section, f'missing GDB evidence: {token}')


if __name__ == '__main__':
    unittest.main(verbosity=2)
