"""Build and audit the industrial probe offline in a new standalone project.

Use Python 3.11+ after initializing the SDK. No serial or vendor process is run.
By default the temporary project is removed. --project retains a NEW external
project for manual ELF inspection. --cli selects a prebuilt ec200a-cli binary.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]
NAME = 'industrial-node'


def packages(lock):
    return {(p['name'], p['version'], p['source'], p['checksum'])
            for p in tomllib.loads(lock.read_text(encoding='utf-8'))['package'] if 'source' in p}


def host_tests():
    with tempfile.TemporaryDirectory(prefix='node-input-') as tmp:
        exe = Path(tmp) / ('parser.exe' if os.name == 'nt' else 'parser')
        source = Path(__file__).with_name('industrial_input.rs')
        subprocess.run(['rustc', '--edition=2024', '--test', source, '-o', exe], check=True)
        subprocess.run([exe], check=True)


def check_symbols(report, elf, size):
    # Use the same llvm-nm that generated this fresh report. Require a single
    # BSS allocation covering both A/B workspaces and the TLS session.
    nm = next(line.split(':', 1)[1].strip() for line in report.splitlines()
              if line.startswith('nm  :'))
    table = subprocess.check_output([nm, '-S', str(elf)], encoding='utf-8')
    rows = [line.split(maxsplit=3) for line in table.splitlines()]
    syms = {row[3]: (int(row[1], 16), row[2]) for row in rows if len(row) == 4}
    scratch, = [size for name, (size, kind) in syms.items() if 'SCRATCH' in name and kind in 'Bb']
    if scratch < 2 * (1049 + 537) + 2048:
        raise ValueError('missing static NV or TLS workspace')
    required = {'__pender', 'enter_download', 'quectel_nv_fat_write_file', 'ql_machine_wdt_feed',
                'ql_spi_init', 'ql_stop_data_call', 'ql_start_data_call', 'lwip_recvfrom',
                'mbedtls_ssl_handshake'}
    if required - syms.keys():
        raise ValueError(f'missing subsystem symbols {required - syms.keys()}')
    heap, = [int(row[0], 16) for row in rows if row[-1:] == ['__heap_start']]
    if (size['base'] + size['static_bytes'] != heap
            or heap + size['remaining_bytes'] != 0x07470000
            or size['app_bin_bytes'] != elf.with_name('app.bin').stat().st_size):
        raise ValueError('size disagrees with linker or compressed image')
    if len(size['frames']) != 5 or not size['frames'][0]['bytes'] or size['warning_count']:
        raise ValueError(f'unexpected or oversized industrial frames {size["frames"]}')
    graph = size['call_graph']
    entries = {item['path'][0]['name']: item for item in graph['entries']}
    worker, = [v for k, v in entries.items() if '__ec200a_trampoline' in k]
    if ('rust_main' not in entries or '+ffi' not in worker['flags']
            or worker['total_bytes'] <= worker['path'][0]['bytes']
            or graph['deepest'][0]['total_bytes'] < worker['total_bytes']):
        raise ValueError('incomplete industrial worker graph')
    print(f'worker static chain {worker["total_bytes"]} B {worker["flags"]}')
    print(f'static scratch {scratch} B in .bss, largest frame {size["frames"][0]["bytes"]} B')


def run(project, cli):
    if project == ROOT or ROOT in project.parents or project.exists() or project.is_symlink():
        raise ValueError('use a new project directory outside the SDK')
    env = dict(os.environ, EC200A_OUTPUT='compact', CARGO_NET_OFFLINE='true', RUSTUP_NO_UPDATE_CHECK='1')

    def invoke(*args):
        proc = subprocess.run([*cli, *args], cwd=ROOT, env=env, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, encoding='utf-8', errors='replace')
        if proc.returncode:
            raise RuntimeError(proc.stdout)
        return proc.stdout

    invoke('new', project, '--name', NAME, '--template', 'embassy')
    manifest = project / 'Cargo.toml'
    text = manifest.read_text(encoding='utf-8')
    # Reuse the shipped Embassy starter and the exact existing SDK versions.
    deps = tomllib.loads(text)['dependencies']
    if any(deps[name].get('features') != ['embassy'] for name in ('ec200a-rt', 'ec200a-hal')):
        raise ValueError('unexpected embassy template')
    text = text.replace('[dependencies]', '[dependencies]\nembassy-sync = "=0.8.0"\n'
                        'embassy-time = { version = "=0.5.2", features = ["tick-hz-1_000"] }', 1)
    manifest.write_text(text, encoding='utf-8')
    shutil.copyfile(Path(__file__).with_name('industrial_node.rs'), project / 'src/main.rs')
    shutil.copyfile(Path(__file__).with_name('industrial_input.rs'), project / 'src/industrial_input.rs')
    shutil.copyfile(ROOT / 'examples/net_demo/src/demo-roots.pem', project / 'src/demo-roots.pem')
    subprocess.run(['cargo', 'generate-lockfile', '--offline'], cwd=project, check=True, env=env)
    lock = project / 'Cargo.lock'
    before = lock.read_bytes()
    if packages(lock) - packages(ROOT / 'Cargo.lock'):
        raise ValueError('third-party package outside SDK lockfile')

    build = invoke('build', '--project', project)
    if f'BUILD PASS  app={NAME}' not in build:
        raise RuntimeError(build)
    dist = project / 'dist' / NAME
    size = json.loads(subprocess.check_output(
        [*cli, 'size', '--project', project, '--json', '--call-graph', '--top', '5', '--stack-warn', '1024'],
        cwd=ROOT, env=env))
    for report, count in [('check', 28), ('verify', 23), ('verify_orig_roundtrip', 22)]:
        data = (dist / (report + '.txt')).read_text(encoding='utf-8')
        if f'0 checks failed, {count} passed)' not in data:
            raise RuntimeError(data)
        if report == 'check':
            check_symbols(data, dist / (NAME + '.elf'), size)
            for key in ('[PASS] IRQ1 ', '[PASS] SDK1 ', 'bad=[]', 'alloc_syms=[] wfe=0'):
                if key not in data:
                    raise RuntimeError(f'missing {key} in image report')
        print(f'{report} {count}/{count}')
    preflight = invoke('flash', '--project', project, '--dry-run', '--no-flash-tools')
    if f'DRY RUN PASS app={NAME}' not in preflight or 'Starting SWDConsole' in preflight:
        raise RuntimeError(preflight)
    if lock.read_bytes() != before:
        raise RuntimeError('external lockfile changed during build or dry run')
    print('IRQ1, SDK1, offline dry run PASS')
    for name in (NAME + '.raw.bin', 'app.bin'):
        blob = (dist / name).read_bytes()
        print(f'{name} {len(blob)} B sha256={hashlib.sha256(blob).hexdigest()}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', type=Path, help='path to the local ec200a-cli executable')
    parser.add_argument('--project', type=Path, help='keep the project in this new external directory')
    parser.add_argument('--host-only', action='store_true', help='only test the REPL parser, no SDK inputs')
    args = parser.parse_args()
    host_tests()
    if args.host_only:
        return
    cli = [args.cli.resolve(strict=True)] if args.cli else ['cargo', '--offline', 'ec200a']
    if args.project:
        run(args.project.resolve(), cli)
    else:
        with tempfile.TemporaryDirectory(dir=ROOT.parent, prefix='ec-industrial-') as tmp:
            run(Path(tmp) / NAME, cli)


if __name__ == '__main__':
    main()
