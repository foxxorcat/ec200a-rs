"""Prepare pinned EC200A SDK inputs. No archive paths are extracted to disk."""
import argparse
import copy
import hashlib
import io
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[2]
BASE = 'https://www.quectel.com.cn/wp-content/uploads/2026/03/'
TOP = 'QPY_OCPU_BETA0002_EC200A_CNHA_FW'
FW = TOP + '.zip'
REFERENCE_PATH = ROOT / 'vendor' / FW
TOOLS = 'QPYcom_V4.2.0.zip'
ENGINE = 'SWDConsole.exe'
ENGINE_MEMBER = 'QPYcom_V4.2.0/exes/blf_tools/' + ENGINE
# Size and SHA-256 of the HTTPS downloads, then the exact inputs required by the CLI.
DOWNLOADS = {
    FW: (16432105, '5c1b295c6e0d04e645754d01824c1b68623af1f14d50e934b5437c290436e8bb'),
    TOOLS: (203672513, '7f1e50c51d1c1309724e94c73b7794ef1b810c2bda75ddc73143aa935245ad47'),
}
REFERENCE = (32336134, '98e13a8feb52ff34896277ff57b6d9cafad404cd3b3561faa56a68645961b4a0')
CONSOLE = (7515648, '13fc957a9d93305a51badafebbc52f7e414ba8997ddd67fc3c7b1545fa1388e3')

# BETA0001 is layout evidence only. Keep the complete compression map and
# negative image fingerprints without distributing or requiring BETA0606.
OLD_FBF = '32cef4b997f6248b3882e3dc149b3d66a81431da2efc0d8beea24ad480dbbd9c'
OLD_CP = '7979af6f31fd215540da322cdbfd677e941d2593ef3e0291ebfaa5d981e3ed2c'
LAYOUT = {
    'app.bin': 0, 'FALCON_LWG_M13_A0_Flash_lzma.bin': 0, 'rf_lzma.bin': 0,
    'changelog.md': 8, 'customer_backup_fs.bin': 8, 'customer_fs.bin': 8,
    'EC200ACNHAR01A01M16_OCPU_QPY_BETA0606_fbf.bin': 8,
    'FALCON_CP_MIFI_TX_lzma.bin': 8,
    'Falcon_EVB_QSPI_Nor_LWG_Only_Nontrusted_PM802_LPDDR2.blf': 8,
    'Falcon_loader_EVB_QSPI_Nor_PM802.bin': 8, 'fbferase.bin': 8,
    'HERON_CALIFW_A0.bin': 8, 'HERON_FMACFW_A0.bin': 8, 'logo.bin': 8,
    'ntim_ddr.bin': 8, 'Quectel_Disclaimer_for_Software_BETA_Version.pdf': 8,
    'ReliableData.bin': 8, 'updater.bin': 8,
}


def check(path, expected):
    size, digest = expected
    if path.is_symlink() or not path.is_file() or path.stat().st_size != size:
        raise ValueError(f'{path}: expected a regular file of {size} bytes')
    h = hashlib.sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b''):
            h.update(chunk)
    if h.hexdigest() != digest:
        raise ValueError(f'{path}: SHA-256 mismatch, expected {digest}')


def layout(path):
    """Optional --ref/--layout-ref must match the validated archive."""
    if path:
        check(Path(path), (16743860, '499b1170c77c4bc19a9f7b4e0e8b866d848132c3ebcbf66880163ee7c6193a42'))
        with zipfile.ZipFile(path) as z:
            actual = {Path(i.filename).name: i.compress_type for i in z.infolist() if not i.is_dir()}
            if actual != LAYOUT:
                raise ValueError('BETA0001 layout mismatch')
    return LAYOUT


def expand_firmware(source, target):
    """Recreate the historical 24-entry SDK reference from the pinned 4-entry ZIP.

    The .bin is itself a ZIP. Preserve both layers' compressed streams, including
    the inner package, and reproduce only the SDK reference's ZIP32 metadata.
    No firmware payloads are synthesized, recompressed or patched.
    """
    with zipfile.ZipFile(source) as outer:
        directory, changelog, package, disclaimer = outer.infolist()
        with zipfile.ZipFile(io.BytesIO(outer.read(package))) as inner:
            config, *images = inner.infolist()
            # platform_config.json is at the root of the inner ZIP.
            entries = [(outer, directory), (outer, changelog)]
            images.insert(next(i for i, x in enumerate(images) if x.filename.endswith('/ReliableData.bin')), config)
            entries.extend((inner, i) for i in images)
            entries.extend([(outer, package), (outer, disclaimer)])
            central = bytearray()
            with target.open('xb') as out:
                for z, src in entries:
                    info = copy.copy(src)
                    if z is inner:
                        info.filename = TOP + '/' + (TOP + '/' if src is config else '') + src.filename
                    # NTFS modification times for the two SDK directories. The
                    # SDK kept access/creation times only on the nested package.
                    extra = info.extra
                    if src is not package:
                        extra = extra[:20] + bytes(16)
                    if info.filename in (TOP + '/', f'{TOP}/{TOP}/'):
                        sec, stamp = ((32, 134425821317425766) if z is outer else (48, 134425821472205201))
                        info.date_time = (2026, 12, 24, 18, 35, sec)
                        extra = extra[:12] + struct.pack('<Q', stamp) + bytes(16)
                    # No local extra field. The central directory carries NTFS times.
                    info.extra = b''
                    local = info.FileHeader()
                    central += struct.pack('<4sH', b'PK\x01\x02', info.create_version)
                    central += local[4:28] + struct.pack('<HHHHII', len(extra), 0, 0, 0,
                                                         info.external_attr, out.tell())
                    central += local[30:] + extra
                    out.write(local)
                    z.fp.seek(src.header_offset + 26)
                    name_len, extra_len = struct.unpack('<HH', z.fp.read(4))
                    z.fp.seek(name_len + extra_len, io.SEEK_CUR)
                    out.write(z.fp.read(src.compress_size))
                offset = out.tell()
                out.write(central)
                out.write(struct.pack('<4sHHHHIIH', b'PK\x05\x06', 0, 0, len(entries),
                                      len(entries), len(central), offset, 0))


WHEEL = 'capstone-5.0.7-py3-none-win_amd64.whl'
WHEEL_URL = ('https://files.pythonhosted.org/packages/70/39/'
             '2138d890a8e827636b9de9924fbc8527fe83e38b6d26605b30ac55e30ebe/' + WHEEL)
DOWNLOADS[WHEEL] = (1272204, '4ab8bcb7da8f221ff45926ca168ca33e76f7237d06fbf3c10780002faa2670e1')


def acquire(name, tmp, cache, offline):
    if cache and (cache / name).exists():
        path = cache / name
    else:
        if offline:
            raise ValueError(f'Offline: missing {name}. Supply --cache-dir or run ec200a-cli init online.')
        path = Path(tmp) / name
        url = WHEEL_URL if name == WHEEL else BASE + name
        print('Downloading', url, flush=True)
        with urllib.request.urlopen(url, timeout=90) as response, path.open('xb') as f:
            if not response.geturl().startswith('https://'):
                raise ValueError('Expected an HTTPS download')
            for block in iter(lambda: response.read(1024 * 1024), b''):
                if f.tell() + len(block) > DOWNLOADS[name][0]:
                    raise ValueError(f'{name} exceeds the expected download size')
                f.write(block)
    check(path, DOWNLOADS[name])
    return path


def python_in_venv(venv):
    return venv / 'Scripts' / 'python.exe' if os.name == 'nt' else venv / 'bin' / 'python3'


def setup_python(cache, offline, venv=None):
    probe = ['-B', '-c', 'import capstone, lzma']
    if subprocess.run([sys.executable, *probe], stderr=subprocess.DEVNULL).returncode == 0:
        return
    if os.environ.get('EC200A_PYTHON'):
        raise ValueError('EC200A_PYTHON requires capstone and lzma. Unset it for automatic setup.')
    venv = venv or ROOT / 'tools' / '.venv'
    python = python_in_venv(venv)
    with tempfile.TemporaryDirectory(dir=venv.parent) as tmp:
        # Only the Windows x64 wheel has a pinned file hash. On Unix let pip
        # match the host architecture and ABI. Never install a source package.
        if os.name == 'nt':
            args = ['--no-index', acquire(WHEEL, tmp, cache, offline)]
        else:
            args = ['--only-binary=:all:', 'capstone==5.0.7']
            if offline:
                if not cache:
                    raise ValueError('Offline: supply a native Capstone 5.0.7 wheel with --cache-dir '
                                     'or use EC200A_PYTHON with capstone and lzma installed.')
                args = ['--no-index', '--find-links', cache.resolve(), *args]
        if not python.is_file():
            subprocess.run([sys.executable, '-m', 'venv', venv], check=True)
        subprocess.run([python, '-m', 'pip', '--isolated', 'install', '--disable-pip-version-check',
                        '--no-deps', *args], check=True)
        subprocess.run([python, *probe], check=True)


def prepare(root, cache, offline, *, flash_tools=True):
    inputs = [(FW, root / 'vendor' / FW, REFERENCE)]
    if flash_tools:
        inputs.append((TOOLS, root / 'tools' / 'swdconsole' / ENGINE, CONSOLE))
    for name, dest, required in inputs:
        if dest.exists() or dest.is_symlink():
            if name == FW and dest.is_file() and dest.stat().st_size == DOWNLOADS[FW][0]:
                raise ValueError(f'{dest}: move the original download outside vendor/ and use --cache-dir')
            check(dest, required)
            print('Verified', dest.name)
            continue
        dest.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
            raw = acquire(name, tmp, cache, offline)
            output = Path(tmp) / 'verified'
            if name == FW:
                expand_firmware(raw, output)
            else:
                with zipfile.ZipFile(raw) as z:
                    output.write_bytes(z.read(ENGINE_MEMBER))
            check(output, required)
            # Atomic publication on the same volume, never replace an existing file.
            if os.name == 'nt':
                output.rename(dest)  # On Windows rename never replaces the destination.
            else:
                dest.hardlink_to(output)
            print('Prepared', dest.name)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--setup-python', action='store_true')
    parser.add_argument('--offline', action='store_true')
    parser.add_argument('--no-flash-tools', action='store_true',
                        help='Skip the Windows-only QPYcom download and SWDConsole extraction')
    parser.add_argument('--cache-dir', type=Path)
    parser.add_argument('--venv', type=Path, help='Python environment for an installed CLI')
    args = parser.parse_args()
    try:
        prepare(ROOT, args.cache_dir, args.offline,
                flash_tools=os.name == 'nt' and not args.no_flash_tools)
        if args.setup_python:
            setup_python(args.cache_dir, args.offline, args.venv)
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        raise SystemExit(f'SDK preparation failed: {exc}') from exc
