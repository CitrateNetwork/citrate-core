"""Small format fixtures only. No network or build."""
from pathlib import Path
import struct
import tempfile
import unittest

import arm_diag as diag
import mac_identity as mac


def elf(code):
    data = bytearray(272)
    data[:6] = b'\x7fELF\x02\x01'
    struct.pack_into('<H', data, 18, 183)
    struct.pack_into('<Q', data, 40, 64)
    struct.pack_into('<HHH', data, 58, 64, 3, 2)
    struct.pack_into('<II16xQQ', data, 128, 1, 1, 256, 1)
    struct.pack_into('<II16xQQ', data, 192, 7, 3, 257, 14)
    data[256] = code
    data[257:271] = b'\0.text\0.names\0'
    return data


def macho(code, uuid):
    data = bytearray(209)
    struct.pack_into('<II8xII', data, 0, 0xfeedfacf, 0x100000c, 2, 176)
    struct.pack_into('<II16s40xI', data, 32, 0x19, 152, b'__TEXT', 1)
    struct.pack_into('<16s16sQQI', data, 104, b'__text', b'__TEXT', 0, 1, 208)
    struct.pack_into('<II16s', data, 184, 0x1b, 24, uuid)
    data[208] = code
    return data


def ar(label, body):
    return label.ljust(16) + b' ' * 32 + str(len(body)).encode().ljust(10) + b'`\n' + body + b'\n' * (len(body) % 2)


class Formats(unittest.TestCase):
    def test_elf_code(self):
        self.assertEqual(diag.changes(diag.sections(elf(3)), diag.sections(elf(4))), ['.text'])

    def test_mach_uuid_only(self):
        a, b = diag.sections(macho(4, b'a')), diag.sections(macho(4, b'b'))
        self.assertEqual(diag.changes(a, b), ['LC_UUID', 'load_commands'])

    def test_mach_code(self):
        a, b = diag.sections(macho(3, b'a')), diag.sections(macho(4, b'a'))
        self.assertEqual(diag.changes(a, b), ['__TEXT/__text'])

    def test_gnu_and_bsd_members(self):
        a = b'!<arch>\n' + ar(b'//', b'x.rcgu.o/\n') + ar(b'/0', b'abc')
        b = b'!<arch>\n' + ar(b'#1/12', b'x.rcgu.o\0\0\0\0abc')
        self.assertEqual(diag.members(memoryview(a)), {'x.rcgu.o': [diag.sha(b'abc')]})
        self.assertEqual(diag.members(memoryview(a)), diag.members(memoryview(b)))

    def test_target(self):
        raw = bytearray(elf(1))
        with self.assertRaises(ValueError):
            diag.sections(raw, 'x86_64-unknown-linux-gnu')
        struct.pack_into('<H', raw, 18, 62)
        self.assertIn('.text', diag.sections(raw, 'x86_64-unknown-linux-gnu'))
        with self.assertRaises(ValueError):
            diag.sections(raw, 'aarch64-unknown-linux-gnu')

    def test_bounds_and_names(self):
        with self.assertRaises(ValueError):
            diag.members(b'!<arch>\n' + ar(b'a', b'abc')[:-3])
        with self.assertRaises(ValueError):
            diag.sections(macho(1, b'')[:-1])
        with self.assertRaises(ValueError):
            diag.sections(elf(1)[:-3])
        self.assertTrue(diag.name(b'../secret').startswith('opaque-'))
        self.assertTrue(diag.name(b'\n::error::').startswith('opaque-'))

    def test_path_counts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'citrate').write_bytes(b'/private-root/cb marker /private-root')
            (root / 'deps').mkdir()
            (root / 'deps/a.o').write_bytes(b'-ffile-prefix-map=/private-root')
            r = diag.trace(root,b'/private-root')
            self.assertEqual((r['node_root_references'],r['node_cb_references']), (2,1))
            self.assertEqual(r['examples'], ['deps/a.o'])

    def test_inventory(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'citrate').write_bytes(elf(1))
            with self.assertRaises(ValueError):
                diag.inventory(root)
            deps = root / 'deps'
            deps.mkdir()
            (deps / 'x.rlib').write_bytes(b'!<arch>\n' + ar(b'a.o/', b'one'))
            (deps / 'link.o').symlink_to(root / 'citrate')
            (deps / 'old.o').write_bytes(b'old')
            a = diag.inventory(root)
            self.assertNotIn('deps/link.o', a)
            self.assertFalse(diag.compare(a, a)['different'])
            (deps / 'old.o').rename(deps / 'new.o')
            (deps / 'x.rlib').write_bytes(b'!<arch>\n' + ar(b'a.o/', b'two'))
            (root / 'citrate').write_bytes(elf(2))
            delta = diag.compare(a, diag.inventory(root))
            self.assertEqual(delta['removed'], ['deps/old.o'])
            self.assertEqual(delta['added'], ['deps/new.o'])
            self.assertEqual(delta['first_by_finish_time'][0]['examples'], ['a.o'])
            self.assertEqual(delta['sections'], ['.text'])


def symbol_fixture(records):
    header = struct.pack('<8I', 0xfeedfacf, 0x100000c, 0, 2, 3, 64, 0, 0)
    strings, table = bytearray(b'\0'), bytearray()
    for kind, name in records:
        table += struct.pack('<IBBHQ', len(strings), kind, 0, 1, 0)
        strings.extend(name + b'\0')
    string_start = 96 + len(table)
    signature_start = string_start + len(strings)
    commands = struct.pack('<II16s4I', 0x1b, 24, b'x'*16, 0x1d, 16, signature_start, 2)
    commands += struct.pack('<6I', 2, 24, 96, len(records), string_start, len(strings))
    return bytearray(header + commands + table + strings + b'xx')


class MacProbe(unittest.TestCase):
    def test_debug_map(self):
        buf = symbol_fixture([(0x64, b'file.c'), (0x66, b'/w/a.o'), (0x66, b'/ww/b.o')])
        stats = mac.debug_map(buf, Path('/w'))
        self.assertEqual([stats[k] for k in ('source', 'oso', 'oso_under_root', 'oso_bytes')],
                         [1, 2, 1, 13])
        self.assertNotIn('/w', str(stats))
        self.assertEqual(mac.debug_map(symbol_fixture([]), Path('/w'))['oso'], 0)

    def test_bad_debug_map(self):
        for pos, val in ((84, 99999), (92, 99999), (96, 99999)):
            buf = symbol_fixture([(0x66, b'/w/secret.o')])
            struct.pack_into('<I', buf, pos, val)
            with self.assertRaises(ValueError):
                mac.debug_map(buf, Path('/w'))
        buf = symbol_fixture([(0x66, b'/w/secret.o')])
        buf[-3] = 1
        with self.assertRaises(ValueError):
            mac.debug_map(buf, Path('/w'))

    def test_link_selection(self):
        target = Path(__file__).resolve().parent / 'target/release'
        args = ['a.o', '-o', str(target / 'deps/citrate-f00123456789abcd')]
        self.assertEqual(mac.node_output(args, target, 'citrate'), 2)
        self.assertEqual(mac.node_output(['-o', str(target / 'citrate')], target), 1)
        self.assertIsNone(mac.node_output(args, target, 'other'))
        self.assertIsNone(mac.node_output(['-v'], target))
        for n in ('build-script-build', 'libcitrate.dylib', 'citrate-agent'):
            self.assertIsNone(mac.node_output(['-o', str(target / n)], target))
        for invalid in (args + ['-o', 'x'], ['@args'] + args, ['-o', 'citrate'],
                        ['-o', str(target.parent / 'citrate')], args + ['-Wl,-oso_prefix,x']):
            with self.assertRaises(ValueError):
                mac.node_output(invalid, target)

    def test_one_factor_per_mode(self):
        root = Path(__file__).resolve().parent
        dest = root / 'target/release/citrate'
        args = ['object.o', '-o', str(dest), '-Lfoo']
        mode, candidate = mac.candidate(args, 2, root, root, {'oso_under_root': 1})
        self.assertEqual(mode, 'oso-prefix')
        self.assertEqual(candidate, args + ['-Xlinker', '-oso_prefix', '-Xlinker', str(root) + '/'])
        mode, candidate = mac.candidate(args, 2, root, root, {'oso_under_root': 0})
        self.assertEqual(mode, 'relative-output')
        self.assertEqual(candidate, ['object.o', '-o', 'target/release/citrate', '-Lfoo'])
        self.assertEqual(args[2], str(dest))
        with self.assertRaises(ValueError):
            mac.candidate(args, 2, root, root.parent, {'oso_under_root': 0})

    def test_modes_and_basenames_must_agree(self):
        first = ('oso-prefix', Path('one/citrate'))
        mac.check_pair(first, ('oso-prefix', Path('two/citrate')))
        for other in [('relative-output', Path('two/citrate')), ('oso-prefix', Path('two/other'))]:
            with self.assertRaises(ValueError):
                mac.check_pair(first, other)


if __name__ == '__main__':
    unittest.main()
