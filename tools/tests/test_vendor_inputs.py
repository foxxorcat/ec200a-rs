"""Offline SDK bootstrap tests. Set EC200A_VENDOR_CACHE for the real ZIP check."""
import hashlib
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'build'))
import vendor_inputs as sdk


class VendorInputs(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / '独立 SDK'
        self.cache = Path(tmp.name) / 'cache'
        self.cache.mkdir()
        self.fw = self.root / 'vendor' / sdk.FW
        self.exe = self.root / 'tools' / 'swdconsole' / sdk.ENGINE
        network = patch('urllib.request.urlopen', side_effect=AssertionError('unexpected network'))
        network.start()
        self.addCleanup(network.stop)

    def test_missing_offline_input(self):
        with self.assertRaisesRegex(ValueError, 'Offline: missing'):
            sdk.prepare(self.root, self.cache, True)
        self.assertFalse(self.fw.exists())

    def test_reject_bad_cache_without_network_fallback(self):
        source = self.cache / sdk.FW
        source.write_bytes(b'wrong')
        with self.assertRaisesRegex(ValueError, 'regular file'):
            sdk.prepare(self.root, self.cache, False)
        with patch.dict(sdk.DOWNLOADS, {sdk.FW: (5, hashlib.sha256(b'right').hexdigest())}):
            with self.assertRaisesRegex(ValueError, 'SHA-256 mismatch'):
                sdk.prepare(self.root, self.cache, False)
        self.assertFalse(self.fw.exists())
        self.assertFalse(self.exe.exists())

    def test_mismatched_destination_is_preserved(self):
        self.fw.parent.mkdir(parents=True)
        self.fw.write_bytes(b'keep')
        with self.assertRaises(ValueError):
            sdk.prepare(self.root, self.cache, False)
        self.assertEqual(self.fw.read_bytes(), b'keep')

    def test_firmware_only_never_touches_flash_tools(self):
        raw = self.cache / sdk.FW
        raw.write_bytes(b'zip')
        # An unrelated or invalid engine already present must be left alone.
        self.exe.parent.mkdir(parents=True)
        self.exe.write_bytes(b'keep')
        with patch.dict(sdk.DOWNLOADS, {sdk.FW: (3, hashlib.sha256(b'zip').hexdigest())}), \
                patch.object(sdk, 'REFERENCE', (5, hashlib.sha256(b'image').hexdigest())), \
                patch.object(sdk, 'expand_firmware', side_effect=lambda _, p: p.write_bytes(b'image')):
            sdk.prepare(self.root, self.cache, True, flash_tools=False)
            sdk.prepare(self.root, None, True, flash_tools=False)
        self.assertEqual(self.fw.read_bytes(), b'image')
        self.assertEqual(self.exe.read_bytes(), b'keep')

    def test_unix_offline_python_requires_only_local_wheel(self):
        # Simulate the Unix layout without changing the host's pathlib flavour.
        with patch.object(sdk, 'ROOT', self.root), patch.object(sdk, 'os') as host, \
                patch.object(sdk.subprocess, 'run') as command:
            host.name = 'posix'
            host.environ = {}
            command.return_value.returncode = 1
            (self.root / 'tools').mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, 'Offline:'):
                sdk.setup_python(None, True)
            sdk.setup_python(self.cache, True)
            install, = [c.args[0] for c in command.call_args_list if 'install' in c.args[0]]
            self.assertEqual(install[0], self.root / 'tools/.venv/bin/python3')
            self.assertIn('--no-index', install)
            self.assertEqual(install[install.index('--find-links') + 1], self.cache.resolve())
            self.assertIn('--only-binary=:all:', install)
            self.assertIn('capstone==5.0.7', install)

    def test_verify_converted_input_before_publication(self):
        def invalid_zip(_, target):
            target.write_bytes(b'invalid')

        with patch.object(sdk, 'acquire', return_value=None), \
                patch.object(sdk, 'expand_firmware', side_effect=invalid_zip):
            with self.assertRaises(ValueError):
                sdk.prepare(self.root, self.cache, True)
        self.assertFalse(self.fw.exists())
        self.assertFalse(self.exe.exists())

    @unittest.skipUnless(os.environ.get('EC200A_VENDOR_CACHE'), 'requires official downloads')
    def test_real_archives_and_reuse(self):
        sdk.prepare(self.root, Path(os.environ['EC200A_VENDOR_CACHE']), True)
        before = {p: p.stat().st_mtime_ns for p in (self.fw, self.exe)}
        sdk.prepare(self.root, None, True)
        self.assertEqual(before, {p: p.stat().st_mtime_ns for p in self.root.rglob('*') if p.is_file()})
        sdk.check(self.fw, sdk.REFERENCE)
        sdk.check(self.exe, sdk.CONSOLE)


if __name__ == '__main__':
    unittest.main()
