"""Offline-only BETA0905 package checks for flash.ps1. Never open devices."""
import argparse
import io
from pathlib import Path
import re
import struct
import sys
import zipfile

import verify_zip as vz

ROOT = Path(__file__).resolve().parents[1]
BLF_SHA = '10ee8858631dc9e9207001c7e32e233a3167a7311737300534ba292b12c8cf0c'
APPS = ('bringup', 'embassy_demo', 'os_demo', 'net_demo', 'periph_demo')


def require(ok, message):
    if not ok:
        raise ValueError(message)


def checked_images(dist, app):
    hashes = {}
    for line in (dist / 'SHA256SUMS.txt').read_text('ascii').splitlines():
        match = re.fullmatch(r'([a-fA-F0-9]{64})  ([\w.-]+)', line)
        require(match and match[2] not in hashes, 'bad or duplicate SHA256SUMS entry')
        hashes[match[2]] = match[1].lower()
    prefix = vz.B2_FBF_NAME.removesuffix('_fbf.bin') + '_' + app
    images = []
    for name in (prefix + '.zip', prefix + '_fbf.bin', 'app.bin'):
        data = (dist / name).read_bytes()
        digest = vz.sha256(data)
        require(hashes.get(name) == digest, f'SHA-256 mismatch or missing: {name}')
        print(f'[SHA256 OK] {digest}  {len(data):>9} B  {name}')
        images.append(data)
    for name in ('check.txt', 'verify.txt', 'verify_orig_roundtrip.txt'):
        results = re.findall(r'^RESULT: (.*)$', (dist / name).read_text('utf8').strip(), re.M)
        require(len(results) == 1 and re.match(r'(ALL )?PASS\s+\(0 checks failed,', results[0]),
                f'{name} missing PASS, run a full build')
    return images


def extract_checked(package, fbf, app_bin, out):
    # Use the same in-memory bytes that were hashed. No path is taken from the
    # manifest. The vendor reference also fixes the complete member allowlist.
    require(out.is_dir() and not any(out.iterdir()), 'expected empty staging directory')
    inner = f'{vz.B2_TOP}/{vz.B2_TOP}/'
    with zipfile.ZipFile(io.BytesIO(package)) as z, zipfile.ZipFile(vz.REF2_DEFAULT) as src:
        names = z.namelist()
        require(names == [n for n in src.namelist() if n != vz.B2_INNER_BIN]
                and len(set(n.casefold() for n in names)) == len(names), 'unexpected ZIP layout')
        base = src.read(inner + vz.B2_FBF_NAME)
        require(vz.sha256(base) == vz.B2_FBF_SHA, 'wrong BETA0905 vendor reference')
        require(13 < len(app_bin) <= 0x60000 and vz.sha256(app_bin) != vz.B2_APP_SHA,
                'invalid or original roundtrip APP')
        expected, _ = vz.build_fbf_expected(app_bin, base)
        require(len(fbf) == vz.B2_FBF_SIZE and fbf == expected, 'FBF descriptors or APP differ')
        overrides = {inner + 'app.bin': app_bin, inner + vz.B2_FBF_NAME: fbf}
        for item in z.infolist():
            name = item.filename
            require(all(re.fullmatch(r'[A-Za-z0-9_][A-Za-z0-9_.-]*', p)
                        for p in name.rstrip('/').split('/')), 'unsafe ZIP path')
            if item.is_dir():
                continue
            data = overrides[name] if name in overrides else src.read(name)
            require(item.file_size == len(data) and z.read(item) == data, f'ZIP mismatch: {name}')
            # Write ordinary files only. Do not follow ZIP symlinks or restore attributes.
            path = out / name
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open('xb') as f:
                f.write(data)
    folder = out / inner
    blf, = folder.glob('*.blf')
    require(vz.sha256(blf.read_bytes()) == BLF_SHA, 'unexpected BETA0905 BLF')
    return blf


def describe(blf):
    # The BLF has repeated section names, unkeyed commands and repeated WRITE lines.
    fields = dict(re.findall(r'^([\w]+)[ \t]*=[ \t]*(.*)$', blf.read_text('ascii'), re.M))
    fbf = (blf.parent / vz.B2_FBF_NAME).read_bytes()
    entries = {}
    for i in range(vz.NDESC):
        ident, enabled, _, erase, _, block, size, addr = struct.unpack_from('<8I', fbf, vz.TBL + i*0x34)
        _, _, _, stored, calc = vz.desc_check(fbf, i)
        require(stored == calc and ident not in entries, f'bad FBF entry {i}')
        entries[ident] = (enabled, addr, erase, size)
    print(f'BLF: {blf}')
    print(f'FBF: {len(entries)} descriptors OK. Erase_All_Flash={fields["Erase_All_Flash"]}')
    for i in range(1, int(fields['Total_Eraseonly_Areas']) + 1):
        key = f'{i}_Eraseonly_Area_'
        start = int(fields[key+'FlashStartAddress'], 0)
        size = int(fields[key+'Size'], 0)
        print(f'EraseOnly #{i} enable={fields[key+"Enable"]} partition={fields[key+"Partition"]} '
              f'[0x{start:08X},0x{start+size:08X}) size=0x{size:X}')
    print('Image  BLF/FBF enable  Flash base   BLF erase   FBF erase   FBF bytes')
    for i in range(1, int(fields['Number_of_Images']) + 1):
        key = f'{i}_Image_'
        name = fields[key+'ID_Name']
        require((blf.parent / fields[key+'Path']).is_file(), f'missing image: {name}')
        enabled = fields[key+'Enable']
        addr = int(fields[key+'Flash_Entry_Address'], 0)
        erase = fields[key+'Erase_Size'] or 'unspecified'
        desc = entries.get(int(fields[key+'Image_ID'], 0))
        flag, base, span, length = desc if desc else ('-', None, None, '-')
        span_text = f'0x{span:08X}' if desc else '-'
        hint = '  ** DIFFERENT **' if desc and (str(flag) != enabled or base != addr) else ''
        print(f'{name:6}    {enabled}/{flag}         0x{addr:08X}   {erase:11} {span_text:10}  {length}{hint}')
    print('WARNING: FULL vendor BLF, NOT APP-only. EraseOnly covers boot space. '
          'FS_U / FS_B / WIFI / CALW may be overwritten, including user and calibration data.')
    print('BLF and FBF flags differ. The exact device write set is unverified. No parameters changed.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('app', choices=APPS)
    parser.add_argument('stage', type=Path)
    args = parser.parse_args()
    images = checked_images(ROOT / 'dist' / args.app, args.app)
    describe(extract_checked(*images, args.stage))


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, KeyError, zipfile.BadZipFile) as exc:
        sys.exit(f'PRECHECK FAILED: {exc}')
