"""Synthetic linker controls. Keep all identity fields and compare original files."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess as sp
import sys
import tempfile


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


def probe(home):
    source = home/'main.c'
    source.write_text("int main(void) { return 0; }\n")
    obj = home/'main.o'
    sp.run(['xcrun','clang','-arch','arm64','-g0','-c',source,'-o',obj], check=True)
    rs = home/'tiny.rs'
    rs.write_text('fn main() { println!("native control"); }\n')
    other = home/'other.rs'
    other.write_text('fn main() { println!("changed control"); }\n')
    roots = home/'a',home/'longer-root'
    for root in roots:
        (root/'out').mkdir(parents=True)

    def link(lang, root, relative, options, *, alternate=False, filename='probe'):
        out = root/'out'/filename
        spelling = out.relative_to(root) if relative else out
        if out.exists():
            out.unlink()  # Only a previous tiny binary in this private temporary directory.
        if lang=='c':
            cmd = ['xcrun','clang','-arch','arm64',obj,*options,'-o',spelling]
        else:
            cmd = ['rustc',other if alternate else rs,'--crate-name','probe','-O',
                   '-Cmetadata=macprobe',f'--remap-path-prefix={root}=/build',
                   *['-Clink-arg='+x for x in options],'-o',spelling]
        sp.run(cmd,cwd=root,check=True)
        sp.run(['codesign','--verify','--strict',out],check=True)
        return out.read_bytes()

    for lang in ('c','rust'):
        for mode, opts in [('default',[]),('reproducible',['-Wl,-reproducible'])]:
            for relative in (False, True):
                pair = [link(lang,d,relative,opts) for d in roots]
                result = compare(*pair)
                if lang=='rust':
                    different = link(lang,roots[0],relative,opts,alternate=True)
                    check(not compare(pair[0],different)['uuid_equal'],'source control did not change UUID')
                print(json.dumps(dict(language=lang, mode=mode, relative=relative, **result)),flush=True)
        x = link(lang,roots[0],False,[])
        y = link(lang,roots[0],False,[],filename='different-name')
        print(json.dumps(dict(language=lang,mode='name-only',**compare(x,y))),flush=True)


if __name__=='__main__':
    controls()
    if sys.argv[1:]==['--probe']:
        check(sys.platform=='darwin','Mac-only')
        with tempfile.TemporaryDirectory(dir=os.environ['RUNNER_TEMP']) as scratch:
            probe(Path(scratch).resolve())
    else:
        check(sys.argv[1:]==['--controls'],'expected --probe or --controls')
