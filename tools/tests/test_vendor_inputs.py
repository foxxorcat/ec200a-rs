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
