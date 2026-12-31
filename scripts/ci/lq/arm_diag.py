"""One-shot native ARM comparison. Only relative artifact names and digests leave the runner."""
import hashlib
import json
import mmap
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys

REV = '9a95422aded99bf86ad360a1f0a791e029313130'
TREE = 'e0850a05c2d52fe6c2efea225a3ac9522ae94442'
PIN = '1.101.0'
NODE = 'citrate-node'


def check(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def part(buf, start, size):
    check(0 <= start <= start + size <= len(buf), 'invalid binary bounds')
    return buf[start:start + size]


def name(raw):
    # No paths outside the target, newlines, terminal escapes or command delimiters.
    if re.fullmatch(rb'[a-zA-Z0-9_.$/+@-]{1,512}', raw) and not raw.startswith(b'/') and b'..' not in raw:
        return raw.decode('ascii')
    return 'opaque-' + sha(raw)


def members(buf):
    """GNU and BSD ar. Report content separately from order and archive metadata."""
    check(bytes(buf[:8]) == b'!<arch>\n', 'unexpected archive type')
    cursor, strings, rows = 8, b'', {}
    while cursor < len(buf):
        header = bytes(part(buf, cursor, 60))
        check(header[58:] == b'`\n', 'bad archive header')
        size = int(header[48:58])
        body = part(buf, cursor + 60, size)
        cursor += 60 + size + size % 2
        label = header[:16].rstrip()
        if label == b'//':
            strings = bytes(body)
            continue
        if label in (b'/', b'/SYM64/'):
            continue
        if label.startswith(b'#1/'):
            n = int(label[3:])
            label = bytes(part(body, 0, n)).rstrip(b'\0')
            body = body[n:]
        elif label.startswith(b'/'):
            index = int(label[1:])
            end = strings.find(b'\n', index)
            check(0 <= index < end, 'invalid archive string table')
            label = strings[index:end]
        if not label.startswith(b'__.SYMDEF'):
            rows.setdefault(name(label.rstrip(b'/')), []).append(sha(body))
    check(cursor == len(buf), 'archive alignment')
    return rows


def sections(buf):
    """File-backed ELF64 and Mach-O sections, plus linker metadata. Require ARM64."""
    read = lambda fmt, pos: struct.unpack_from('<' + fmt, buf, pos)
    result = {}

    def add(label, start, size):
        result.setdefault(name(label), []).append(sha(part(buf, start, size)))

    if bytes(buf[:6]) == b'\x7fELF\x02\x01':
        check(read('H', 18)[0] == 183, 'expected ELF AArch64')
        table = read('Q', 40)[0]
        step, count, index = read('HHH', 58)
        check(step == 64 and 0 < index < count, 'invalid ELF table')
        names = bytes(part(buf, *read('QQ', table + index * step + 24)))
        for i in range(1, count):
            p = table + i * step
            key, kind = read('II', p)
            if kind != 8:  # SHT_NOBITS
                end = names.find(b'\0', key)
                check(key < end, 'bad ELF name')
                add(names[key:end], *read('QQ', p + 24))
        check('.text' in result, 'missing ELF text')
    else:
        check(read('II', 0) == (0xfeedfacf, 0x100000c), 'expected Mach-O arm64')
        count, size = read('II', 16)
        p = 32
        add(b'load_commands', p, size)
        for _ in range(count):
            kind, length = read('II', p)
            check(8 <= length <= 32 + size - p, 'invalid Mach-O command')
            if kind == 0x19:  # LC_SEGMENT_64
                n = read('I', p + 64)[0]
                check(length == 72 + 80 * n, 'invalid segment')
                for i in range(n):
                    off = p + 72 + i * 80
                    sec, seg, _, length64, pos = read('16s16sQQI', off)
                    if read('I', off + 64)[0] & 255 not in (1, 12, 18):  # zero-fill
                        add(seg.rstrip(b'\0') + b'/' + sec.rstrip(b'\0'), pos, length64)
                if read('16s', p + 8)[0].rstrip(b'\0') == b'__LINKEDIT':
                    add(b'__LINKEDIT', *read('QQ', p + 40))
            elif kind == 0x1b:
                add(b'LC_UUID', p + 8, 16)
            elif kind == 0x1d:
                add(b'LC_CODE_SIGNATURE', *read('II', p + 8))
            p += length
        check(p == 32 + size and '__TEXT/__text' in result, 'invalid Mach-O text')
    return result


def inventory(root):
    check(root.is_dir() and not root.is_symlink(), 'invalid release directory')
    rows = {}
    for path in root.rglob('*'):
        key = path.relative_to(root)
        if key.as_posix() != 'citrate' and (key.parts[0] not in ('build', 'deps')
                or path.suffix not in ('.o', '.a', '.rlib', '.rmeta', '.dylib', '.so', '.rs', '.h')):
            continue
        if path.is_symlink() or not path.is_file():
            continue
        stat = path.stat()
        row = {'mtime': stat.st_mtime_ns, 'bytes': stat.st_size}
        with path.open('rb') as f:
            if stat.st_size:
                with mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as data:
                    row['sha'] = sha(data)
                    if path.suffix in ('.rlib', '.a') and data[:8] == b'!<arch>\n':
                        row['parts'] = members(memoryview(data))
                    if key.as_posix() == 'citrate':
                        row['parts'] = sections(memoryview(data))
            else:
                row['sha'] = sha(b'')
        rows[name(os.fsencode(key))] = row
    check('parts' in rows.get('citrate', {}) and any(k.endswith('.rlib') for k in rows),
          'incomplete release inventory')
    return rows


def changes(a, b):
    return sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))


def compare(a, b):
    def entry(k):
        before, after = a.get(k, {}), b.get(k, {})
        delta = changes(before.get('parts', {}), after.get('parts', {}))
        return {'file': k, 'before': before.get('sha'), 'after': after.get('sha'),
                'changed_members': len(delta), 'examples': delta[:4]}

    def digest_map(items):
        return {k: row['sha'] for k, row in items.items() if k != 'citrate'}

    left, right = digest_map(a), digest_map(b)
    delta = changes(left, right)
    # Completion order is a lead, not a dependency graph. Never compare mtimes.
    common = sorted((k for k in delta if k in a and k in b), key=lambda k: (a[k]['mtime'], k))
    return {'node': entry('citrate'), 'sections': changes(a['citrate']['parts'], b['citrate']['parts'])[:40],
            'intermediates': [len(left), len(right)], 'different': len(common),
            'first_by_finish_time': [entry(k) for k in common[:6]],
            'removed': sorted(left.keys() - right.keys())[:5], 'added': sorted(right.keys() - left.keys())[:5]}


def run(*args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def main():
    target = os.environ['TARGET']
    check(target in ('aarch64-apple-darwin', 'aarch64-unknown-linux-gnu'), 'invalid target')
    compiler = run('rustc', '-vV').splitlines()
    check('host: ' + target in compiler and 'release: ' + PIN in compiler, 'compiler or host mismatch')
    checkout = Path('../citrate-chain')
    subprocess.run(['git', 'clone', '--quiet', '--no-checkout',
                    'https://github.com/CitrateNetwork/citrate-chain.git', checkout], check=True)
    default = run('git', 'symbolic-ref', 'refs/remotes/origin/HEAD', cwd=checkout)
    run('git', 'merge-base', '--is-ancestor', REV, default, cwd=checkout)
    run('git', 'checkout', '--quiet', '--detach', REV, cwd=checkout)
    check(run('git', 'rev-parse', 'HEAD^{tree}', cwd=checkout) == TREE, 'chain tree mismatch')
    lock = sha((checkout / 'Cargo.lock').read_bytes())
    check(lock == '1047c1477046961cea8373fd980bc76186bee7febbf8b16b4b304c32072a62de', 'unexpected lockfile')
    print(f'{target} chain={REV} cargo_lock={lock}', flush=True)
    run('cargo', 'fetch', '--quiet', '--locked', '--target', target, cwd=checkout)
    os.environ['COMPONENT'] = NODE
    os.environ['CARGO_NET_OFFLINE'] = 'true'
    manifest = Path('release/components.json')
    doc = json.loads(manifest.read_text())
    component = next(c for c in doc['components'] if c['id'] == NODE)
    check(component['build']['reproducible'] and not component['build']['strip']
          and not component['source'].get('target_revs'), 'unexpected component configuration')
    component['source']['rev'] = REV
    # Diagnostic override only in the runner copy. Leave all other components untouched.
    component['build']['toolchain'] = PIN
    manifest.write_text(json.dumps(doc, indent=2) + '\n')
    root = Path(os.environ['RUNNER_TEMP']) / 'cb'
    root.mkdir(mode=0o700)  # Refuse any pre-existing work area.
    os.environ['CITRATE_COMPONENT_BUILD_ROOT'] = str(root)
    work = root / (NODE + '-' + REV[:12])
    results = []
    for n in (1, 2):
        check(not work.exists() and not work.is_symlink(), 'dirty build root')
        print(f'Clean offline build {n}/2', flush=True)
        log = subprocess.run(['scripts/build-component.sh', NODE, '--checkout', checkout,
                              '--target', target, '--print-digest'], text=True, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, errors='replace')
        if log.returncode:
            crates = re.findall(r"could not compile `([A-Za-z0-9_-]+)`", log.stdout)
            stage = 'cargo' if '▶ cargo' in log.stdout else 'preflight'
            raise RuntimeError(f'build {n} failed in {stage}, exit {log.returncode}, crates={crates[:4]}')
        lines = log.stdout.splitlines()
        check('toolchain : ' + PIN in lines and any('built without --target' in x for x in lines),
              'unexpected build environment')
        staged = work / 'out' / ('citrate-' + target)
        check(not staged.is_symlink() and staged.is_file(), 'missing staged node')
        row = inventory(work / 'target/release')
        digest = row['citrate']['sha']
        check(lines[-1].split(maxsplit=3) == [NODE, target, digest, str(staged)]
              and sha(staged.read_bytes()) == digest, 'unverified staged bytes')
        check(sha((work / 'src/Cargo.lock').read_bytes()) == lock
              and not run('git', 'status', '--porcelain', cwd=work / 'src'), 'source drift')
        print(f'Build {n} sha256={digest} inventory={len(row)}', flush=True)
        results.append(row)
        if n == 1:
            shutil.rmtree(work)  # Only this job's disposable source, target and stage.
    report = compare(*results)
    print(json.dumps(report, indent=2), flush=True)
    if report['node']['before'] != report['node']['after']:
        sys.exit('ARM node byte mismatch. Diagnostic only. No pin or artifact issued.')
    print('Matched in this pair only. No pin or artifact issued.')


if __name__ == '__main__':
    main()
