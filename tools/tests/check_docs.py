"""Check local inline Markdown links, heading slugs and explicit anchors offline."""
from pathlib import Path
import posixpath
import re
import subprocess
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[2]


def prose(path):
    fence = None
    for number, line in enumerate(path.read_text(encoding='utf-8-sig').splitlines(), 1):
        marker = re.match(r'^ {0,3}(`{3,}|~{3,})', line)
        if marker:
            if not fence:
                fence = marker[1]
            elif marker[1].startswith(fence):
                fence = None
        elif not fence:
            yield number, line


def anchors(lines):
    seen = set()
    for _, line in lines:
        seen.update(re.findall(r'<a (?:id|name)="([^"]+)"', line))
        title = re.match(r'^#{1,6} +(.*)', line)
        if title:
            slug = re.sub(r'[^\w -]', '', title[1].strip().lower()).replace(' ', '-')
            name = slug
            i = 0
            while name in seen:
                i += 1
                name = f'{slug}-{i}'
            seen.add(name)
    return seen


def main():
    names = subprocess.check_output(['git', 'ls-files', '-z', '--cached', '--others',
                                     '--exclude-standard'], cwd=ROOT).decode().split(chr(0))
    files = {f for f in names if f and (ROOT / f).is_file()}
    paths = files | {p.as_posix() for f in files for p in Path(f).parents}
    docs = {f: list(prose(ROOT / f)) for f in files if f.endswith('.md')}
    ids = {f: anchors(lines) for f, lines in docs.items()}
    links = fragments = errors = 0
    for f, lines in sorted(docs.items()):
        for number, line in lines:
            line = re.sub(r'(`+).*?\1', 'code', line)
            for href in re.findall(r'\]\(([^ )]+)', line):
                url = urlsplit(href)
                if url.scheme or url.netloc:
                    continue
                target = posixpath.normpath(posixpath.join(posixpath.dirname(f), unquote(url.path))) if url.path else f
                links += 1
                fragments += bool(url.fragment)
                if target not in paths or (url.fragment and unquote(url.fragment) not in ids.get(target, ())):
                    print(f'{f}:{number}: broken link {href}')
                    errors += 1
    print(f'{len(docs)} Markdown files, {links} local links, {fragments} anchors, {errors} errors')
    return int(errors != 0)


if __name__ == '__main__':
    raise SystemExit(main())
