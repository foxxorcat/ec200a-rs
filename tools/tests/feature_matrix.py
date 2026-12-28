"""Check every distinct HAL feature closure without running multiple rustdocs."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[2]
HAL = 'ec200a-hal'
OUTPUT = threading.Lock()


def closures():
    metadata = subprocess.check_output(
        ['cargo', 'metadata', '--format-version=1', '--offline', '--locked', '--no-deps'],
        cwd=ROOT)
    features, = [p['features'] for p in json.loads(metadata)['packages'] if p['name'] == HAL]
    if features.pop('default'):
        raise ValueError('HAL default features must stay empty')
    # Compute each local feature's transitive prerequisites. dep: entries
    # activate optional crates, not independently selectable HAL features.
    configs = {frozenset()}
    for feature in features:
        active, pending = set(), [feature]
        while pending:
            name = pending.pop()
            if name in active or name.startswith('dep:'):
                continue
            active.add(name)
            pending.extend(features[name])
        configs |= {c.union(active) for c in configs}
    return sorted(','.join(sorted(c)) for c in configs)


def run(tool, cases, stop):
    # An isolated target per worker avoids Cargo lock contention. Rotate the
    # whole directory so the documentation index and ARM metadata stay bounded.
    env = dict(os.environ, CARGO_INCREMENTAL='0', CARGO_PROFILE_DEV_DEBUG='0')
    if tool == 'doc':
        if 'CARGO_ENCODED_RUSTDOCFLAGS' in env:
            flags = env['CARGO_ENCODED_RUSTDOCFLAGS']
            env['CARGO_ENCODED_RUSTDOCFLAGS'] = (flags + '\x1f-Dwarnings').lstrip('\x1f')
        else:
            env['RUSTDOCFLAGS'] = (env.get('RUSTDOCFLAGS', '') + ' -D warnings').strip()
    suffix = ['--no-deps'] if tool == 'doc' else ['--', '-D', 'warnings']
    base = ['cargo', tool, '--offline', '--locked', '-p', HAL, '--no-default-features', '-j1']
    for start in range(0, len(cases), 60):
        with tempfile.TemporaryDirectory(prefix='hal-' + tool + '-', dir=ROOT / 'target') as tmp:
            env['CARGO_TARGET_DIR'] = tmp
            for number, features in cases[start:start + 60]:
                if stop.is_set():
                    return
                args = ['--features', features] if features else []
                proc = subprocess.run(base + args + suffix, cwd=ROOT, env=env,
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                if proc.returncode:
                    stop.set()
                    raise RuntimeError(f'{tool} {number} {features}\n{proc.stdout.decode(errors="replace")}')
                with OUTPUT:
                    print(f'PASS {tool} {number} {features or "-"}', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--list', action='store_true', help='only list the feature sets')
    parser.add_argument('--clippy-jobs', type=int, choices=range(1, 5), default=2)
    args = parser.parse_args()
    cases = list(enumerate(closures(), 1))
    print(f'{len(cases)} distinct HAL feature sets', flush=True)
    if args.list:
        for number, features in cases:
            print(number, features or '-')
        return
    (ROOT / 'target').mkdir(exist_ok=True)
    stop = threading.Event()
    with ThreadPoolExecutor(max_workers=1 + args.clippy_jobs) as pool:
        jobs = [pool.submit(run, 'doc', cases, stop)]
        jobs.extend(pool.submit(run, 'clippy', cases[i::args.clippy_jobs], stop)
                    for i in range(args.clippy_jobs))
        try:
            for job in as_completed(jobs):
                job.result()
        finally:
            stop.set()
    print(f'PASS {len(cases)} Clippy and {len(cases)} Rustdoc checks')


if __name__ == '__main__':
    main()
