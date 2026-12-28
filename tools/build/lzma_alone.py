#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""lzma_alone.py -- compress a flat APP image into the LZMA-alone `app.bin` the
EC200A LOGO loader / OBM expect.

Header (13 bytes, verified against the original vendor app.bin):
    [0]      props   = 0x5D  (lc=3, lp=0, pb=2)
    [1..4]   dict    = 0x00100000 (1 MiB, LE32)
    [5..12]  outSize = uncompressed length (LE64; the loader only reads the low
                       32 bits; value == real length, no EOS marker required)

The loader reads at most 0x90000 bytes from flash 0xE70000 and checks the first
dword (`0x1000005D`), so compressed length must be <= 0x90000.

Usage:
    python -B tools/build/lzma_alone.py dist/bringup/bringup.raw.bin dist/bringup/app.bin
"""
import argparse
import hashlib
import lzma
import struct
import sys
from pathlib import Path

PROPS = 0x5D
DICT = 1 << 20
MAX_COMPRESSED = 0x90000


FILT = [{'id': lzma.FILTER_LZMA1, 'dict_size': DICT, 'lc': 3, 'lp': 0, 'pb': 2}]


def compress(raw: bytes) -> bytes:
    """13-byte header (props 0x5D, dict 1 MiB, outSize = len(raw)) + raw LZMA1
    payload with EOS marker (FORMAT_RAW).  This is the generation method that
    was verified on the device and matches the vendor app.bin layout."""
    payload = lzma.compress(raw, format=lzma.FORMAT_RAW, filters=FILT)
    header = bytes([PROPS]) + struct.pack('<I', DICT) + struct.pack('<Q', len(raw))
    return header + payload


def validate(app: bytes, raw: bytes) -> None:
    if len(app) < 13:
        raise SystemExit('ERROR: app.bin shorter than 13-byte LZMA-alone header')
    if app[0] != PROPS:
        raise SystemExit('ERROR: props byte %#x != 0x5D' % app[0])
    if struct.unpack_from('<I', app, 1)[0] != DICT:
        raise SystemExit('ERROR: dict != 1 MiB')
    outsz = struct.unpack_from('<Q', app, 5)[0]
    if outsz != len(raw):
        raise SystemExit('ERROR: header outSize %d != raw length %d' % (outsz, len(raw)))
    if len(app) > MAX_COMPRESSED:
        raise SystemExit('ERROR: compressed app %d > loader limit 0x90000' % len(app))
    # NOTE: the payload is decoded as raw LZMA1 (that is what the loader does
    # after reading the 13-byte header itself).  `lzma.decompress(FORMAT_ALONE)`
    # is NOT used: liblzma versions disagree about known-outSize streams that
    # still carry an EOS marker (python 3.12 / liblzma rejects them).
    try:
        dec = lzma.decompress(app[13:], format=lzma.FORMAT_RAW, filters=FILT)
    except lzma.LZMAError as e:
        raise SystemExit('ERROR: raw LZMA1 payload decode failed: %s' % e)
    if dec != raw:
        raise SystemExit('ERROR: LZMA round-trip mismatch (%d != %d)' % (len(dec), len(raw)))


def main():
    ap = argparse.ArgumentParser(description='Compress a flat APP image into LZMA-alone app.bin')
    ap.add_argument('raw', help='input flat image (objcopy -O binary)')
    ap.add_argument('app', help='output LZMA-alone app.bin')
    a = ap.parse_args()
    raw = Path(a.raw).read_bytes()
    if not raw:
        raise SystemExit('ERROR: empty input image: %s' % a.raw)
    app = compress(raw)
    validate(app, raw)
    Path(a.app).parent.mkdir(parents=True, exist_ok=True)
    Path(a.app).write_bytes(app)
    print('LZMA-alone : %s' % a.app)
    print('  raw      : %d bytes  sha256 %s' % (len(raw), hashlib.sha256(raw).hexdigest()))
    print('  app.bin  : %d bytes  sha256 %s' % (len(app), hashlib.sha256(app).hexdigest()))
    print('  header   : props=%#x dict=%#x outSize=%d  (limit 0x90000, ok)' % (app[0], struct.unpack_from('<I', app, 1)[0], len(raw)))


if __name__ == '__main__':
    main()
