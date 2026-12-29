"""Check the OSLO inventory and ARM contracts, then run native mocks. No devices."""
from collections import Counter
import csv
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import test_proxy

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ARM = 'armv7r-none-eabi'


def inventory():
    # The checked-in CSV is sufficient on public runners without a vendor image.
    abi = ROOT / 'docs/abi'
    with (abi / 'oslo_exports.csv').open(encoding='utf-8-sig', newline='') as src:
        exports = list(csv.DictReader(line for line in src if not line.startswith('#')))
    lines = (abi / 'oslo_inventory.md').read_text(encoding='utf-8').splitlines()
    rows = [[cell.strip() for cell in line.strip('|').split('|')]
            for line in lines if line.startswith('|')]
    entries = [row for row in rows if row[0].isdigit()]
    if len(exports) != 475 or len(entries) != len(exports):
        raise ValueError(f'expected 475 OSLO entries, got CSV={len(exports)}, inventory={len(entries)}')
    totals = Counter()
    for i, (exp, row) in enumerate(zip(exports, entries)):
        idx, name, addr, group, evidence = row
        symbol = f"`{exp['name']}`" if exp['name'] else '—'
        if (idx != str(i) or idx != exp['idx'] or name != symbol or addr != f"`{exp['fn']}`"
                or not evidence.startswith(('[核]', '[推]', '[未]'))
                or (not exp['name'] and exp['hash'] not in evidence)):
            raise ValueError(f'OSLO inventory mismatch at #{i}: {row}')
        totals[group] += 1
    summary = {k: int(n) for k, n, *_ in rows if n.isdigit()}
    if len(summary) != 4 or totals != summary:
        raise ValueError(f'OSLO inventory categories: {totals} != {summary}')
    print('PASS: 475 OSLO entries and four category totals', flush=True)


def arm_compiler(target, *features, all_features=False):
    args = ['--features', ','.join(features)] if features else []
    if all_features:
        args = ['--all-features']
    runtime = ['-p', 'ec200a-rt'] if all_features else []
    # Isolate both final and intermediate artifacts, even with a configured build.build-dir.
    lines = subprocess.check_output(
        ['cargo', 'check', '--lib', '--target', ARM, '--target-dir', target,
         '--offline', '--locked', '-p', 'ec200a-hal', *runtime,
         '--no-default-features', *args, '--message-format=json'], cwd=ROOT,
        env=dict(os.environ, CARGO_BUILD_BUILD_DIR=str(target))).splitlines()
    artifacts = [obj for obj in map(json.loads, lines) if obj['reason'] == 'compiler-artifact']

    # Cargo can put each crate in its own build/<package>/<hash>/out directory.
    # Keep both embedded-hal versions and the host proc macros. Deduplicate only
    # directories, never crate names, and never infer a sibling debug/deps path.
    libraries = [(item['target']['name'], Path(f)) for item in artifacts
                 for f in item['filenames'] if f.endswith(('.rmeta', '.rlib', '.dll', '.so', '.dylib'))]
    cmd = ['rustc', '--edition=2024', f'--target={ARM}', '--crate-type=lib',
           '--emit=metadata', '--out-dir', target]
    for directory in sorted({path.parent for _, path in libraries}):
        cmd += ['-L', f'dependency={directory}']
    externs = ['ec200a_hal']
    if all_features:
        externs += ['ec200a_rt', 'embassy_executor']
    for name in externs:
        matches = [path for crate, path in libraries if crate == name and path.suffix == '.rmeta']
        if len(matches) != 1 or not matches[0].is_file():
            raise RuntimeError(f'expected one Cargo metadata artifact for {name}, got {matches}')
        cmd += ['--extern', f'{name}={matches[0]}']
    return cmd


def macro_contracts(cmd):
    for case in ('sync_entry', 'async_entry'):
        subprocess.run([*cmd, '--cfg', case, HERE / 'hal_contracts.rs'], check=True, cwd=ROOT)
        print(f'PASS: {case} + spawn_task ARM', flush=True)

    reject(cmd, 'local_static_cell',
           'pub fn test() { let s = ec200a_hal::StaticCell::new(); let _ = s.init(1u8); }', 'E0597')
    reject(cmd, 'non_send_static_cell',
           'static S: ec200a_hal::StaticCell<*const u8> = ec200a_hal::StaticCell::new();', 'E0277')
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


def workspace_target():
    metadata = subprocess.check_output(
        ['cargo', 'metadata', '--format-version=1', '--offline', '--locked', '--no-deps'], cwd=ROOT)
    workspace = json.loads(metadata)
    packages = {p['name']: p['features'] for p in workspace['packages']}
    for name in ('ec200a-hal', 'ec200a-rt'):
        features = packages[name]
        if features.keys() != {'default', 'embassy'} or features['default']:
            raise ValueError(f'{name} must expose only default (sync) and embassy')

    return Path(workspace['target_directory'])


def control_contracts(target):
    # Runtime side effects are explicit calls in both modes. Only the async
    # API should depend on feature selection. Check each symbol independently.
    common = [
        'audio::Audio::external', 'audio::Audio::internal', 'audio::Recorder::read_block',
        'audio::Audio::playback_blocking', 'audio::BlockingPlayback::write_block',
        'audio::Playback::write_block', 'audio::Playback::try_event',
        'fota::Package::from_trusted_manifest', 'fota::Writer::create', 'fota::Writer::write',
        'fota::Writer::verify', 'fota::verify_package', 'fota::commit_update',
        'fota::remove_package', 'fota::CommitReturned::reboot',
        'console::write_all', 'console::Console::available', 'console::Console::try_read',
        'StaticCell::<u32>::new', 'StaticCell::<u32>::init', 'StaticCell::<u32>::try_init',
        'sys::reboot', 'sys::power_down', 'port3::Port3::open', 'console::Console::enter_download',
        'os_diag::current_task_info', 'os_diag::current_task_stack_stats', 'os_diag::heap_stats',
        'pm::boot_reason',
        'net::sms::read', 'net::sms::send_text', 'net::events::Event::sms_arrival',
        'net::cellular::Modem::identifiers', 'net::cellular::Modem::nitz_time',
        'net::cellular::SignalStrength::lte_rssi_dbm', 'pm::Pm::power_key_pressed',
        'net::eth::snapshot', 'net::eth::EthNetif::take', 'net::sync::UdpSocket::bind',
        *('net::usbnet::UsbNet::' + name for name in ('snapshot', 'set_worktype', 'open', 'close')),
        *('net::cellular::Modem::' + name for name in ('stop_data_call_confirmed', 'recover_ipv4',
                                                       'radio_state', 'set_cfun')),
    ]
    for features in [(), ('embassy',)]:
        cmd = arm_compiler(target / ('embassy' if features else 'sync'), *features)
        checks = [(path, None) for path in common]
        checks.extend((path, None if features else code) for path, code in [
            ('audio::Playback::next_event', 'E0599'),
            ('net::async_io::AsyncUdpSocket::bind', 'E0433'),
            ('uart::Uart::new_async::<ec200a_hal::peripherals::Uart1>', 'E0599'),
            ('port3::Port3::enable_async', 'E0599'),
        ])
        for path, expected in checks:
            src = f'#![no_std]\npub fn check() {{ let _ = ec200a_hal::{path}; }}'
            proc = subprocess.run([*cmd, '--error-format=json', '-'], input=src.encode(),
                                  stderr=subprocess.PIPE, cwd=ROOT)
            codes = [d['code']['code'] for d in map(json.loads, proc.stderr.splitlines())
                     if d.get('code') and d['level'] == 'error']
            if (proc.returncode != 0) != bool(expected) or codes != ([expected] if expected else []):
                raise RuntimeError(f'{features} {path}: {proc.stderr!r}')
            print(f'PASS: {features or "default"} {path} {expected or "available"}', flush=True)


def contracts(target):
    compiler = arm_compiler(target / 'contracts', all_features=True)
    macro_contracts(compiler)
    cmd = [*compiler, HERE / 'hal_contracts.rs']
    subprocess.run(cmd, check=True, cwd=ROOT)
    for case, expected in [('drop_async_listener', 'E0505'), ('drop_sync_listener', 'E0505'),
                           ('release_port3', 'E0505'), ('reuse_uart_rx', 'E0499'),
                           ('bare_download', 'E0599'), ('reuse_console', 'E0499'),
                           ('reuse_rts', 'E0499'), ('reuse_cts', 'E0499'),
                           ('wrong_cts', 'E0308'), ('pinless_flow', 'E0599'),
                           ('reuse_pcm_spi', 'E0499'), ('reuse_spi_pcm', 'E0499'),
                           ('audio_spi_conflict', 'E0382'), ('audio_i2c_conflict', 'E0382'),
                           ('send_record', 'E0277'), ('send_playback', 'E0277'),
                           ('send_blocking', 'E0277'), ('blocking_event', 'E0599'),
                           ('audio_set_volume', 'E0425'),
                           ('power_key_callback', 'E0599'), ('mutate_signal', 'E0594'),
                           ('assume_peak', 'E0308'), ('foreign_tasks', 'E0425'),
                           ('unchecked_boot', 'E0308'), ('fat_as_fdi', 'E0599'),
                           ('fota_reuse', 'E0382'), ('fota_no_check', 'E0308'),
                           ('fota_send', 'E0277'), ('fota_borrow', 'E0499'),
                           ('fota_http', 'E0425'),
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
        conflicts = {'reuse_pcm_spi': 4, 'reuse_spi_pcm': 4, 'audio_spi_conflict': 4,
                     'audio_i2c_conflict': 2}
        expected_codes = [expected] * conflicts.get(case, 1)
        if proc.returncode == 0 or codes != expected_codes:
            raise RuntimeError(f'{case} expected {expected_codes}, got {proc.stderr!r}')
        print(f'PASS: {case} rejected ({expected})', flush=True)


def main():
    inventory()
    out = workspace_target() / 'hal_host'
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out, prefix='arm-') as tmp:
        control_contracts(Path(tmp))
        contracts(Path(tmp))

    # The native mocks below must link runnable binaries, not emit metadata.
    deps = test_proxy.trait_deps('embedded_io', 'embedded_io_async',
                                'embedded_io_06', 'embedded_io_async_06', 'embedded_hal_02',
                                'embedded_hal', 'embedded_hal_async', 'rand_pcg',
                                'rand_core', 'rand_core_06', 'rand_core_09')
    exe = out / ('hal_host.exe' if sys.platform == 'win32' else 'hal_host')
    subprocess.run(['rustc', '--edition=2024', '--test', '--cfg', 'feature="embassy"',
                    *deps, HERE / 'hal_host.rs', '-o', exe],
                   cwd=ROOT, check=True)
    subprocess.run([exe, '--test-threads=1'], cwd=ROOT, check=True, timeout=30)
    task = out / ('task_host.exe' if sys.platform == 'win32' else 'task_host')
    subprocess.run(['rustc', '--edition=2024', '--test', HERE / 'task_host.rs', '-o', task],
                   cwd=ROOT, check=True)
    subprocess.run([task], cwd=ROOT, check=True, timeout=30)
    diag = out / ('os_diag_host.exe' if sys.platform == 'win32' else 'os_diag_host')
    subprocess.run(['rustc', '--edition=2024', '--test', HERE / 'os_diag_host.rs', '-o', diag],
                   cwd=ROOT, check=True)
    subprocess.run([diag], cwd=ROOT, check=True, timeout=30)
    eth = out / ('eth_host.exe' if sys.platform == 'win32' else 'eth_host')
    subprocess.run(['rustc', '--edition=2024', '--test', HERE / 'eth_host.rs', '-o', eth],
                   cwd=ROOT, check=True)
    subprocess.run([eth, '--test-threads=1'], cwd=ROOT, check=True, timeout=30)
    audio = out / ('audio_host.exe' if sys.platform == 'win32' else 'audio_host')
    subprocess.run(['rustc', '--edition=2024', '--test', '--cfg', 'feature="embassy"',
                    HERE / 'audio_host.rs', '-o', audio], cwd=ROOT, check=True)
    subprocess.run([audio, '--test-threads=1'], cwd=ROOT, check=True, timeout=30)
    fota = out / ('fota_host.exe' if sys.platform == 'win32' else 'fota_host')
    subprocess.run(['rustc', '--edition=2024', '--test', HERE / 'fota_host.rs', '-o', fota],
                   cwd=ROOT, check=True)
    subprocess.run([fota, '--test-threads=1'], cwd=ROOT, check=True, timeout=30)
    test_proxy.main()


if __name__ == '__main__':
    main()
