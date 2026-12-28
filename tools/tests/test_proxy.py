"""Compile the BETA0905 TCP regression on the host. No firmware, hardware or network access."""
import json
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / 'target' / 'proxy_host'


def trait_deps(*aliases):
    """Compile the locked HAL trait dependencies for the host, retaining aliases."""
    OUT.mkdir(parents=True, exist_ok=True)
    graph = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--offline', '--locked', '--all-features',
         '--format-version', '1', '--filter-platform', 'armv7r-none-eabi'], cwd=ROOT))
    packages = {p['id']: p for p in graph['packages']}
    nodes = {n['id']: n for n in graph['resolve']['nodes']}
    hal, = [p for p in packages.values() if p['name'] == 'ec200a-hal']
    direct = {d['name']: d['pkg'] for d in nodes[hal['id']]['deps']}
    search = ['-L', f'dependency={OUT}']
    built = {}

    def compile_lib(key):
        if key in built:
            return built[key]
        pkg, node = packages[key], nodes[key]
        lib, = [t for t in pkg['targets'] if 'lib' in t['kind']]
        crate = lib['name']
        version = pkg['version'].replace('.', '_')
        path = OUT / f'lib{crate}-{version}.rlib'
        args = ['rustc', '--edition', lib['edition'], '--crate-type=rlib',
                '--crate-name', crate, '-C', f'metadata={version}', *search]
        for feat in node['features']:
            args += ['--cfg', f'feature="{feat}"']
        for dep in node['deps']:
            args += ['--extern', f"{dep['name']}={compile_lib(dep['pkg'])}"]
        subprocess.run([*args, lib['src_path'], '-o', path], check=True, cwd=ROOT)
        built[key] = path
        return path

    args = search.copy()
    for name in aliases:
        args += ['--extern', f'{name}={compile_lib(direct[name])}']
    return args


def main():
    deps = trait_deps('embedded_io', 'embedded_io_async', 'embedded_io_06', 'embedded_io_async_06')
    exe = OUT / ('proxy_host.exe' if sys.platform == 'win32' else 'proxy_host')
    subprocess.run(['rustc', '--edition=2024', '--cfg', 'feature="embassy"',
                    '--cfg', 'feature="net"', '--cfg', 'feature="eio06"',
                    *deps, HERE / 'proxy_host.rs', '-o', exe], check=True, cwd=ROOT)
    subprocess.run([exe], check=True, timeout=30, cwd=ROOT)


if __name__ == '__main__':
    main()
