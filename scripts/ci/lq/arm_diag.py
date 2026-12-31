"""One-shot native comparison. Only relative artifact names and digests leave the runner."""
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


def sections(buf, target='aarch64-unknown-linux-gnu'):
    """File-backed ELF64 and Mach-O sections, plus linker metadata. Require ARM64."""
    read = lambda fmt, pos: struct.unpack_from('<' + fmt, buf, pos)
    result = {}

    def add(label, start, size):
        result.setdefault(name(label), []).append(sha(part(buf, start, size)))

    if bytes(buf[:6]) == b'\x7fELF\x02\x01':
        expected = {'x86_64-unknown-linux-gnu': 62, 'aarch64-unknown-linux-gnu': 183}
        check(read('H', 18)[0] == expected.get(target), 'unexpected ELF machine')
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
                        row['parts'] = sections(memoryview(data), os.environ.get('TARGET', 'aarch64-unknown-linux-gnu'))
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


def trace(root, marker):
    """Count native compilation path leakage. Never print binary contents."""
    src = root / 'citrate'
    raw = src.read_bytes()
    checks = {'node_root_references':raw.count(marker),
              'node_cb_references':raw.count(marker+b'/cb'),
              'node_remap_cflag':raw.count(b'-ffile-prefix-map='),
              'node_rustflags':raw.count(b'--remap-path-prefix='),
              'node_bytes':len(raw)}
    hits=[]
    flags = b'-ffile-prefix-map=' + marker
    checks['node_cflag_with_root']=raw.count(flags)
    checks['node_compiler_labels']=raw.count(b'compiler: ')
    checks['build_info_headers']=[]
    checks['cflag_objects']=[]
    for p in root.rglob('*'):
        key=p.relative_to(root)
        if key.parts[0] not in ('build','deps') or p.suffix not in ('.o','.rs','.h','.a','.rlib','.so','.rmeta'):
            continue
        if p.is_symlink() or not p.is_file() or not p.stat().st_size:
            continue
        with p.open('rb') as file:
            with mmap.mmap(file.fileno(),0,access=mmap.ACCESS_READ) as b:
                if p.name=='buildinf.h' and len(checks['build_info_headers'])<8:
                    checks['build_info_headers'].append(sha(b))
                if b.find(flags)>=0 and len(checks['cflag_objects'])<12:
                    checks['cflag_objects'].append(name(os.fsencode(key)))
                if b.find(marker)<0:
                    continue
                hits.append(name(os.fsencode(key)))
    checks['files_with_build_root']=len(hits)
    checks['examples']=sorted(hits)[:12]
    return checks


def linked_names(node):
    hits=[]
    for p in node.parent.rglob('citrate*'):
        if p != node and p.is_file() and not p.is_symlink() and p.samefile(node):
            hits.append(name(os.fsencode(p.name)))
    return sorted(hits)


def identities(releases):
    import mac_identity
    nodes = [root/'citrate' for root in releases]
    result = mac_identity.compare(*(n.read_bytes() for n in nodes))
    result['linked_names'] = [linked_names(n) for n in nodes]
    identifiers = []
    for n in nodes:
        r=subprocess.run(['codesign','-dvv',n],capture_output=True,check=True)
        entries=[b for b in r.stderr.splitlines() if b.startswith(b'Identifier=')]
        check(len(entries)==1, 'missing identifier')
        identifiers.append(sha(entries[0]))
    result['identifier_equal'] = identifiers[0]==identifiers[1]
    print(json.dumps(dict(link_identity=result)),flush=True)
    for n in nodes:
        subprocess.run(['codesign','--verify','--strict',n],check=True)
    print('Both linker signatures verified',flush=True)


def main():
    dirs = [Path(sys.argv[1]),Path(sys.argv[2])]
    bases = [d/'cb'/('citrate-node-'+REV[:12]) for d in dirs]
    releases = [b/'target/release' for b in bases]
    leaked = []
    for folder,release in zip(dirs,releases):
        check(folder.resolve()==folder and folder.parent==Path(os.environ['RUNNER_TEMP']), 'unexpected location')
        check(release.resolve()==release and release.is_dir(), 'bad release location')
        info = trace(release,os.fsencode(folder))
        print(json.dumps(info,sort_keys=True),flush=True)
        leaked.append(info['node_root_references'])
    results=[inventory(d) for d in releases]
    result=compare(*results)
    print(json.dumps(result,indent=2),flush=True)
    # Pair components built with different Cargo suffixes by stem, no content changes.
    def by_name(rows):
        grouped={}
        for key,row in rows.items():
            stem=re.sub(r'-[0-9a-f]{16}(?=[./])','-HASH',key)
            grouped.setdefault(stem,[]).append(row['sha'])
        return {k:sorted(v) for k,v in grouped.items() if k!='citrate'}
    x,y=map(by_name,results)
    delta=changes(x,y)
    print(json.dumps({'inventory_stems_with_digest_delta':len(delta),'sample':delta[:16]}),flush=True)
    identities(releases)
    if result['node']['before']!=result['node']['after']:
        sys.exit('Distinct builds. Diagnostic only.')
    check(leaked == [0, 0], 'build folder in node')


if __name__=='__main__': main()
