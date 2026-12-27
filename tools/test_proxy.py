"""Compile the BETA0905 TCP regression on the host. No firmware, hardware or network access."""
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'target' / 'proxy_host'


def trait_deps(*names):
    OUT.mkdir(parents=True, exist_ok=True)
    metadata = subprocess.check_output(
        ['cargo', 'metadata', '--offline', '--locked', '--format-version', '1',
         '--filter-platform', 'armv7r-none-eabi'], cwd=ROOT)
    packages = json.loads(metadata)['packages']
    # Use the exact embedded-io traits in Cargo.lock. The firmware workspace
    # targets bare metal and deliberately has no native test target.
    deps = ['-L', f'dependency={OUT}']
    for name in names:
        pkg, = [p for p in packages if p['name'] == name and
                (name != 'embedded-hal' or p['version'].startswith('1.'))]
        lib, = [t for t in pkg['targets'] if 'lib' in t['kind']]
        crate = name.replace('-', '_')
        path = OUT / f'lib{crate}.rlib'
        subprocess.run(['rustc', '--edition', lib['edition'], '--crate-type=rlib',
                        '--crate-name', crate, lib['src_path'], *deps, '-o', path], check=True, cwd=ROOT)
        deps.extend(['--extern', f'{crate}={path}'])
    return deps


def main():
    deps = trait_deps('embedded-io', 'embedded-io-async')
    exe = OUT / ('proxy_host.exe' if sys.platform == 'win32' else 'proxy_host')
    subprocess.run(['rustc', '--edition=2024', '--cfg', 'feature="embassy"',
                    *deps, 'tools/proxy_host.rs', '-o', exe], check=True, cwd=ROOT)
    subprocess.run([exe], check=True, timeout=30, cwd=ROOT)


if __name__ == '__main__':
    main()
