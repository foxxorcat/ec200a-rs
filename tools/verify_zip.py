# -*- coding: utf-8 -*-
#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""verify_zip.py -- independent verifier for EC200A single-layer QFlash ZIPs.

Policy: layout from BETA0001, content 100% BETA0002 (BETA0905).
  * layout  : vendor/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip defines the single-layer
              shape (`<X>/` + `<X>/changelog.md` + `<X>/<X>/` + `<X>/Quectel_Disclaimer_*.pdf`)
              and the per-file compression rules.
  * content : 100% of the image bytes come from BETA0002
              (vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip).  Only app.bin and the FBF APP
              window may differ from the source.
  * HARD    : the FBF inside the verified ZIP MUST be 9,534,100 bytes (BETA0905);
              the BETA0606 FBF (9,418,516 bytes) is rejected immediately (exit 2).
              FALCON_CP (OSLO) MUST be 6,111,232 bytes (BETA0606's 6,021,120 forbidden).

Checks: A layout/metadata, B content == BETA0002, C FBF (offsets, diff window,
size/check32, 13/13 descriptor self-check, expected rebuild), D zip integrity.

Usage:
    python tools/verify_zip.py --zip dist/bringup/..._orig_roundtrip.zip
    python tools/verify_zip.py --zip dist/bringup/..._bringup.zip --expect-app dist/bringup/app.bin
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
REF1_DEFAULT = os.path.join(VENDOR, 'QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip')   # layout ONLY (BETA0001/BETA0606)
REF2_DEFAULT = os.path.join(VENDOR, 'QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip')  # content source (BETA0002/BETA0905)

# ---- BETA0002 / BETA0905 identity -------------------------------------------------
B2_FBF_NAME = 'EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin'
B2_FBF_SIZE = 9534100
B2_FBF_SHA = 'eebbed2221d8cceb996d08b36200c4ffb57ed33beb62350e3312814d8c6bdcbc'
B2_CP_SIZE = 6111232
B2_CP_SHA = '06e5d5963ae19e43ee8b9da9cfe9ef394b138f0f76f83a00868477d0e40b82bc'
B2_APP_SIZE = 391188
B2_APP_SHA = 'fa5a4a01a2fbcfd44310493eee2ff25b6db9d08bbde17f1bdb9900c8b5858fb8'
B2_TOP = 'QPY_OCPU_BETA0002_EC200A_CNHA_FW'
B2_INNER_BIN = B2_TOP + '/' + B2_TOP + '.bin'
# ---- BETA0001 / BETA0606 (must NOT appear) ---------------------------------------
B1_FBF_SIZE = 9418516
B1_CP_SIZE = 6021120
B1_CP_SHA = '7979af6f31fd2155'  # prefix only; full compare done by size/bytes from REF1

# ---- FBF layout (BETA0905: APP data @0x1966a0, window 0x60000) --------------------
TBL = 0x1a814
APP_IDX = 5
APP_OFF = 0x1966a0
APP_SZ_OFF = 0x1a930          # entry+0x18
APP_CK_OFF = 0x1a948          # entry+0x30
NDESC = 13
B2_APP_SIZE_ORIG = 0x5f814    # original APP compressed size in BETA0905 FBF
B2_APP_CK_ORIG = 0xfea185e8   # original APP check32 in BETA0905 FBF


def sha256(b):
    return hashlib.sha256(b).hexdigest()


def xor32(data, size=None):
    if size is None:
        size = len(data)
    x = 0
    for i in range(0, size & ~3, 4):
        x ^= struct.unpack_from('<I', data, i)[0]
    return x & 0xffffffff


def desc_check(fbf, i):
    """Return (id, blk, size, stored_ck, calc_ck) for descriptor i."""
    e = TBL + i * 0x34
    idn = bytes(fbf[e:e + 4])
    blk = struct.unpack_from('<I', fbf, e + 0x14)[0]
    size = struct.unpack_from('<I', fbf, e + 0x18)[0]
    stored = struct.unpack_from('<I', fbf, e + 0x30)[0]
    off = 0x1a6a0 + blk * 0x1000
    seg = fbf[off:off + (size & ~3)]
    return idn, blk, size, stored, xor32(seg)


def app_window(fbf, app_blk=0x17c, tbl=None, n=13):
    """Bytes available for the APP image: from its block to the next image block."""
    if tbl is None:
        tbl = TBL
    blks = [struct.unpack_from('<I', fbf, tbl + i * 0x34 + 0x14)[0] for i in range(n)]
    nxt = [b for b in blks if b > app_blk]
    return (min(nxt) - app_blk) * 0x1000 if nxt else 0x60000


def build_fbf_expected(new_app, base_fbf):
    """Independent re-implementation of the FBF APP patch (expected bytes)."""
    fbf = bytearray(base_fbf)
    ent = TBL + APP_IDX * 0x34
    idn = bytes(fbf[ent:ent + 4])
    blk = struct.unpack_from('<I', fbf, ent + 0x14)[0]
    fa = struct.unpack_from('<I', fbf, ent + 0x1c)[0]
    if idn != b'\x00PPA' or blk != 0x17c or fa != 0xE70000:
        raise ValueError('unexpected APP descriptor in base FBF')
    win = app_window(fbf, blk)
    size = (len(new_app) + 3) & ~3
    if size > win:
        raise ValueError('compressed APP does not fit the window')
    block = new_app + b'\xff' * (size - len(new_app))
    ck = xor32(block, size)
    new = bytearray(fbf)
    new[APP_OFF:APP_OFF + win] = block + b'\xff' * (win - len(block))
    struct.pack_into('<I', new, ent + 0x18, size)
    struct.pack_into('<I', new, ent + 0x30, ck)
    return bytes(new), dict(window=win, size=size, check32=ck, comp_len=len(new_app))


def output_name(n):
    """Normalize a path: replace the top-level dir with <X>."""
    parts = n.split('/')
    if len(parts) > 1:
        return '<X>/' + '/'.join(parts[1:])
    return n


def main():
    ap = argparse.ArgumentParser(description='Verify EC200A single-layer QFlash ZIP (BETA0002 content, BETA0001 layout)')
    ap.add_argument('--zip', required=True)
    ap.add_argument('--ref', default=REF1_DEFAULT, help='BETA0001 layout reference ZIP')
    ap.add_argument('--src', default=REF2_DEFAULT, help='BETA0002 content source ZIP')
    ap.add_argument('--expect-app', help='expected compressed app.bin; omit for round-trip mode')
    ap.add_argument('--report')
    args = ap.parse_args()

    out_lines = []
    results = []

    def emit(s=''):
        print(s)
        out_lines.append(s)

    def check(ok, name, detail=''):
        results.append(ok)
        emit('[%s] %s%s' % ('PASS' if ok else 'FAIL', name, (' — ' + detail) if detail else ''))

    out_path = os.path.abspath(args.zip)
    ref_path = os.path.abspath(args.ref)
    src_path = os.path.abspath(args.src)
    roundtrip = args.expect_app is None

    zout = zipfile.ZipFile(out_path)
    zref = zipfile.ZipFile(ref_path)
    zsrc = zipfile.ZipFile(src_path)
    out_infos = zout.infolist()
    ref_infos = zref.infolist()
    src_infos = zsrc.infolist()
    out_names = [i.filename for i in out_infos]
    top = out_names[0].rstrip('/') if out_names and out_infos[0].is_dir() else ''
    inner = '%s/%s/' % (top, top)

    emit('output : %s  (%d bytes, sha256 %s)' % (out_path, os.path.getsize(out_path), sha256(open(out_path, 'rb').read())))
    emit('layout : %s  (BETA0001: paths + compression rules only)' % ref_path)
    emit('source : %s  (BETA0002/BETA0905: 100%% of images)' % src_path)
    emit('mode   : %s' % ('roundtrip (no content change)' if roundtrip else ('expect-app ' + args.expect_app)))
    emit('')

    # ---- locate FBF in the output & HARD size guard (must run before anything else smoke) ----
    out_fbf_infos = [i for i in out_infos if (not i.is_dir()) and i.filename.endswith('_fbf.bin')]
    fbf_ok = len(out_fbf_infos) == 1
    out_fbf = zout.read(out_fbf_infos[0]) if fbf_ok else b''
    out_fbf_name = out_fbf_infos[0].filename if fbf_ok else ''
    emit('FBF in output: %r  %d bytes' % (out_fbf_name, len(out_fbf)))
    fatal = None
    if not fbf_ok:
        fatal = 'expected exactly one *_fbf.bin entry, got %d' % len(out_fbf_infos)
    elif len(out_fbf) == B1_FBF_SIZE:
        fatal = ('FATAL: output FBF is %d bytes = BETA0606 FBF (BETA0001 / 9,418,516 B) — FORBIDDEN. '
                 'Must be BETA0002/BETA0905 (%d B). Base-version mix-up!' % (len(out_fbf), B2_FBF_SIZE))
    elif len(out_fbf) != B2_FBF_SIZE:
        fatal = 'FATAL: output FBF is %d bytes; MUST be BETA0905 %d bytes' % (len(out_fbf), B2_FBF_SIZE)
    if fatal:
        emit('')
        emit('[FATAL] ' + fatal)
        emit('=' * 96)
        emit('RESULT: FAIL (fatal: wrong FBF base version)  [%s]' % os.path.basename(out_path))
        emit('=' * 96)
        if args.report:
            open(args.report, 'w', encoding='utf-8', newline='\n').write('\n'.join(out_lines) + '\n')
        sys.exit(2)
    emit('[PASS] Z0 包内 FBF 大小 == 9,534,100 B（BETA0002 / BETA0905；BETA0606=9,418,516 被强制拒绝）')
    results.append(True)

    # ---- reference/source facts ----
    src_top = src_infos[0].filename.rstrip('/')
    src_files = {}
    for inf in src_infos:
        if not inf.is_dir():
            src_files[inf.filename] = zsrc.read(inf)
    ref_files = {}
    for inf in ref_infos:
        if not inf.is_dir():
            ref_files[inf.filename] = zref.read(inf)
    src_fbf_name = [n for n in src_files if n.endswith('_fbf.bin')]
    src_fbf_name = src_fbf_name[0] if len(src_fbf_name) == 1 else ''
    src_fbf = src_files.get(src_fbf_name, b'')
    ref_fbfs = [n for n in ref_files if n.endswith('_fbf.bin')]
    ref_fbf = ref_files[ref_fbfs[0]] if len(ref_fbfs) == 1 else b''

    # =====================================================================
    # A. single-layer layout (BETA0001 shape) + metadata
    # =====================================================================
    emit('')
    emit('--- A. single-layer layout (BETA0001 shape) ---')
    exp_names = [i.filename for i in src_infos if i.filename != B2_INNER_BIN]
    check(out_names == exp_names,
          'A1 条目路径与顺序 == BETA0002 源（去掉内层 <X>/<X>.bin）: %d 条' % len(out_names),
          'got %d entries; mismatches=%r' % (len(out_names), [x for x in out_names if x not in exp_names][:3] + [x for x in exp_names if x not in out_names][:3]))
    shape_ok = (len(out_names) >= 4 and out_names[0] == top + '/' and out_names[1] == top + '/changelog.md'
                and out_names[2] == inner and out_names[-1].startswith(top + '/Quectel_Disclaimer_')
                and out_names[-1].endswith('.pdf')
                and all(n.startswith(inner) for n in out_names[3:-1]))
    no_inner_bin = (B2_INNER_BIN not in out_names) and (not any(n.count('/') == 1 and n.lower().endswith('.bin') for n in out_names))
    # same 4 top-level roles as the BETA0001 layout reference
    out_roles = [output_name(n) for n in out_names if n.count('/') <= 1 or n == inner]
    roles_ok = (len(out_roles) == 4 and out_roles[0] == '<X>/' and out_roles[1] == '<X>/changelog.md'
                and out_roles[2] == '<X>/' + top + '/' and out_roles[-1].startswith('<X>/Quectel_Disclaimer_'))
    check(shape_ok and no_inner_bin and roles_ok,
          'A2 单层形状（同 BETA0001）：<X>/ + <X>/changelog.md + <X>/<X>/ + 全部固件在二级目录 + <X>/PDF；无内层 .bin',
          'shape=%s no_inner_bin=%s top_roles=%r' % (shape_ok, no_inner_bin, out_roles))
    check(top == src_top and top == B2_TOP,
          'A3 顶层目录名 = BETA0002 发布名 %r（BETA0001 的 QPY_OCPU_BETA0001… 名未沿用）' % top,
          'top=%r src_top=%r' % (top, src_top))
    # compression rule vs BETA0001
    ref_ct = {i.filename.rsplit('/', 1)[-1]: i.compress_type for i in ref_infos if not i.is_dir()}
    out_ct = {i.filename.rsplit('/', 1)[-1]: i.compress_type for i in out_infos if not i.is_dir()}
    ct_bad = []
    for bn, rct in ref_ct.items():
        if bn in out_ct and bn != 'changelog.md' and out_ct[bn] != rct:
            ct_bad.append((bn, out_ct[bn], rct))
    for bn, want in (('platform_config.json', 0), ('hotfix.bin', 8)):
        if bn in out_ct and out_ct[bn] != want:
            ct_bad.append((bn, out_ct[bn], want))
    for i in out_infos:
        if i.is_dir() and i.compress_type != 0:
            ct_bad.append((i.filename, i.compress_type, 0))
    if out_ct.get('app.bin') != 0:
        ct_bad.append(('app.bin', out_ct.get('app.bin'), 0))
    if out_ct.get(B2_FBF_NAME) != 8:
        ct_bad.append((B2_FBF_NAME, out_ct.get(B2_FBF_NAME), 8))
    check(not ct_bad, 'A4 压缩方式同 BETA0001（app.bin=stored；*_fbf.bin=deflate；FALCON_LWG/rf_lzma=stored；其余 deflate）',
          'bad=%r' % ct_bad)
    # metadata copied from the BETA0002 source entries
    md_bad = []
    src_by_name = {i.filename: i for i in src_infos}
    for inf in out_infos:
        s = src_by_name.get(inf.filename)
        if s is None:
            md_bad.append((inf.filename, 'not-in-src'))
            continue
        for k in ('date_time', 'external_attr', 'internal_attr', 'create_system', 'create_version',
                  'extract_version', 'flag_bits', 'extra', 'comment', 'compress_type'):
            if getattr(inf, k) != getattr(s, k):
                md_bad.append((inf.filename.rsplit('/', 1)[-1], k, getattr(inf, k), getattr(s, k)))
    check(not md_bad, 'A5 逐条目 zip 元数据（date_time/attr/extra/flag/ct…）== BETA0002 源条目', 'bad=%r' % md_bad[:5])

    # =====================================================================
    # B. content 100% BETA0002 (only app.bin / FBF may differ)
    # =====================================================================
    emit('')
    emit('--- B. content: 100% BETA0002 / BETA0905 ---')
    exp_app = open(args.expect_app, 'rb').read() if not roundtrip else None
    out_files = {i.filename: zout.read(i) for i in out_infos if not i.is_dir()}
    app_name = top + '/' + top + '/app.bin'
    fbf_full = out_fbf_name
    changed = {app_name, fbf_full}
    same_ok = True
    same_detail = []
    for n, data in out_files.items():
        if n in changed:
            continue
        s = src_files.get(n)
        if s is None or data != s:
            same_ok = False
            same_detail.append(n.rsplit('/', 1)[-1])
    check(same_ok, 'B1 除 app.bin 与 *_fbf.bin 外，全部条目逐字节 == BETA0002 源（%d 条）' % (len(out_files) - len(changed)),
          'identical' if same_ok else 'mismatch: %r' % same_detail[:5])
    out_app = out_files.get(app_name, b'')
    if roundtrip:
        app_ok = (out_app == src_files.get(app_name) and len(out_app) == B2_APP_SIZE and sha256(out_app) == B2_APP_SHA)
        check(app_ok, 'B2 roundtrip: app.bin == BETA0002 原版（%d B, sha256 %s…）' % (B2_APP_SIZE, B2_APP_SHA[:16]),
              'got %d B sha256 %s' % (len(out_app), sha256(out_app)))
    else:
        app_ok = (out_app == exp_app)
        check(app_ok, 'B2 app.bin == 期望压缩 APP（%d B, sha256 %s…）' % (len(exp_app), sha256(exp_app)[:16]),
              'got %d B sha256 %s' % (len(out_app), sha256(out_app)))
        # LZMA-alone validity: header fields + raw LZMA1 payload decodes to the right size
        try:
            props = out_app[0]
            dic = struct.unpack_from('<I', out_app, 1)[0]
            outsz = struct.unpack_from('<Q', out_app, 5)[0]
            raw = lzma.decompress(out_app[13:], format=lzma.FORMAT_RAW,
                                  filters=[{'id': lzma.FILTER_LZMA1, 'dict_size': 1 << 20, 'lc': 3, 'lp': 0, 'pb': 2}])
            lz_ok = (props == 0x5D and dic == (1 << 20) and outsz == len(raw) and len(out_app) <= 0x90000)
            lz_detail = 'raw %d B, comp %d B, props=%#x dict=%#x outSize=%d' % (len(raw), len(out_app), props, dic, outsz)
        except Exception as e:  # noqa
            lz_ok = False
            lz_detail = repr(e)
        check(lz_ok, 'B3 app.bin 为合法 LZMA-alone（props=0x5D, dict=1MiB, outSize 一致, 长度<=0x90000）', lz_detail)
    # BETA0002 identity of all image entries (sizes + hashes == source)
    img_sigs = [
        ('EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin', B2_FBF_SIZE),
        ('FALCON_CP_MIFI_TX_lzma.bin', B2_CP_SIZE),
        ('FALCON_LWG_M13_A0_Flash_lzma.bin', 1081366),
        ('Falcon_EVB_QSPI_Nor_LWG_Only_Nontrusted_PM802_LPDDR2.blf', 16168),
        ('customer_fs.bin', 720896), ('customer_backup_fs.bin', 458752),
        ('HERON_CALIFW_A0.bin', 65516), ('HERON_FMACFW_A0.bin', 142064),
        ('logo.bin', 35102), ('ntim_ddr.bin', 99992), ('updater.bin', 162417),
        ('ReliableData.bin', 65536), ('fbferase.bin', 2048), ('rf_lzma.bin', 3078),
        ('FLCN/hotfix.bin', 876), ('platform_config.json', 28),
    ]
    sig_bad = []
    for bn, want in img_sigs:
        hit = [i for i in out_infos if (not i.is_dir()) and i.filename.endswith('/' + bn)]
        if len(hit) != 1 or hit[0].file_size != want:
            sig_bad.append((bn, [h.file_size for h in hit], want))
        elif bn not in ('app.bin',):
            # also compare bytes against BETA0002 source (FBF is compared in C)
            if bn != B2_FBF_NAME and zout.read(hit[0]) != src_files.get(hit[0].filename):
                sig_bad.append((bn, 'bytes!=BETA0002'))
    check(not sig_bad, 'B4 底层镜像尺寸/字节均为 BETA0002 特征值（OSLO=FALCON_CP %d B；FBF %d B；GRBI/OBM/BLF 在 FBF 内）'
          % (B2_CP_SIZE, B2_FBF_SIZE), 'bad=%r' % sig_bad)
    # no BETA0606 signatures anywhere
    cp_name = [n for n in out_files if n.endswith('/FALCON_CP_MIFI_TX_lzma.bin')][0]
    cp_out = out_files[cp_name]
    ref_cp = [v for k, v in ref_files.items() if k.endswith('/FALCON_CP_MIFI_TX_lzma.bin')][0]
    no_0606 = (len(cp_out) == B2_CP_SIZE and sha256(cp_out) == B2_CP_SHA and len(ref_cp) == B1_CP_SIZE
               and sha256(cp_out) != sha256(ref_cp) and len(out_fbf) != B1_FBF_SIZE and ref_fbf and out_fbf != ref_fbf)
    check(no_0606, 'B5 无 BETA0606 镜像：FALCON_CP %d B (BETA0606=%d)；FBF %d B (BETA0606=%d)'
          % (len(cp_out), B1_CP_SIZE, len(out_fbf), B1_FBF_SIZE),
          'cp=%d/%s fbf_vs_ref_same=%s' % (len(cp_out), sha256(cp_out)[:12], out_fbf == ref_fbf))

    # =====================================================================
    # C. FBF (BETA0905): base identity / offsets / patched diff / APP window
    # =====================================================================
    emit('')
    emit('--- C. FBF (BETA0905, window 0x60000) ---')
    check(len(src_fbf) == B2_FBF_SIZE and sha256(src_fbf) == B2_FBF_SHA,
          'C0 内容源 FBF == BETA0002 原版（%d B, sha256 %s…）' % (B2_FBF_SIZE, B2_FBF_SHA[:16]),
          'got %d B sha256 %s' % (len(src_fbf), sha256(src_fbf)))
    # offsets & descriptor from the original BETA0905 FBF
    e5 = TBL + APP_IDX * 0x34
    idn0 = bytes(src_fbf[e5:e5 + 4]); blk0 = struct.unpack_from('<I', src_fbf, e5 + 0x14)[0]
    er0 = struct.unpack_from('<I', src_fbf, e5 + 0x0c)[0]   # erase_size
    ty0 = struct.unpack_from('<I', src_fbf, e5 + 0x10)[0]   # type
    fa0 = struct.unpack_from('<I', src_fbf, e5 + 0x1c)[0]   # flash_offset
    sz0 = struct.unpack_from('<I', src_fbf, APP_SZ_OFF)[0]
    ck0 = struct.unpack_from('<I', src_fbf, APP_CK_OFF)[0]
    blks = [struct.unpack_from('<I', src_fbf, TBL + i * 0x34 + 0x14)[0] for i in range(NDESC)]
    nxt = min([b for b in blks if b > blk0])
    win0 = (nxt - blk0) * 0x1000
    off_ok = (e5 == 0x1a918 and idn0 == b'\x00PPA' and blk0 == 0x17c and win0 == 0x60000
              and APP_SZ_OFF == e5 + 0x18 and APP_CK_OFF == e5 + 0x30
              and sz0 == B2_APP_SIZE_ORIG and ck0 == B2_APP_CK_ORIG
              and er0 == 0x90000 and ty0 == 0x73 and fa0 == 0xe70000)
    check(off_ok, 'C1 原版 BETA0905 FBF 偏移：APP 描述符@0x1a918 id=\\x00PPA erase=0x90000 type=0x73 blk=0x17c flash=0xe70000 → 窗口 0x60000；size@0x1a930=0x%x、check32@0x1a948=0x%x' % (sz0, ck0),
          'ent=%#x idn=%r blk=%#x next=%#x win=%#x size=%#x ck=%#x erase=%#x type=%#x flash=%#x' % (e5, idn0, blk0, nxt, win0, sz0, ck0, er0, ty0, fa0))
    if roundtrip:
        rt_ok = (out_fbf == src_fbf)
        check(rt_ok, 'C2 roundtrip: 输出 FBF == BETA0002 原版 FBF（逐字节；sha256 %s…）' % B2_FBF_SHA[:16],
              'same=%s' % rt_ok)
    else:
        # diffs vs BETA0002 FBF limited to APP window + size/check32 fields
        diffs = [i for i in range(min(len(out_fbf), len(src_fbf))) if out_fbf[i] != src_fbf[i]]
        bad = [i for i in diffs if not (APP_OFF <= i < APP_OFF + win0 or APP_SZ_OFF <= i < APP_SZ_OFF + 4
                                        or APP_CK_OFF <= i < APP_CK_OFF + 4)]
        win_diff = sum(1 for i in diffs if APP_OFF <= i < APP_OFF + win0)
        check(len(out_fbf) == len(src_fbf) and not bad,
              'C2 输出 FBF 与 BETA0002 原版差异仅限 APP 窗口 + size/check32：窗口 %d B 变、其它 %d B 变（须 0）' % (win_diff, len(bad)),
              'outside-window diffs=%r' % bad[:8])
    # descriptor fields unchanged & window content
    out_e5 = TBL + APP_IDX * 0x34
    o_idn = bytes(out_fbf[out_e5:out_e5 + 4]); o_blk = struct.unpack_from('<I', out_fbf, out_e5 + 0x14)[0]
    desc_same = (o_idn == b'\x00PPA' and o_blk == 0x17c
                 and all(out_fbf[out_e5 + o:out_e5 + o + 4] == src_fbf[out_e5 + o:out_e5 + o + 4] for o in (0x04, 0x08, 0x0c, 0x10, 0x14, 0x1c)))
    check(desc_same, 'C3 APP 描述符未变（id=\\x00PPA / erase=0x90000 / type=0x73 / blk=0x17c / flash=0xe70000）',
          'idn=%r blk=%#x' % (o_idn, o_blk))
    out_sz = struct.unpack_from('<I', out_fbf, APP_SZ_OFF)[0]
    out_ck = struct.unpack_from('<I', out_fbf, APP_CK_OFF)[0]
    want_size = (len(out_app) + 3) & ~3
    win_data = out_fbf[APP_OFF:APP_OFF + win0]
    block = out_app + b'\xff' * (want_size - len(out_app))
    win_ok = (len(out_app) <= want_size <= win0 and win_data[:want_size] == block
              and win_data[want_size:] == b'\xff' * (win0 - want_size))
    check(win_ok, 'C4 APP 窗口内容 == app.bin + 0xFF 补齐 + 0xFF 余量（win=0x%x, size=0x%x）' % (win0, want_size),
          'app=%d size=%#x rest=%#x' % (len(out_app), want_size, win0 - want_size))
    check(out_sz == want_size, 'C5 size @0x1a930 == round_up_4(len(app)) = 0x%x' % want_size, 'stored=%#x' % out_sz)
    ck_calc = xor32(block, want_size)
    check(out_ck == ck_calc, 'C6 check32 @0x1a948 == XOR32(data[0:size&~3]) = 0x%08x' % ck_calc,
          'stored=%#08x calc=%#08x' % (out_ck, ck_calc))
    okr = sum(1 for i in range(NDESC) if desc_check(src_fbf, i)[3] == desc_check(src_fbf, i)[4])
    oko = sum(1 for i in range(NDESC) if desc_check(out_fbf, i)[3] == desc_check(out_fbf, i)[4])
    bad_o = [i for i in range(NDESC) if desc_check(out_fbf, i)[3] != desc_check(out_fbf, i)[4]]
    check(okr == NDESC, 'C7 BETA0002 原版 FBF 13/13 描述符 check32 自校验通过', '%d/%d' % (okr, NDESC))
    check(oko == NDESC, 'C8 输出 FBF 13/13 描述符 check32 自校验通过', '%d/%d bad=%r' % (oko, NDESC, bad_o))
    # independent re-implementation -> identical bytes expected
    built, info = build_fbf_expected(out_app, src_fbf)
    check(built == out_fbf and info['window'] == 0x60000,
          'C9 输出 FBF == 独立重算的 build_fbf(app, base=BETA0002 FBF)（window=0x%x, size=0x%x, check32=0x%08x）'
          % (info['window'], info['size'], info['check32']),
          'window=%#x size=%#x check32=%#08x' % (info['window'], info['size'], info['check32']))

    # =====================================================================
    # D. zip integrity
    # =====================================================================
    emit('')
    emit('--- D. ZIP integrity ---')
    badz = zout.testzip()
    check(badz is None, 'D1 zipfile.testzip() is None', 'None' if badz is None else repr(badz))
    check(len(set(out_names)) == len(out_names), 'D2 无重复条目名', '%d entries' % len(out_names))

    # ---- summary ----
    passed = sum(1 for r in results if r)
    failed = len(results) - passed
    emit('')
    emit('=' * 96)
    emit('RESULT: %s   (%d checks failed, %d passed)  [%s]' % ('PASS' if failed == 0 else 'FAIL', failed, passed, os.path.basename(out_path)))
    emit('=' * 96)
    if args.report:
        open(args.report, 'w', encoding='utf-8', newline='\n').write('\n'.join(out_lines) + '\n')
    sys.exit(0 if failed == 0 else 1)


if __name__ == '__main__':
    main()
