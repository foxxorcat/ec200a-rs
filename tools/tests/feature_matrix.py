"""Check both SDK modes with one rustdoc process at a time."""
import argparse
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--list', action='store_true', help='only list the feature sets')
    args = parser.parse_args()
    metadata = subprocess.check_output(
        ['cargo', 'metadata', '--format-version=1', '--offline', '--locked', '--no-deps'], cwd=ROOT)
    packages = {p['name']: p['features'] for p in json.loads(metadata)['packages']}
    for name in ('ec200a-hal', 'ec200a-rt'):
        features = packages[name]
        if features.keys() != {'default', 'embassy'} or features['default']:
            raise ValueError(f'{name} must expose only default (sync) and embassy')

    env = os.environ.copy()
    if 'CARGO_ENCODED_RUSTDOCFLAGS' in env:
        flags = env['CARGO_ENCODED_RUSTDOCFLAGS']
        env['CARGO_ENCODED_RUSTDOCFLAGS'] = (flags + '\x1f-Dwarnings').lstrip('\x1f')
    else:
        env['RUSTDOCFLAGS'] = (env.get('RUSTDOCFLAGS', '') + ' -D warnings').strip()
    for mode, flags in [('sync', []), ('embassy', ['--all-features'])]:
        print(mode, flush=True)
        if args.list:
            continue
        common = ['--offline', '--locked', '-j1', '-p', 'ec200a-hal', '-p', 'ec200a-rt',
                  '-p', 'ec200a-macros', *flags]
        for tool, extra in [('clippy', ['--', '-D', 'warnings']), ('doc', ['--no-deps'])]:
            subprocess.run(['cargo', tool, *common, *extra], cwd=ROOT, env=env, check=True)
            print(f'PASS {tool} {mode}', flush=True)


if __name__ == '__main__':
    main()
