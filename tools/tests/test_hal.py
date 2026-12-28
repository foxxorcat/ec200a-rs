"""Check real ARM API contracts, then run native peripheral and network mocks. No devices."""
import json
from pathlib import Path
import subprocess
import sys

import test_proxy

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / 'target' / 'hal_host'


def arm_compiler(*features, all_features=False):
    # Use cargo's actual ARM metadata, including feature selection and re-exports.
    args = ['--features', ','.join(features)] if features else []
    if all_features:
        args = ['--all-features']
    lines = subprocess.check_output(
        ['cargo', 'check', '--offline', '--locked', '-p', 'ec200a-hal',
         '--no-default-features', *args, '--message-format=json'], cwd=ROOT).splitlines()
    lib, = [Path(p) for item in map(json.loads, lines)
            if item['reason'] == 'compiler-artifact' and item['target']['name'] == 'ec200a_hal'
            for p in item['filenames'] if p.endswith('.rmeta')]
    return ['rustc', '--edition=2024', '--target=armv7r-none-eabi', '--crate-type=lib',
            '--emit=metadata', '--out-dir', OUT, '-L', f'dependency={lib.parent}',
            '-L', f'dependency={lib.parents[3] / "debug" / "deps"}',
            '--extern', f'ec200a_hal={lib}']


def control_contracts():
    # Compile each symbol separately so a missing module or a wrong error code
    # cannot mask a privilege leak. Also test net + power without cellular.
    for features in [(), ('power-control',), ('cellular-control',), ('net',),
                     ('net', 'power-control')]:
        cmd = arm_compiler(*features)
        checks = [('sys::' + name, None if 'power-control' in features else 'E0425')
                  for name in ('reboot', 'power_down')]
        if 'cellular-control' in features or 'net' in features:
            checks.extend(('net::cellular::Modem::' + name,
                           None if 'cellular-control' in features else 'E0599')
                          for name in ('stop_data_call_confirmed', 'recover_ipv4',
                                       'radio_state', 'set_cfun'))
        for path, expected in checks:
            src = f'#![no_std]\npub fn check() {{ let _ = ec200a_hal::{path}; }}'
            proc = subprocess.run([*cmd, '--error-format=json', '-'], input=src.encode(),
                                  stderr=subprocess.PIPE, cwd=ROOT)
            codes = [d['code']['code'] for d in map(json.loads, proc.stderr.splitlines())
                     if d.get('code') and d['level'] == 'error']
            if (proc.returncode != 0) != bool(expected) or codes != ([expected] if expected else []):
                raise RuntimeError(f'{features} {path}: {proc.stderr!r}')
            print(f'PASS: {features or "default"} {path} {expected or "available"}', flush=True)


def contracts():
    cmd = [*arm_compiler(all_features=True), HERE / 'hal_contracts.rs']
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
    control_contracts()
    contracts()
    deps = test_proxy.trait_deps('embedded_io', 'embedded_io_async',
                                'embedded_io_06', 'embedded_io_async_06', 'embedded_hal_02',
                                'embedded_hal', 'embedded_hal_async', 'rand_pcg',
                                'rand_core', 'rand_core_06', 'rand_core_09')
    exe = OUT / ('hal_host.exe' if sys.platform == 'win32' else 'hal_host')
    subprocess.run(['rustc', '--edition=2024', '--test', '--cfg', 'feature="periph"',
                    '--cfg', 'feature="cellular-control"',
                    '--cfg', 'feature="embassy"', '--cfg', 'feature="rng"', '--cfg', 'feature="pwm"',
                    '--cfg', 'feature="eh02"', '--cfg', 'feature="eio06"',
                    '--cfg', 'feature="rand-core-06"', '--cfg', 'feature="rand-core-09"',
                    *deps, HERE / 'hal_host.rs', '-o', exe],
                   cwd=ROOT, check=True)
    subprocess.run([exe, '--test-threads=1'], cwd=ROOT, check=True, timeout=30)
    test_proxy.main()


if __name__ == '__main__':
    main()
