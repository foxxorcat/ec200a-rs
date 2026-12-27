"""Check real ARM API contracts, then run native peripheral and network mocks. No devices."""
import json
from pathlib import Path
import subprocess
import sys

import test_proxy

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'target' / 'hal_host'


def power_disabled():
    lines = subprocess.check_output(
        ['cargo', 'check', '--offline', '--locked', '-p', 'ec200a-hal',
         '--no-default-features', '--message-format=json'], cwd=ROOT).splitlines()
    lib, = [Path(p) for item in map(json.loads, lines)
            if item['reason'] == 'compiler-artifact' and item['target']['name'] == 'ec200a_hal'
            for p in item['filenames'] if p.endswith('.rmeta')]
    for name in ['reboot', 'power_down']:
        src = f'#![no_std]\npub fn check() {{ let _ = ec200a_hal::sys::{name}; }}'
        proc = subprocess.run(['rustc', '--edition=2024', '--target=armv7r-none-eabi',
            '--crate-type=lib', '--emit=metadata', '--out-dir', OUT, '-L', f'dependency={lib.parent}',
            '--extern', f'ec200a_hal={lib}', '--error-format=json', '-'], input=src.encode(),
            stderr=subprocess.PIPE, cwd=ROOT)
        codes = [d['code']['code'] for d in map(json.loads, proc.stderr.splitlines())
                 if d.get('code') and d['level'] == 'error']
        if not proc.returncode or codes != ['E0425']:
            raise RuntimeError(f'{name} not gated: {proc.stderr!r}')
        print(f'PASS: {name} disabled by default (E0425)')


def contracts():
    # Use cargo's actual ARM metadata, including feature selection and re-exports.
    lines = subprocess.check_output(
        ['cargo', 'check', '--offline', '--locked', '-p', 'ec200a-hal',
         '--all-features', '--message-format=json'], cwd=ROOT).splitlines()
    lib, = [Path(p) for item in map(json.loads, lines)
            if item['reason'] == 'compiler-artifact' and item['target']['name'] == 'ec200a_hal'
            for p in item['filenames'] if p.endswith('.rmeta')]
    cmd = ['rustc', '--edition=2024', '--target=armv7r-none-eabi', '--crate-type=lib',
           '--emit=metadata', '--out-dir', OUT, '-L', f'dependency={lib.parent}',
           '-L', f'dependency={lib.parents[3] / "debug" / "deps"}',
           '--extern', f'ec200a_hal={lib}', 'tools/hal_contracts.rs']
    subprocess.run(cmd, check=True, cwd=ROOT)
    for case, expected in [('drop_async_listener', 'E0505'), ('drop_sync_listener', 'E0505'),
                           ('release_port3', 'E0505'), ('reuse_uart_rx', 'E0499'),
                           ('oversized_nv', 'E0277'), ('reuse_fs', 'E0499'), ('reuse_pin', 'E0499'),
                           ('reuse_pwm', 'E0499'), ('wrong_pwm_pin', 'E0308'),
                           ('raw_adc', 'E0308'), ('rtc_alarm', 'E0599'), ('reuse_feeder', 'E0382'),
                           ('hw_version', 'E0425'), ('log_sn', 'E0277'),
                           ('crypto06', 'E0277'), ('crypto09', 'E0277'),
                           ('crypto10', 'E0277'), ('spi_full_duplex', 'E0277')]:
        proc = subprocess.run([*cmd, '--cfg', case, '--error-format=json'],
                              cwd=ROOT, stderr=subprocess.PIPE)
        codes = [d['code']['code'] for d in map(json.loads, proc.stderr.splitlines())
                 if d.get('code') and d['level'] == 'error']
        if proc.returncode == 0 or codes != [expected]:
            raise RuntimeError(f'{case} expected {expected}, got {proc.stderr!r}')
        print(f'PASS: {case} rejected ({expected})', flush=True)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    power_disabled()
    contracts()
    deps = test_proxy.trait_deps('embedded_io', 'embedded_io_async',
                                'embedded_io_06', 'embedded_io_async_06', 'embedded_hal_02',
                                'embedded_hal', 'embedded_hal_async', 'rand_pcg',
                                'rand_core', 'rand_core_06', 'rand_core_09')
    exe = OUT / ('hal_host.exe' if sys.platform == 'win32' else 'hal_host')
    subprocess.run(['rustc', '--edition=2024', '--test', '--cfg', 'feature="periph"',
                    '--cfg', 'feature="power-control"',
                    '--cfg', 'feature="embassy"', '--cfg', 'feature="rng"', '--cfg', 'feature="pwm"',
                    '--cfg', 'feature="eh02"', '--cfg', 'feature="eio06"',
                    '--cfg', 'feature="rand-core-06"', '--cfg', 'feature="rand-core-09"',
                    *deps, 'tools/hal_host.rs', '-o', exe],
                   cwd=ROOT, check=True)
    subprocess.run([exe, '--test-threads=1'], cwd=ROOT, check=True, timeout=30)
    test_proxy.main()


if __name__ == '__main__':
    main()
