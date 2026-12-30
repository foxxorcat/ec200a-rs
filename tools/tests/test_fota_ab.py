"""Build and compare two independent offline sync Release images, Python 3.11+.

Use --host-only to run the protocol and audio tests. The full audit requires the
initialized SDK. No serial, network, updater, vendor tool or DFOTA generator.
Keep both audited QFlash bundles under dist/fota_ab/{A,B} for local use only.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
SOURCE = Path(__file__).with_name('fota_ab_probe')
OUTPUT = ROOT / 'dist' / 'fota_ab'
PREFIX = 'EC200ACNHAR01A01M16_OCPU_QPY_BETA0905'
APP_START = 0x1966A0
APP_END = APP_START + 0x60000
SIZE = 0x1A930
CHECK = 0x1A948


def host_tests(tmp):
    # Audio is a separate no_std reference. Never link it into either image.
    for module in ('protocol', 'audio'):
        exe = tmp / (module + ('.exe' if os.name == 'nt' else ''))
        subprocess.run(['rustc', '--edition=2024', '--test', SOURCE / f'{module}.rs', '-o', exe], check=True)
        subprocess.run([exe], check=True)


def packages(lock):
    return {(p['name'], p['version'], p['source'], p['checksum'])
            for p in tomllib.loads(lock.read_text(encoding='utf-8'))['package'] if 'source' in p}


def sdk_python():
    local = ROOT / 'tools/.venv' / ('Scripts/python.exe' if os.name == 'nt' else 'bin/python3')
    return os.environ.get('EC200A_PYTHON') or (local if local.is_file() else sys.executable)


def check_reports(dist, name, size):
    for key, count in [('check', 28), ('verify', 23), ('verify_orig_roundtrip', 22)]:
        data = (dist / (key + '.txt')).read_text(encoding='utf-8')
        if f'0 checks failed, {count} passed)' not in data:
            raise RuntimeError(data)
        if key == 'check':
            for check, evidence in [('IRQ1', 'bad=[]'), ('SDK1', 'alloc_syms=[] wfe=0'),
                                    ('X1', 'ec200a_sys_reboot')]:
                if not any(row.startswith(f'[PASS] {check} ') and evidence in row
                           for row in data.splitlines()):
                    raise RuntimeError(f'missing {check} {evidence}')
        print(f'{name} {key} {count}/{count}')
    subprocess.run([sdk_python(), '-B', SOURCE / 'audit.py', dist, name], check=True)
    frame = size['frames'][0]['bytes']
    graph = size['call_graph']
    entry, = [e for e in graph['entries'] if e['path'][0]['name'] == 'rust_main']
    if (size['warning_count'] or not 0 < frame < 1024 or '+ffi' not in entry['flags']
            or graph['deepest'][0]['total_bytes'] < entry['total_bytes']
            or size['app_bin_bytes'] != (dist / 'app.bin').stat().st_size):
        raise ValueError(f'unexpected size report {size}')
    print(f'{name} IRQ1 SDK1 X1 PASS, largest frame {frame} B, '
          f'rust_main chain {entry["total_bytes"]} B {entry["flags"]}')
    (dist / 'size.json').write_text(json.dumps(size, indent=2) + '\n', encoding='utf-8')


def build(cli, tmp, side):
    project = tmp / side
    name = f'fota-test-{side.lower()}'
    version = name.upper().encode('ascii')

    def invoke(*args):
        proc = subprocess.run([*cli, *args], cwd=ROOT, capture_output=True,
                              encoding='utf-8', errors='replace')
        if proc.returncode:
            raise RuntimeError(proc.stderr + proc.stdout)
        return proc.stdout

    invoke('new', project, '--name', name, '--template', 'sync', '--sdk-path', ROOT, '--offline')
    lock = project / 'Cargo.lock'
    before = lock.read_bytes()
    deps = tomllib.loads((project / 'Cargo.toml').read_text(encoding='utf-8'))['dependencies']
    if (set(deps) != {'ec200a-rt', 'ec200a-hal'} or any(d.get('features') for d in deps.values())
            or packages(lock) - packages(ROOT / 'Cargo.lock')):
        raise ValueError('unexpected sync dependency or package outside SDK lockfile')
    for file in ('main.rs', 'protocol.rs', 'tests.rs'):
        shutil.copyfile(SOURCE / file, project / 'src' / file)
    (project / 'src/version.txt').write_bytes(version)
    log = invoke('build', '--project', project)
    if f'BUILD PASS  app={name}' not in log:
        raise RuntimeError(log)
    dist = project / 'dist' / name
    size = invoke('size', '--project', project, '--json', '--call-graph', '--top', '5',
                  '--stack-warn', '1023')  # CLI warns strictly above its threshold.
    check_reports(dist, name, json.loads(size))
    if before != lock.read_bytes():
        raise ValueError('standalone lock changed during audit')
    raw = (dist / f'{name}.raw.bin').read_bytes()
    if version not in raw or raw.count(b'FOTA-TEST-') != 1:
        raise ValueError(f'unexpected build identifier in {name}')
    bundle = dist / f'{PREFIX}_{name}.zip'
    for path in (dist / f'{name}.raw.bin', dist / 'app.bin', bundle):
        print(f'{name} {path.name} {path.stat().st_size} B sha256={hashlib.sha256(path.read_bytes()).hexdigest()}')
    return bundle


def check_fbf(fbf, app):
    size = (len(app) + 3) & ~3
    if (len(fbf) != 9_534_100 or not 0 < size <= APP_END - APP_START
            or fbf[APP_START:APP_END] != app.ljust(APP_END - APP_START, b'\xff')):
        raise ValueError('unexpected BETA0905 FBF size or APP window')
    check = 0
    for word, in struct.iter_unpack('<I', fbf[APP_START:APP_START + size]):
        check ^= word
    if (fbf[SIZE:SIZE + 4] != struct.pack('<I', size)
            or fbf[CHECK:CHECK + 4] != struct.pack('<I', check)):
        raise ValueError('bad APP descriptor')
    return size, check


def compare(a, b):
    with zipfile.ZipFile(a) as za, zipfile.ZipFile(b) as zb:
        names = za.namelist()
        if names != zb.namelist() or len(set(names)) != len(names):
            raise ValueError('ZIP member mismatch or duplicate')
        app, = [n for n in names if n.endswith('/app.bin')]
        fbf, = [n for n in names if n.endswith('/' + PREFIX + '_fbf.bin')]
        changed = {n for n in names if za.read(n) != zb.read(n)}
        if changed != {app, fbf}:
            raise ValueError(f'unexpected ZIP changes {changed}')
        fa, fb = za.read(fbf), zb.read(fbf)
        for path, z, data in [(a, za, fa), (b, zb, fb)]:
            if (z.read(app) != (path.parent / 'app.bin').read_bytes()
                    or data != path.with_name(path.stem + '_fbf.bin').read_bytes()):
                raise ValueError('ZIP differs from external artifacts')
            size, check = check_fbf(data, z.read(app))
            print(f'{path.name} descriptor size={size} check32={check:#010x}')
        for start, end in [(0, SIZE), (SIZE + 4, CHECK), (CHECK + 4, APP_START), (APP_END, len(fa))]:
            if fa[start:end] != fb[start:end]:
                raise ValueError('FBF changes outside APP window and size/check32')
    print('A/B unpacked ZIP comparison PASS (app.bin, FBF APP window and size/check32 only)')


def publish(bundles):
    # A CLI build directory is tied to its temporary manifest. Publish a snapshot
    # only after both audits, omitting that marker. Never clear a destination.
    for path in [OUTPUT.parent, OUTPUT, *(OUTPUT / side for side in bundles)]:
        if path.is_symlink() or path.resolve() != path:
            raise ValueError(f'refusing linked output {path}')
        path.mkdir(exist_ok=True)
    for side in bundles:
        dst = OUTPUT / side
        marker = dst / '.fota-ab-probe'
        if not any(dst.iterdir()):
            with marker.open('x', encoding='ascii') as f:
                f.write(side)
        if marker.is_symlink() or not marker.is_file() or marker.read_text(encoding='ascii') != side:
            raise ValueError(f'unowned output {dst}')
    with tempfile.TemporaryDirectory(dir=OUTPUT, prefix='.publish-') as stage:
        for side, bundle in bundles.items():
            dst = OUTPUT / side
            for src in bundle.parent.iterdir():
                if src.name == '.ec200a-build':
                    continue
                if not src.is_file() or src.is_symlink():
                    raise ValueError(f'unexpected build output {src}')
                tmp = Path(stage) / src.name
                shutil.copyfile(src, tmp)
                tmp.replace(dst / src.name)
            print(f'QFlash {dst / bundle.name}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--host-only', action='store_true', help='only run Rust protocol and audio tests')
    parser.add_argument('--cli', type=Path, help='local ec200a-cli executable')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=ROOT.parent, prefix='ab-') as folder:
        tmp = Path(folder)
        os.environ.update(EC200A_OUTPUT='compact', CARGO_NET_OFFLINE='true', RUSTUP_NO_UPDATE_CHECK='1', RUSTUP_AUTO_INSTALL='0',
                          TEMP=folder, TMP=folder, TMPDIR=folder, PYTHONIOENCODING='utf-8')
        host_tests(tmp)
        if args.host_only:
            return
        cli = [args.cli.resolve(strict=True)] if args.cli else ['cargo', '--offline', 'ec200a']
        bundles = {side: build(cli, tmp, side) for side in 'AB'}
        compare(bundles['A'], bundles['B'])
        publish(bundles)


if __name__ == '__main__':
    main()
