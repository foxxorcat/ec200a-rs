# -*- coding: utf-8 -*-
#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pack_zip.py -- build a QFlash-USB-recognised single-layer ZIP for EC200A
from the BETA0002 (BETA0905) vendor package, laid out like BETA0001's ZIP.

Policy: borrow the LAYOUT, never the IMAGES.
  * layout template (`--layout-ref`, default vendor/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip):
    single-layer shape `<X>/` + `<X>/changelog.md` + `<X>/<X>/` + `<X>/Quectel_Disclaimer_*.pdf`
    and the per-file compression rules (app.bin stored; *_fbf.bin deflate;
    FALCON_LWG / rf_lzma stored; rest deflate).  No image byte is taken from it.
  * content source (`--src`, default vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip, BETA0002):
    100% of the image bytes.  The duplicate inner package `<X>/<X>.bin` is dropped
    (single-layer layout has no inner .bin); `platform_config.json` and
    `FLCN/hotfix.bin` are kept.  Per-entry zip metadata is copied from the source.
  * `--roundtrip`: nothing changed (pure BETA0002 content).
    `--app app.bin` / `--raw raw.bin`: replace ONLY `app.bin` and the FBF APP
    window (BETA0905: data @0x1966a0, window 0x60000, descriptor @0x1a918,
    size@0x1a930, check32@0x1a948; everything else byte-identical to BETA0002).
  * HARD assertions: source FBF must be `*_BETA0905_fbf.bin` with 9,534,100 bytes
    and the OSLO image 6,111,232 bytes; the BETA0001 / BETA0606 FBF (9,418,516)
    and OSLO (6,021,120) are rejected.

Usage:
    python tools/pack_zip.py --roundtrip --out dist/bringup/..._orig_roundtrip.zip
    python tools/pack_zip.py --app dist/bringup/app.bin --out dist/bringup/..._bringup.zip
"""

import argparse
import hashlib
import lzma
import os
import struct
import sys
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
VENDOR = os.path.join(ROOT, 'vendor')

# layout/compression template ONLY (release BETA0001, FBF BETA0606)
LAYOUT_REF_DEFAULT = os.path.join(VENDOR, 'QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip')
# content source (release BETA0002, FBF BETA0905) -- 100% of image bytes
SRC_DEFAULT = os.path.join(VENDOR, 'QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip')

# BETA0905 (BETA0002) expected identity
BETA0905_FBF_SIZE = 9534100
BETA0905_FBF_NAME = 'EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin'
BETA0905_CP_SIZE = 6111232          # FALCON_CP_MIFI_TX_lzma.bin = OSLO image
BETA0905_TOP = 'QPY_OCPU_BETA0002_EC200A_CNHA_FW'
# BETA0606 (BETA0001) -- must NEVER appear
BETA0606_FBF_SIZE = 9418516
BETA0606_CP_SIZE = 6021120

# ---- FBF APP packing constants (BETA0905) ---------------------------------
TBL = 0x1a814
APP_IDX = 5
APP_OFF = 0x1966a0
APP_WINDOW = 0x60000


def xor32(data, size=None):
    if size is None:
        size = len(data)
    x = 0
    for i in range(0, size & ~3, 4):
        x ^= struct.unpack_from('<I', data, i)[0]
    return x & 0xffffffff


def lzma_alone_compress(raw, dict_size=1 << 20, lc=3, lp=0, pb=2):
    c = lzma.compress(raw, format=lzma.FORMAT_ALONE, filters=[{
        'id': lzma.FILTER_LZMA1, 'dict_size': dict_size, 'lc': lc, 'lp': lp, 'pb': pb}])
    c = bytearray(c)
    c[5:13] = struct.pack('<Q', len(raw))
    return bytes(c)


def app_window(fbf, app_blk=0x17c, tbl=None, n=13):
    """Bytes available for the APP image: from its block to the next image block."""
    if tbl is None:
        tbl = TBL
    blks = [struct.unpack_from('<I', fbf, tbl + i * 0x34 + 0x14)[0] for i in range(n)]
    nxt = [b for b in blks if b > app_blk]
    return (min(nxt) - app_blk) * 0x1000 if nxt else APP_WINDOW


def build_fbf(new_app, base_fbf):
    """Patch ONLY the APP window + descriptor size/check32 of a base FBF.

    Returns (new_fbf_bytes, info).  Raises ValueError when the compressed APP
    does not fit the window or is not valid LZMA-alone.
    """
    fbf = bytearray(base_fbf)
    ent = TBL + APP_IDX * 0x34
    idn = bytes(fbf[ent:ent + 4])
    en, pn, er, ty, blk, sz, fa = struct.unpack_from('<7I', fbf, ent + 4)
    assert idn == b'\x00PPA' and blk == 0x17c and fa == 0xE70000, 'unexpected APP descriptor'
    win = app_window(fbf, blk)
    comp = new_app
    size = (len(comp) + 3) & ~3
    if size > win:
        raise ValueError('compressed APP 0x%x > 0x%x window' % (len(comp), win))
    raw = lzma_payload_raw(comp)
    block = comp + b'\xff' * (size - len(comp))
    ck = xor32(block, size)
    new = bytearray(fbf)
    new[APP_OFF:APP_OFF + win] = block + b'\xff' * (win - len(block))
    struct.pack_into('<I', new, ent + 0x18, size)
    struct.pack_into('<I', new, ent + 0x30, ck)
    info = dict(ent=ent, idn=idn, erase=er, type=ty, blk=blk, flash=fa,
                window=win, comp_len=len(comp), raw_len=len(raw), size=size,
                check32=ck, block=block)
    return bytes(new), info


def sha256(b):
    return hashlib.sha256(b).hexdigest()


def base_name(n):
    return n.rstrip('/').rsplit('/', 1)[-1]


LZMA_FILT = [{'id': lzma.FILTER_LZMA1, 'dict_size': 1 << 20, 'lc': 3, 'lp': 0, 'pb': 2}]


def lzma_payload_raw(app):
    """Decode the raw LZMA1 payload after the 13-byte LZMA-alone header."""
    return lzma.decompress(app[13:], format=lzma.FORMAT_RAW, filters=LZMA_FILT)


def lzma_check(app, what='app'):
    """Validate the LZMA-alone header + payload; return the raw image bytes."""
    if len(app) < 13:
        raise SystemExit('ERROR: %s shorter than the 13-byte LZMA-alone header' % what)
    if app[0] != 0x5D:
        raise SystemExit('ERROR: %s props byte %#x != 0x5D' % (what, app[0]))
    if struct.unpack_from('<I', app, 1)[0] != (1 << 20):
        raise SystemExit('ERROR: %s dict != 1 MiB' % what)
    hdr = struct.unpack_from('<Q', app, 5)[0]
    try:
        raw = lzma_payload_raw(app)
    except lzma.LZMAError as e:
        raise SystemExit('ERROR: %s payload decode failed: %s' % (what, e))
    if hdr != len(raw):
        raise SystemExit('ERROR: %s header outSize %d != decoded %d' % (what, hdr, len(raw)))
    return raw


def read_src_entries(src_path):
    """Load BETA0002 release ZIP -> (top_dir, [(ZipInfo, data_or_None)], skipped names)."""
    z = zipfile.ZipFile(src_path)
    infos = z.infolist()
    if not infos or not infos[0].is_dir():
        raise SystemExit('ERROR: content source ZIP has no top-level directory: %s' % src_path)
    top = infos[0].filename.rstrip('/')
    inner_bin = '%s/%s.bin' % (top, top)
    entries, skipped = [], []
    seen_inner_bin = 0
    for inf in infos:
        if inf.filename == inner_bin:
            seen_inner_bin += 1
            skipped.append(inf.filename)
            continue
        data = None if inf.is_dir() else z.read(inf)
        entries.append((inf, data))
    if seen_inner_bin != 1:
        raise SystemExit('ERROR: expected exactly one inner package %r in source, got %d' % (inner_bin, seen_inner_bin))
    # sanity: nested same-name dir
    if ('%s/%s/' % (top, top)) not in [i.filename for i in infos]:
        raise SystemExit('ERROR: source top dir %r has no nested same-name dir' % top)
    return top, entries, skipped


def find_file(entries, basename):
    hits = [(i, d) for i, d in entries if (not i.is_dir()) and base_name(i.filename) == basename]
    if len(hits) != 1:
        raise SystemExit('ERROR: expected exactly one %r in content source, got %d' % (basename, len(hits)))
    return hits[0]


def check_beta0002_identity(entries, layout_ref):
    """Hard assertions: the content source MUST be BETA0002 / BETA0905 (never BETA0001/BETA0606)."""
    fbf_inf, fbf = find_file(entries, BETA0905_FBF_NAME)
    if fbf_inf.file_size != BETA0905_FBF_SIZE or len(fbf) != BETA0905_FBF_SIZE:
        raise SystemExit('ERROR: FBF is not BETA0905: %r size=%d (want %d). BETA0606=%d is FORBIDDEN.'
                         % (fbf_inf.filename, len(fbf), BETA0905_FBF_SIZE, BETA0606_FBF_SIZE))
    # compare against the layout reference (BETA0001) FBF: must differ
    zr = zipfile.ZipFile(layout_ref)
    ref_fbfs = [i for i in zr.infolist() if (not i.is_dir()) and base_name(i.filename).endswith('_fbf.bin')]
    if len(ref_fbfs) == 1:
        rfbf = zr.read(ref_fbfs[0])
        if len(rfbf) == BETA0606_FBF_SIZE and sha256(fbf) == sha256(rfbf):
            raise SystemExit('ERROR: content source FBF == BETA0606 FBF (FORBIDDEN)')
    cp_inf, cp = find_file(entries, 'FALCON_CP_MIFI_TX_lzma.bin')
    if len(cp) != BETA0905_CP_SIZE:
        raise SystemExit('ERROR: OSLO image FALCON_CP_MIFI_TX_lzma.bin size=%d (want BETA0905 %d; BETA0606=%d FORBIDDEN)'
                         % (len(cp), BETA0905_CP_SIZE, BETA0606_CP_SIZE))
    app_inf, app = find_file(entries, 'app.bin')
    return fbf_inf, fbf, cp_inf, cp, app_inf, app


def layout_ref_info(layout_ref):
    """Read BETA0001 ZIP for LAYOUT ONLY -> (top, infos, {basename: compress_type})."""
    z = zipfile.ZipFile(layout_ref)
    infos = z.infolist()
    top = infos[0].filename.rstrip('/')
    ct = {}
    for inf in infos:
        if not inf.is_dir():
            ct[base_name(inf.filename)] = inf.compress_type
    return top, infos, ct


def check_layout(layout_ref, out_infos, top):
    """Structural assertions: out is a single-layer ZIP in BETA0001's shape."""
    _, ref_infos, ref_ct = layout_ref_info(layout_ref)
    errs = []
    names = [i.filename for i in out_infos]
    if not names[0] == top + '/':
        errs.append('first entry is not top dir: %r' % names[0])
    if names[1] != top + '/changelog.md':
        errs.append('second entry is not %s/changelog.md: %r' % (top, names[1]))
    if names[2] != '%s/%s/' % (top, top):
        errs.append('third entry is not nested dir: %r' % names[2])
    if not names[-1].startswith(top + '/Quectel_Disclaimer_') or not names[-1].endswith('.pdf'):
        errs.append('last entry is not top-level Quectel disclaimer pdf: %r' % names[-1])
    inner = '%s/%s/' % (top, top)
    for n in names[3:-1]:
        if not n.startswith(inner):
            errs.append('entry not under nested dir: %r' % n)
    # no unexpected top-level entries (only: top dir, top/changelog.md, top/pdf, nested dir)
    bad_top = [n for n in names if n not in (top + '/', top + '/changelog.md', names[-1]) and not n.startswith(inner)]
    if bad_top:
        errs.append('unexpected top-level entries: %r' % bad_top[:4])
    if any(n.lower().endswith('.bin') and n.count('/') == 1 for n in names):
        errs.append('inner .bin package found at top level (must not exist in single-layer layout)')
    # compression rule: same basenames as BETA0001 use BETA0001's compress_type
    by_name = {base_name(i.filename): i for i in out_infos if not i.is_dir()}
    for bn, rct in ref_ct.items():
        if bn in by_name and bn not in ('changelog.md',):
            if by_name[bn].compress_type != rct:
                errs.append('compress_type mismatch for %s: out=%d layout-ref=%d' % (bn, by_name[bn].compress_type, rct))
    extras = {'platform_config.json': 0, 'hotfix.bin': 8}
    for bn, rct in extras.items():
        if bn in by_name and by_name[bn].compress_type != rct:
            errs.append('compress_type mismatch for extra %s: out=%d want=%d' % (bn, by_name[bn].compress_type, rct))
    if by_name.get('app.bin') is not None and by_name['app.bin'].compress_type != 0:
        errs.append('app.bin must be stored (ct=0)')
    if by_name.get(BETA0905_FBF_NAME) is not None and by_name[BETA0905_FBF_NAME].compress_type != 8:
        errs.append('*_fbf.bin must be deflated (ct=8)')
    return errs


def write_single_layer_zip(out_path, entries):
    """Write entries ([(ZipInfo template, data)]) with template metadata preserved."""
    tmp = out_path + '.tmp'
    with zipfile.ZipFile(tmp, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=6, allowZip64=True) as z:
        for inf, data in entries:
            zi = zipfile.ZipInfo(inf.filename, date_time=inf.date_time)
            for k in ('compress_type', 'flag_bits', 'external_attr', 'internal_attr',
                      'create_system', 'create_version', 'extract_version', 'extra', 'comment'):
                setattr(zi, k, getattr(inf, k))
            zi.compress_type = inf.compress_type
            z.writestr(zi, b'' if inf.is_dir() else data)
    os.replace(tmp, out_path)


def main():
    ap = argparse.ArgumentParser(description='Pack EC200A single-layer QFlash ZIP: layout from BETA0001, images 100% BETA0002')
    ap.add_argument('--src', default=None,
                    help='BETA0002 content source ZIP (default: %s)' % os.path.basename(SRC_DEFAULT))
    ap.add_argument('--layout-ref', default=LAYOUT_REF_DEFAULT,
                    help='BETA0001 ZIP used ONLY as layout/compression template (default: 0001 reference)')
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument('--app', help='NEW compressed APP image (LZMA-alone, real out-size in header)')
    g.add_argument('--raw', help='NEW uncompressed APP image; compressed here and verified')
    g.add_argument('--roundtrip', action='store_true', help='no content change: pure BETA0002 pack (all files original)')
    ap.add_argument('--out', required=True, help='output ZIP path')
    ap.add_argument('--fbf-out', help='where to write the FBF (default: <out-stem>_fbf.bin)')
    ap.add_argument('--report', help='write the change report text to this file too')
    args = ap.parse_args()

    src_path = args.src
    if src_path is None:
        src_path = SRC_DEFAULT if os.path.exists(SRC_DEFAULT) else SRC_FALLBACK
    if not os.path.exists(src_path):
        raise SystemExit('ERROR: content source ZIP not found: %s' % src_path)
    if not os.path.exists(args.layout_ref):
        raise SystemExit('ERROR: layout reference ZIP not found: %s' % args.layout_ref)

    top, entries, skipped = read_src_entries(src_path)
    fbf_inf, fbf, cp_inf, cp, app_inf, app_src = check_beta0002_identity(entries, args.layout_ref)
    if top != BETA0905_TOP:
        raise SystemExit('ERROR: content source top dir %r != expected BETA0002 top dir %r' % (top, BETA0905_TOP))

    lines = []
    def emit(s=''):
        print(s)
        lines.append(s)

    emit('=' * 100)
    emit('pack_zip.py  (single-layer layout from BETA0001; ALL images 100% from BETA0002/BETA0905)')
    emit('=' * 100)
    emit('layout template : %s  (BETA0001 zip; paths + compression rules ONLY, no bytes copied)' % args.layout_ref)
    emit('content source  : %s  (BETA0002 zip; 100%% of image bytes)' % src_path)
    emit('source top dir  : %s' % top)
    emit('source entries  : %d  (skipped inner package: %s)' % (len(entries), skipped))

    toks = {i.filename for i, _ in entries}
    changed = []

    app_out = None
    fbf_out = None
    app_info = None
    if args.roundtrip:
        app_out = app_src
        fbf_out = fbf
        app_info = {'mode': 'roundtrip', 'comp': len(app_src), 'raw': None, 'size': None, 'check32': None}
        emit('mode            : roundtrip (no content change; all files == BETA0002 originals)')
    else:
        if args.app:
            app_out = open(args.app, 'rb').read()
        else:
            raw = open(args.raw, 'rb').read()
            app_out = lzma_alone_compress(raw)
            back = lzma_check(app_out, 'compressed raw app')
            if back != raw:
                raise SystemExit('ERROR: LZMA round-trip mismatch')
        raw = lzma_check(app_out, 'app')
        try:
            fbf_out, info = build_fbf(app_out, fbf)
        except ValueError as e:
            raise SystemExit('ERROR: build_fbf: %s' % e)
        win = app_window(fbf)
        if win != 0x60000:
            raise SystemExit('ERROR: BETA0905 APP window=%#x (want 0x60000) -- wrong base FBF?' % win)
        app_info = {'mode': 'app', 'comp': info['comp_len'], 'raw': info['raw_len'], 'size': info['size'],
                    'check32': info['check32'], 'window': info['window']}
        emit('mode            : new APP (compressed %d B, raw %d B) + BETA0905 FBF APP-window patch' % (len(app_out), len(raw)))
        emit('APP             : comp=%#x raw=%#x size=%#x check32=%#010x window=%#x'
             % (len(app_out), len(raw), info['size'], info['check32'], win))
        # replace in entry list
        new_entries = []
        for inf, data in entries:
            if inf.filename == app_inf.filename:
                new_entries.append((inf, app_out)); changed.append(inf.filename)
            elif inf.filename == fbf_inf.filename:
                new_entries.append((inf, fbf_out)); changed.append(inf.filename)
            else:
                new_entries.append((inf, data))
        entries = new_entries
        emit('changed entries : %r' % changed)

    # --- write zip ---
    out = os.path.abspath(args.out)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    write_single_layer_zip(out, entries)

    # --- self checks on written zip ---
    z = zipfile.ZipFile(out)
    out_infos = z.infolist()
    bad = z.testzip()
    if bad is not None:
        raise SystemExit('ERROR: testzip failed: %r' % bad)
    errs = check_layout(args.layout_ref, out_infos, top)
    # hard: FBF in the *written* zip
    wfbf = z.read(fbf_inf.filename)
    if len(wfbf) != BETA0905_FBF_SIZE:
        raise SystemExit('ERROR: written FBF size %d != BETA0905 %d' % (len(wfbf), BETA0905_FBF_SIZE))
    wapp = z.read(app_inf.filename)

    # write FBF artifact
    fbf_out_path = args.fbf_out or (os.path.splitext(out)[0] + '_fbf.bin')
    open(fbf_out_path, 'wb').write(fbf_out)

    emit('')
    emit('output          : %s  (%d bytes, sha256 %s)' % (out, os.path.getsize(out), sha256(open(out, 'rb').read())))
    emit('entries         : %d   (layout-ref BETA0001=21, content source BETA0002=24, -1 inner .bin)' % len(out_infos))
    emit('layout check    : %s' % ('OK (BETA0001 single-layer shape + compression rules)' if not errs else 'FAILED: %r' % errs))
    emit('FBF             : %s' % base_name(fbf_inf.filename))
    emit('  length        : %d  (%s)' % (len(fbf_out), 'BETA0905 OK' if len(fbf_out) == BETA0905_FBF_SIZE else 'WRONG'))
    emit('  sha256        : %s  (BETA0002 original: %s)' % (sha256(fbf_out), sha256(fbf)))
    emit('  fbf artifact  : %s' % fbf_out_path)
    emit('app.bin         : %d bytes sha256 %s  (BETA0002 original: %d bytes %s)'
         % (len(wapp), sha256(wapp), len(app_src), sha256(app_src)))
    emit('OSLO image      : %s  %d bytes sha256 %s  (BETA0002 original)'
         % (base_name(cp_inf.filename), len(cp), sha256(cp)))
    emit('unchanged files : %d  (byte-identical to BETA0002 source)'
         % (len(out_infos) - len(changed)))
    emit('BETA0606 guard  : FALCON_CP size %d != %d(BETA0606); FBF size %d != %d(BETA0606); OK'
         % (len(cp), BETA0606_CP_SIZE, len(fbf_out), BETA0606_FBF_SIZE))
    emit('=' * 100)

    if errs:
        raise SystemExit('ERROR: layout assertions failed: %r' % errs)

    if args.report:
        with open(args.report, 'w', encoding='utf-8', newline='\n') as f:
            f.write('\n'.join(lines) + '\n')


if __name__ == '__main__':
    main()
