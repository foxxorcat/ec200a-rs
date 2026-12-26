"""Host-only unit tests and real arm-none-eabi-gdb sessions. Run from repo root."""
import io
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

from crash_gdb import Snapshot, packet, reply, serve

ROOT = Path(__file__).resolve().parents[1]
# e19adff excerpts. Do not invent the omitted generation, registers or stack rows.
SPI = """PC=0x0680958c LR=0x06809617 SP=0x071846fc
R6=0x0733a8cc R7=0x0733ace0 R8=0x00000003 R9=0x00000010
[SP+0x00] 0x070e0200 0x200001d3 0x0733a8cc 0x0683d553
FATAL text: ASSERT utilities.c:2167 mode=1 expr=Task switch out, But INT disable: 0x37f3"""
I2C = """PC=0x0680958c LR=0x06809617 SP=0x0716487c
R6=0x0733a8cc R7=0x0733ace0 R8=0x00000003 R9=0x00000001
[SP+0x00] 0x07127ec0 0x200001d3 0x0733a8cc 0x0683d553
FATAL text: ASSERT utilities.c:2167 mode=1 expr=Task switch out, But INT disable: 0xd85"""


class Protocol(unittest.TestCase):
    def test_partial(self):
        snap = Snapshot.parse(SPI.splitlines())
        self.assertIn('utilities.c:2167', snap.fatal)
        self.assertEqual(len(reply(snap, 'g')), 17 * 8)
        self.assertEqual(reply(snap, 'p6'), 'cca83307')
        self.assertEqual(reply(snap, 'pf'), '8c958006')
        self.assertEqual(reply(snap, 'pc'), 'xxxxxxxx')  # r12
        self.assertEqual(reply(snap, 'p19'), 'xxxxxxxx')  # CPSR
        self.assertEqual(reply(snap, 'm71846fd,4'), '020e07d3')
        for request in ('m71846fb,1', 'm71846fc,11', 'm0,ffffffff', 'm680958c,4'):
            self.assertEqual(reply(snap, request), 'E14')
        for request in ('M0,1:ab', 'X0,1:a', 'P0=ffffffff', 'G00', 'Z0,0,2', 'z1,0,2',
                        'vFlashErase:0,ff', 'c', 's', 'vCont;c', 'qRcmd,00'):
            self.assertEqual(reply(snap, request), 'E01')
        self.assertEqual(reply(snap, 'vMustReplyEmpty'), '')

    def test_large_and_incomplete(self):
        rows = [f'[SP+0x{i:02x}] ' + ' '.join(f'0x{x:08x}' for x in range(i, i+16, 4))
                for i in range(0, 1536, 16)]
        log = ['CRASH generation=2 text_len=0', 'PC=0x1 LR=0x2 SP=0x1000',
               'SPSR=0x13 DFSR=0x10 DFAR=0x200', ' '.join(f'R{i}=0x{i:x}' for i in range(12)),
               *rows, 'CRASH no fatal text']
        snap = Snapshot.parse(SPI.splitlines() + ['[12:46] RX ' + l for l in log])
        self.assertEqual((snap.generation, snap.text_len, len(snap.stack)), ('2', '0', 1536))
        self.assertEqual(reply(snap, 'pb'), '0b000000')
        self.assertEqual(reply(snap, 'p19'), 'xxxxxxxx')
        self.assertEqual(reply(snap, 'm14b4,4'), 'b4040000')
        self.assertEqual(reply(snap, 'm15fc,4'), 'fc050000')
        hole = Snapshot.parse(log[:5] + log[6:])
        self.assertEqual(reply(hole, 'm100f,12'), 'E14')
        for bad in (log + ['CRASH no record'], log + [log[0]], log[:5] + ['R1=0x1234'],
                    ['PC=0 LR=0 SP=fffffffc', rows[0]], log[:5] + ['[SP+0x02] 0x12345678']):
            with self.assertRaises(ValueError):
                Snapshot.parse(bad)

    def test_wire(self):
        output = io.BytesIO()
        serve(Snapshot.parse(I2C.splitlines()), io.BytesIO(
            b'$g#00' + packet('qfThreadInfo') + b'-' + packet('qsThreadInfo') + packet('k')), output)
        self.assertEqual(output.getvalue(), b'-+' + packet('m1') * 2 + b'+' + packet('l') + b'+')


class ArmGdb(unittest.TestCase):
    def check_session(self, app, target, sp, word, r9):
        cmd = ['arm-none-eabi-gdb', '-nx', '-nh', '-batch', '-iex', 'set auto-load off']
        for action in (f'file dist/{app}/{app}.elf', 'set remotetimeout 5', 'target remote ' + target,
                       'info threads', 'info registers', 'x/4wx $sp', 'info line rust_main', 'detach'):
            cmd += ['-ex', action]
        run = subprocess.run(cmd, cwd=ROOT, timeout=120, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        out = run.stdout.decode('utf-8', 'replace').replace('\\', '/')
        self.assertEqual(run.returncode, 0, out)
        for reg, value in {'pc': '0x680958c', 'lr': '0x6809617', 'sp': sp, 'r6': '0x733a8cc',
                           'r7': '0x733ace0', 'r8': '0x3', 'r9': r9, 'r0': '<unavailable>',
                           'r12': '<unavailable>', 'cpsr': '<unavailable>'}.items():
            self.assertRegex(out, rf'(?m)^{reg}\s+{value}\s')
        self.assertRegex(out, rf'{sp}:\s+{word}\s+0x200001d3\s+0x0733a8cc\s+0x0683d553')
        self.assertRegex(out, rf'Line \d+ of ".*apps/{app}/src/main.rs" starts at address .*rust_main')
        self.assertIn('Thread 1 (CRASH snapshot)', out)
        self.assertIn('detached]', out)
        print(next(line for line in out.splitlines() if 'starts at address' in line), flush=True)

    def test_spi_stdio(self):
        scratch = ROOT / 'tools/scratch'
        scratch.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch) as tmp:
            path = Path(tmp) / 'spi.log'
            path.write_text(SPI, encoding='utf-8')
            target = '| python -B tools/crash_gdb.py --stdio ' + path.relative_to(ROOT).as_posix()
            self.check_session('net_demo', target, '0x71846fc', '0x070e0200', '0x10')

    def test_i2c_tcp(self):
        with subprocess.Popen([sys.executable, '-B', 'tools/crash_gdb.py', '--port', '0'], cwd=ROOT,
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as server:
            try:
                server.stdin.write(I2C)
                server.stdin.close()
                self.assertIn('utilities.c:2167', server.stderr.readline())
                target = server.stderr.readline().strip().removeprefix('target remote ')
                self.assertTrue(re.fullmatch(r'127\.0\.0\.1:\d+', target), target)
                self.check_session('periph_demo', target, '0x716487c', '0x07127ec0', '0x1')
                self.assertEqual(server.wait(timeout=5), 0)
            finally:
                if server.poll() is None:
                    server.kill()


if __name__ == '__main__':
    unittest.main(verbosity=2)
