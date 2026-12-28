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
    runtime = ['-p', 'ec200a-rt'] if all_features else []
    lines = subprocess.check_output(
        ['cargo', 'check', '--offline', '--locked', '-p', 'ec200a-hal', *runtime,
         '--no-default-features', *args, '--message-format=json'], cwd=ROOT).splitlines()
    artifacts = [obj for obj in map(json.loads, lines) if obj['reason'] == 'compiler-artifact']

    def metadata(name):
        path, = [Path(p) for item in artifacts if item['target']['name'] == name
                 for p in item['filenames'] if p.endswith('.rmeta')]
        return path

    lib = metadata('ec200a_hal')
    cmd = ['rustc', '--edition=2024', '--target=armv7r-none-eabi', '--crate-type=lib',
           '--emit=metadata', '--out-dir', OUT, '-L', f'dependency={lib.parent}',
           '-L', f'dependency={lib.parents[3] / "debug" / "deps"}',
           '--extern', f'ec200a_hal={lib}']
    if all_features:
        for name in ['ec200a_rt', 'embassy_executor']:
            cmd += ['--extern', f'{name}={metadata(name)}']
    return cmd


def macro_contracts(cmd):
    for case in ('sync_entry', 'async_entry'):
        subprocess.run([*cmd, '--cfg', case, HERE / 'hal_contracts.rs'], check=True, cwd=ROOT)
        print(f'PASS: {case} + spawn_task ARM', flush=True)

    private = 'expects a private, safe Rust fn'
    cases = [
        ('async', 'async fn main() {}', 'cannot wrap async fn'),
        ('parameter', 'fn main(_: usize) -> ! { loop {} }', 'no parameters or generics'),
        ('generic', 'fn main<T>() -> ! { loop {} }', 'no parameters or generics'),
        ('unit', 'fn main() {}', 'explicit -> !'),
        ('return', 'fn main() -> u32 { 0 }', 'explicit -> !'),
        ('unsafe', 'unsafe fn main() -> ! { loop {} }', private),
        ('abi', 'extern "C" fn main() -> ! { loop {} }', private),
        ('public', 'pub fn main() -> ! { loop {} }', private),
        ('attribute', 'fn main() -> ! { loop {} }', 'takes no arguments'),
    ]
    for case, item, expected in cases:
        attr = 'entry(extra)' if case == 'attribute' else 'entry'
        reject(cmd, case, f'#[ec200a_rt::{attr}] {item}', expected)
    task = 'ec200a_hal::spawn_task!(name = "worker", priority = 100, stack = 4096, '
    for case, body, expected in [
        ('implicit_capture', '|| { let _ = n; }', 'E0434'),
        ('borrowed', "context = &n, |_v: &'static u32| {}", 'E0597'),
        ('non_send', 'context = &n as *const u32, |_v: *const u32| {}', 'E0277'),
    ]:
        reject(cmd, case, 'pub fn check(n: u32) { let _ = ' + task + body + '); }', expected)


def reject(cmd, case, item, expected):
    proc = subprocess.run([*cmd, '--error-format=json', '-'], cwd=ROOT, stderr=subprocess.PIPE,
                          input=f'#![no_std]\n{item}'.encode())
    errors = [d for d in map(json.loads, proc.stderr.splitlines()) if d['level'] == 'error']
    if not proc.returncode or not any(expected in d['message'] or
                                     (d.get('code') or {}).get('code') == expected for d in errors):
        raise RuntimeError(f'{case} expected {expected}, got {proc.stderr!r}')
    print(f'PASS: {case} rejected ({expected})', flush=True)


def control_contracts():
    # Compile each symbol separately so a missing module or a wrong error code
    # cannot mask a privilege leak. Also test net + power without cellular.
    for features in [(), ('power-control',), ('cellular-control',), ('net',),
                     ('net', 'power-control'), ('eth',)]:
        cmd = arm_compiler(*features)
        checks = [('sys::' + name, None if 'power-control' in features else 'E0425')
                  for name in ('reboot', 'power_down')]
        if features in [(), ('net',)]:
            checks.extend(('net::' + name, None if features else 'E0433')
                          for name in ('sms::read', 'sms::send_text', 'events::Event::sms_arrival',
                                       'cellular::Modem::identifiers', 'cellular::Modem::nitz_time',
                                       'usbnet::UsbNet::snapshot'))
        if any(name in features for name in ('cellular-control', 'net', 'eth')):
            checks.extend(('net::usbnet::UsbNet::' + name,
                           None if 'cellular-control' in features else 'E0599')
                          for name in ('set_worktype', 'open', 'close'))
            checks.extend(('net::eth::' + name, None if 'eth' in features else 'E0433')
                          for name in ('snapshot', 'EthNetif::take'))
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
    compiler = arm_compiler(all_features=True)
    macro_contracts(compiler)
    cmd = [*compiler, HERE / 'hal_contracts.rs']
    subprocess.run(cmd, check=True, cwd=ROOT)
    for case, expected in [('drop_async_listener', 'E0505'), ('drop_sync_listener', 'E0505'),
                           ('release_port3', 'E0505'), ('reuse_uart_rx', 'E0499'),
                           ('reuse_rts', 'E0499'), ('reuse_cts', 'E0499'),
                           ('wrong_cts', 'E0308'), ('pinless_flow', 'E0599'),
                           ('reuse_pcm_spi', 'E0499'), ('reuse_spi_pcm', 'E0499'),
                           ('debug_id', 'E0277'), ('display_id', 'E0277'),
                           ('debug_ids', 'E0277'), ('display_ids', 'E0277'),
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
        # Competing SPI1 and PCM reservations must collide on *all four* pads.
        expected_codes = [expected] * (4 if case in ('reuse_pcm_spi', 'reuse_spi_pcm') else 1)
        if proc.returncode == 0 or codes != expected_codes:
            raise RuntimeError(f'{case} expected {expected_codes}, got {proc.stderr!r}')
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
    task = OUT / ('task_host.exe' if sys.platform == 'win32' else 'task_host')
    subprocess.run(['rustc', '--edition=2024', '--test', HERE / 'task_host.rs', '-o', task],
                   cwd=ROOT, check=True)
    subprocess.run([task], cwd=ROOT, check=True, timeout=30)
    eth = OUT / ('eth_host.exe' if sys.platform == 'win32' else 'eth_host')
    subprocess.run(['rustc', '--edition=2024', '--test', HERE / 'eth_host.rs', '-o', eth],
                   cwd=ROOT, check=True)
    subprocess.run([eth, '--test-threads=1'], cwd=ROOT, check=True, timeout=30)
    test_proxy.main()


if __name__ == '__main__':
    main()
