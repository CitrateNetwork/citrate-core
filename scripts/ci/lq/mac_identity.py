"""Observe the final node link before rustc resumes. Retain native identities unchanged."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess as sp
import sys


def check(ok, message):
    if not ok:
        raise ValueError(message)


def identity(buf):
    magic, cpu = struct.unpack_from('<II', buf)
    check((magic, cpu) == (0xfeedfacf, 0x100000c), 'expected native Mac ARM')
    count, size = struct.unpack_from('<II', buf, 16)
    end = 32 + size
    at = 32
    uid = sig = None
    for _ in range(count):
        kind, length = struct.unpack_from('<II', buf, at)
        check(8 <= length <= end-at <= len(buf)-at, 'bad command bounds')
        if kind == 0x1b:
            check(uid is None and length == 24, 'bad UUID')
            uid = at+8, at+24
        if kind == 0x1d:
            start, n = struct.unpack_from('<II', buf, at+8)
            check(sig is None and length == 16 and end <= start < start+n <= len(buf), 'bad signature')
            sig = start, start+n
        at += length
    check(at == end and uid and sig and any(buf[slice(*uid)]), 'missing metadata')
    return uid, sig


def compare(a, b):
    ia, ib = identity(a), identity(b)
    changed = None
    if len(a) == len(b) and ia == ib:
        changed = sum(x != y and all(i < p or i >= q for p,q in ia)
                      for i, (x,y) in enumerate(zip(a,b)))
    return dict(equal=a == b, uuid_equal=a[slice(*ia[0])] == b[slice(*ib[0])],
                bytes_different_elsewhere=changed, hashes=[hashlib.sha256(x).hexdigest() for x in (a,b)])


def controls():
    hdr = struct.pack('<8I', 0xfeedfacf, 0x100000c, 0, 2, 2, 40, 0, 0)
    a = hdr+struct.pack('<II16s4I', 0x1b, 24, b'a'*16, 0x1d, 16, 80, 2)+b'code____zz'
    check(compare(a,a)['equal'], 'identical fixture')
    b = a.replace(b'a'*16,b'b'*16)[:-2]+b'yy'
    check(not compare(a,b)['uuid_equal'] and compare(a,b)['bytes_different_elsewhere']==0,'identity only')
    check(compare(a,b.replace(b'code',b'cOde'))['bytes_different_elsewhere']==1,'text changed')
    for bad in (a[:-1],a.replace(b'a'*16,bytes(16))):
        try:
            identity(bad)
        except ValueError:
            continue
        raise ValueError('accepted invalid fixture')


def debug_map(buf, root):
    """Read only symbol statistics. No names, raw paths or symbol values in results."""
    uid, sig = identity(buf)
    count, size = struct.unpack_from('<II', buf, 16)
    pos, table = 32, None
    for _ in range(count):
        cmd, n = struct.unpack_from('<II', buf, pos)
        if cmd == 2:  # LC_SYMTAB
            check(n == 24 and table is None, 'unexpected symbol table')
            table = struct.unpack_from('<4I', buf, pos + 8)
        pos += n
    check(table is not None, 'missing symbol table')
    symbols, entries, strings, length = table
    check(32 + size <= symbols <= symbols + 16 * entries <= strings
          and strings + length <= sig[0], 'bad symbol bounds')
    prefix = os.fsencode(root) + b'/'
    stats = dict(oso=0, source=0, oso_bytes=0, oso_under_root=0,
                 signature_offset=sig[0], uuid=buf[slice(*uid)].hex(), size=len(buf))
    # SDK mach-o/stab.h N_SO and N_OSO. The 64-bit nlist is 16 bytes.
    for off in range(symbols, symbols + 16 * entries, 16):
        index, kind = struct.unpack_from('<IB', buf, off)
        if kind == 0x64:
            stats['source'] += 1
        if kind != 0x66:
            continue
        check(index < length, 'bad OSO index')
        end = buf.find(b'\0', strings + index, strings + length)
        check(end >= 0, 'bad OSO string')
        stats['oso'] += 1
        stats['oso_bytes'] += end - strings - index
        stats['oso_under_root'] += buf.startswith(prefix, strings + index, end)
    return stats


def node_output(args, target, binary=None):
    """Ignore host tools, build scripts, linker probes and proc-macro libraries."""
    if binary and binary != 'citrate':
        return None
    if '-o' not in args:
        return None
    i = args.index('-o') + 1
    check(i < len(args), 'missing linker output')
    dest = Path(args[i])
    if not re.fullmatch(r'citrate(?:-[0-9a-f]{16})?', dest.name):
        return None
    check(args.count('-o') == 1 and not any(x.startswith('@') for x in args),
          'ambiguous linker arguments')
    check(not any('-oso_prefix' in x for x in args), 'unexpected existing prefix')
    check(dest.is_absolute() and dest.resolve() == dest and target in dest.parents,
          'unexpected linker output location')
    return i


def candidate(args, index, root, cwd, stats):
    # Both paths run exactly one extra link, never a retry chosen by digest.
    if stats['oso_under_root']:
        return 'oso-prefix', args + ['-Xlinker', '-oso_prefix', '-Xlinker', str(root) + '/']
    # Without an OSO naming the root, change only the spelling of the same -o destination.
    check(cwd == root or root in cwd.parents, 'link cwd outside root')
    out = Path(args[index])
    rel = os.path.relpath(out, cwd)
    check((cwd / rel).resolve() == out and Path(rel).name == out.name, 'relative output drift')
    changed = args.copy()
    changed[index] = rel
    return 'relative-output', changed


def verify(path):
    sp.run(['codesign', '--verify', '--strict', path], capture_output=True, check=True)
    info = sp.run(['codesign', '-dvv', path], capture_output=True, check=True)
    ids = [line for line in info.stderr.splitlines() if line.startswith(b'Identifier=')]
    check(len(ids) == 1 and len(ids[0]) > len('Identifier='), 'missing native identifier')
    return hashlib.sha256(ids[0]).hexdigest()


def link(args):
    cc = os.environ['CITRATE_NATIVE_CC']
    root = Path(os.environ['CITRATE_MAP_WP'])
    target = root / 'target' / 'release'
    index = node_output(args, target, os.environ.get('CARGO_BIN_NAME'))
    if index is None:
        os.execv(cc, [cc, *args])
    check(sys.platform == 'darwin' and root.name == 'citrate-node-9a95422aded9'
          and root.parent.name == 'cb' and root.parents[2] == Path(os.environ['RUNNER_TEMP'])
          and root.resolve() == root and target.resolve() == target, 'not an isolated node link')
    out = Path(args[index])
    check(not out.exists() and not out.is_symlink(), 'unexpected existing output')
    evidence = root / 'link-probe'
    evidence.mkdir(mode=0o700)  # Also rejects a second invocation for this build.
    control = evidence / 'control' / out.name
    control.parent.mkdir()
    # Use the exact original linker destination and basename for the control.
    sp.run([cc, *args], check=True)
    check(out.is_file() and not out.is_symlink(), 'missing control')
    verify(out)
    mode, alternate = candidate(args, index, root, Path.cwd(), debug_map(out.read_bytes(), root))
    out.rename(control)
    sp.run([cc, *alternate], check=True)
    check(out.is_file() and not out.is_symlink(), 'missing candidate')
    verify(out)
    # An immutable snapshot of the compiler's input for comparison after Cargo returns.
    snapshot = evidence / mode / out.name
    snapshot.parent.mkdir()
    shutil.copyfile(out, snapshot)


def evidence(root):
    base = root / 'link-probe'
    modes = [m for m in ('oso-prefix', 'relative-output') if (base / m).is_dir()]
    check(len(modes) == 1, 'missing or ambiguous node linker observation')
    mode = modes[0]
    files = list((base / 'control').iterdir())
    check(len(files) == 1, 'ambiguous linker control')
    control = files[0]
    check(re.fullmatch(r'citrate(?:-[0-9a-f]{16})?', control.name), 'unexpected basename')
    trial = base / mode / control.name
    for item in (control, trial):
        check(item.resolve() == item and item.is_file(), 'invalid linker snapshot')
    return mode, control, trial


def check_pair(a, b):
    check(a[0] == b[0], 'candidate modes differ')
    check(a[1].name == b[1].name, 'linker output basenames differ')


def report(roots, nodes):
    observations = [evidence(root) for root in roots]
    print(json.dumps({'candidate_modes': [x[0] for x in observations],
                      'basename_sha256': [hashlib.sha256(os.fsencode(x[1].name)).hexdigest()
                                          for x in observations]}), flush=True)
    check_pair(*observations)
    ids = set()
    for i, stage in ((1, 'control'), (2, 'candidate'), (None, 'final')):
        paths = nodes if i is None else [x[i] for x in observations]
        ids.update(verify(p) for p in paths)
        a, b = (p.read_bytes() for p in paths)
        result = compare(a, b)
        result['metadata'] = [debug_map(buf, root) for buf, root in zip((a, b), roots)]
        print(json.dumps({stage: result}), flush=True)
        if stage == 'candidate':
            candidate_uuids = [r['uuid'] for r in result['metadata']]
            candidate_hits = [r['oso_under_root'] for r in result['metadata']]
    check(len(ids) == 1, 'native identifiers disagree')
    check(candidate_uuids == [r['uuid'] for r in result['metadata']], 'post-link UUID changed')
    check(candidate_hits == [0, 0], 'candidate kept a root in OSO records')
    check(result['equal'], 'final executable mismatch')


if __name__ == '__main__':
    if sys.argv[1:] == ['--controls']:
        controls()
    elif sys.argv[1:2] == ['--link']:
        link(sys.argv[2:])
    else:
        raise ValueError('expected --controls or --link')
