#!/usr/bin/env python3
# created: 2026-11-28 | branch: feat/v60-lq-wp06-source-fingerprint
# author: Larry Klosowski + Claude Opus 5.5 (LQ-WP06)
# status: active
"""Source fingerprint of a citrate-chain rev: is this rev the same consensus source as another?

LQ-WP06 (planset 2026-11-07-v060, lanes/LQ_NON_REGRESSION_GUARD.md). The node's own fingerprint
(`citrate consensus --json`) hashes git_sha, so two revs with identical source report different
values. This one hashes only the source, read from git objects (no checkout, no build):

  rules_fp = sha256 of
      "citrate-rules-src-v1\\n"
      + "<mode> <blob> <path>\\n" for every file under class A, sorted by path bytes
      + "toolchain=<rust-toolchain.toml channel>\\n"
      + "lock=<lock_fp>\\n"
  node_fp  = the same over class A plus class B, with the tag "citrate-node-src-v1"
  lock_fp  = sha256 of one line per Cargo.lock package reachable from citrate-node, sorted:
      "<name> <version> <source|path> <checksum|-> deps=<sorted dependency strings, comma-joined>\\n"

Classes A (rules) and B (node integrity) are read from release/chain-touch.json (LQ-WP04), the one
source of truth; a file in both is class A. A file in neither, under the directory of a path package
in the node's Cargo.lock closure (a workspace crate a class A crate links, such as
crates/citrate-commd-verify for the execution precompile), is promoted to class A and listed in
`promoted`: code the node links is never outside both fingerprints. A file class A code reads at
compile time (include macros, #[path] and cfg_attr paths, `mod x;`, a symlink; not inside
#[cfg(test)] items) is hashed as class A too and listed in `included`; one outside the checkout,
missing, in a submodule, or named by anything but a literal fails (exit 1). Cargo.lock is the one class A file not hashed by blob:
it is represented by lock_fp, so a lockfile move outside the node's dependency closure (a tool or
a test-only crate) is not a consensus change, and one inside it is. Paths are git's bytes, mode is
git's octal mode (a chmod +x moves the value), and submodule entries hash their commit id.

For the vendored field graph in #1695, provenance is checked separately
before computing those digests. A change to any bound manifest, lockfile,
toolchain, vendor, wrapper or Cargo configuration requires review even
when the reachability calculation would exclude it.

git_sha is not an input, so identical trees give identical values. Compiled-in inputs that the
source alone does not fix (build flags, env-set activation heights) are still checked by
scripts/ci/consensus-fingerprint.py's recompute of the binary's own report.

Usage:
  python3 -I scripts/ci/lq/consensus-source-fingerprint.py --chain <dir> --rev <sha> [--json]
      prints {rev, tree, rules_fp, node_fp, toolchain, lock_fp, files}
  ... --base <sha> [--require rules|node]
      also prints the base's values and the changed paths by class; with --require, exit 1 when
      that fingerprint differs from the base's
  python3 -I scripts/ci/lq/consensus-source-fingerprint.py --self-test

Exit: 0 ok, 1 fingerprint differs (--require) or the source cannot be fingerprinted (no Cargo.lock,
no citrate-node package, an ambiguous lock dependency, an unreadable rust-toolchain.toml), 2 usage,
3 a rev the checkout does not have (the only code a caller may read as "not here, skip").
The chain checkout is only read (rev-parse, ls-tree, show), never checked out or built.
"""
import argparse
import contextlib
import hashlib
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_MAP = os.path.join(HERE, "..", "..", "..", "release", "chain-touch.json")
NODE_PACKAGE = "citrate-node"
LOCK = b"Cargo.lock"
TOOLCHAIN = b"rust-toolchain.toml"


class Fail(Exception):
    def __init__(self, msg, code=1):
        super().__init__(msg)
        self.code = code


def glob_re(glob):
    """release/chain-touch.json path syntax, as scripts/ci/lq/chain-touch.mjs matchPath reads it."""
    out, i = "", 0
    while i < len(glob):
        if glob.startswith("**/", i):
            out, i = out + "(?:.*/)?", i + 3
        elif glob.startswith("**", i):
            out, i = out + ".*", i + 2
        else:
            ch = glob[i]
            i += 1
            out += "[^/]*" if ch == "*" else "[^/]" if ch == "?" else re.escape(ch)
    if glob.endswith("/"):
        out += ".*"
    return re.compile(out, re.S)


def matcher(patterns):
    exact, prefix, globs = set(), [], []
    for p in patterns:
        if "*" in p or "?" in p:
            globs.append(glob_re(p))
        elif p.endswith("/"):
            prefix.append(p)
        else:
            exact.add(p)

    def m(path):
        return path in exact or any(path.startswith(p) for p in prefix) or any(g.fullmatch(path) for g in globs)

    return m


def load_classes(map_path):
    with open(map_path, encoding="utf-8") as f:
        doc = json.load(f)
    if doc.get("version") != 1:
        raise Fail(f"{map_path}: chain-touch map version must be 1")
    return matcher(doc["classes"]["A"]["paths"]), matcher(doc["classes"]["B"]["paths"])


def classify(path_bytes, is_a, is_b):
    """Exactly one of 'A', 'B', 'none'; A wins over B."""
    p = path_bytes.decode("utf-8", "surrogateescape")
    return "A" if is_a(p) else "B" if is_b(p) else "none"


def git(chain, *args):
    r = subprocess.run(["git", "--no-replace-objects", "-C", chain, *args], capture_output=True)
    if r.returncode != 0:
        raise Fail(f"git {' '.join(args)}: {r.stderr.decode(errors='replace').strip()}")
    return r.stdout


def resolve(chain, rev):
    # A checkout git cannot read (not a repo, unsafe ownership, broken metadata) is a failure (1),
    # never "rev not here" (3): only a readable repo without the commit may be skipped by a caller.
    g = subprocess.run(["git", "-C", chain, "rev-parse", "--show-toplevel"], capture_output=True)
    if g.returncode != 0:
        raise Fail(f"{chain} is not a readable git checkout: {g.stderr.decode(errors='replace').strip()}")
    # git walks up: a plain (failed or empty) directory inside another repo is not this checkout.
    if os.path.realpath(g.stdout.decode().strip()) != os.path.realpath(chain):
        raise Fail(f"{chain} is not the top of a git checkout (git found {g.stdout.decode().strip()})")
    r = subprocess.run(["git", "--no-replace-objects", "-C", chain, "rev-parse", "--verify", "--quiet", f"{rev}^{{commit}}"], capture_output=True)
    if r.returncode != 0 or not r.stdout.strip():
        raise Fail(f"the checkout {chain} does not have the rev {rev} (git -C {chain} fetch origin)", 3)
    full = r.stdout.decode().strip()
    return full, git(chain, "rev-parse", f"{full}^{{tree}}").decode().strip()


def tree_entries(chain, rev):
    """[(mode, object id, path)] as bytes, every blob and submodule in the rev."""
    out = []
    for rec in git(chain, "ls-tree", "-r", "-z", "--full-tree", rev).split(b"\0"):
        if not rec:
            continue
        meta, path = rec.split(b"\t", 1)
        mode, _kind, oid = meta.split(b" ")
        if b"\n" in path:
            # The pre-image is one "<mode> <oid> <path>\n" line per entry; a newline in a path would
            # make two trees serialize alike. Refuse it (fail closed).
            raise Fail(f"a path with a newline is in the tree ({path!r}); refusing to fingerprint")
        out.append((mode, oid, path))
    return out


def show(chain, rev, path):
    r = subprocess.run(["git", "--no-replace-objects", "-C", chain, "show", f"{rev}:{path}"], capture_output=True)
    return r.stdout if r.returncode == 0 else None


def toolchain_of(raw, present):
    if raw is None and not present:
        return "unpinned"
    if raw is None:
        raise Fail("rust-toolchain.toml is in the tree but cannot be read")
    try:
        return str(tomllib.loads(raw.decode("utf-8"))["toolchain"]["channel"])
    except (KeyError, TypeError, UnicodeDecodeError, tomllib.TOMLDecodeError) as e:
        raise Fail(f"rust-toolchain.toml has no readable toolchain.channel ({e})")


def lock_fp(raw):
    """sha256 over the Cargo.lock packages reachable from citrate-node, one sorted line each."""
    if raw is None:
        raise Fail("no Cargo.lock at this rev")
    try:
        pkgs = tomllib.loads(raw.decode("utf-8")).get("package", [])
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as e:
        raise Fail(f"Cargo.lock does not parse ({e})")
    by_name = {}
    for i, p in enumerate(pkgs):
        by_name.setdefault(p["name"], []).append(i)

    def dep(s):
        m = re.fullmatch(r"(\S+)(?: (\S+))?(?: \((.+)\))?", s)
        if not m:
            raise Fail(f"Cargo.lock dependency '{s}' does not parse")
        name, ver, src = m.groups()
        cand = [i for i in by_name.get(name, []) if (ver is None or pkgs[i]["version"] == ver)
                and (src is None or pkgs[i].get("source") == src)]
        if len(cand) != 1:
            raise Fail(f"Cargo.lock dependency '{s}' resolves to {len(cand)} packages")
        return cand[0]

    roots = by_name.get(NODE_PACKAGE, [])
    if len(roots) != 1:
        raise Fail(f"Cargo.lock has {len(roots)} '{NODE_PACKAGE}' packages, want 1")
    seen, todo = set(), list(roots)
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        todo.extend(dep(d) for d in pkgs[i].get("dependencies", []))
    lines = sorted(
        f"{p['name']} {p['version']} {p.get('source', 'path')} {p.get('checksum', '-')} "
        f"deps={','.join(sorted(p.get('dependencies', [])))}\n"
        for p in (pkgs[i] for i in seen)
    )
    names = {pkgs[i]["name"] for i in seen if "source" not in pkgs[i]}
    return "0x" + hashlib.sha256("".join(lines).encode()).hexdigest(), len(lines), names


def package_dirs(chain, rev, entries):
    """{package name: [directory prefix, ...]} for every Cargo.toml [package] in the tree. A name
    can have several manifests (a standalone or excluded crate); every one is kept, so a
    same-named manifest elsewhere can never hide the linked crate's directory (over-inclusion is
    the safe side)."""
    tomls = [e for e in entries if e[2] == b"Cargo.toml" or e[2].endswith(b"/Cargo.toml")]
    if not tomls:
        return {}
    r = subprocess.run(["git", "--no-replace-objects", "-C", chain, "cat-file", "--batch"], input=b"".join(e[1] + b"\n" for e in tomls), capture_output=True)
    if r.returncode != 0:
        raise Fail(f"git cat-file --batch: {r.stderr.decode(errors='replace').strip()}")
    out, buf = {}, r.stdout
    for _m, _o, path in tomls:
        header, buf = buf.split(b"\n", 1)
        size = int(header.split(b" ")[2])
        body, buf = buf[:size], buf[size + 1:]
        try:
            name = tomllib.loads(body.decode("utf-8")).get("package", {}).get("name")
        except (UnicodeDecodeError, tomllib.TOMLDecodeError):
            name = None
        if isinstance(name, str):
            out.setdefault(name, []).append(path[: -len(b"Cargo.toml")].decode("utf-8", "surrogateescape"))
    return out


# --- what class A code reads at compile time ------------------------------------------------------
# A file that rules code pulls in (include_str!, include_bytes!, include!, a #[path] or cfg_attr path
# module, a plain `mod x;`, a symlink) is part of the rules: it is hashed as class A. One outside the
# checkout, missing, in a submodule, or named by anything but a literal is refused.
IDENT_CH = re.compile(r"\w")  # Unicode identifier characters too
CLOSE = {"(": ")", "[": "]", "{": "}"}
INCLUDE_RE = re.compile(r"(?<![A-Za-z0-9_])(include_str|include_bytes|include)\s*!\s*([(\[{])")
INCLUDE_USE_RE = re.compile(r"(?<![A-Za-z0-9_])use\b[^;]*(?<![A-Za-z0-9_])(include_str|include_bytes|include)(?![A-Za-z0-9_])")
ATTR_RE = re.compile(r"#\s*!?\s*\[")
MOD_DECL_RE = re.compile(r"(?<![A-Za-z0-9_])mod\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)\s*([;{])")
CFG_TEST_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
ROOT_FILES = {"lib.rs", "main.rs", "mod.rs", "build.rs"}
MACRO_RULES_RE = re.compile(r"(?<!\w)macro_rules\s*!\s*(?:r#)?\w+\s*([(\[{])")
MOD_META_RE = re.compile(r"(?<!\w)mod(?!\w)")
META_CALL_RE = re.compile(r"\$\w+\s*!|\)\s*(?:::)?\s*[+*?]\s*!")
# Token rules: macro_rules cannot build a name from pieces, so these tokens appear literally wherever
# a file read is spliced together. Each must be in a form the lint resolves.
INCLUDE_WORD_RE = re.compile(r"(?<!\w)(?:include_str|include_bytes|include)(?!\w)")
MOD_WORD_RE = re.compile(r"(?<!\w)mod(?!\w)")
MOD_FORM_RE = re.compile(r"mod\s+(?:r#)?\w+\s*[;{]")
PATH_ASSIGN_RE = re.compile(r"(?<!\w)path\s*=")
PASTE_RE = re.compile(r"(?<!\w)paste\s*(?:!|::)")
PATH_KEY_RE = re.compile(r"(?<!\w)path\s*=")

# #1695. B21 vendor revision 0d803737, paste 1.0.15. The field crate exports
# paste, so its own manifest alone cannot establish where it can be invoked.
# In this graph only citrate-stark imports p3 crates from outside the vendor,
# and it exports neither paste nor the p3 macros. Bind both trees (including
# call sites), every Cargo manifest, lock, config, toolchain and checkout
# attribute. No pin comes from the revision being checked. Review changes to
# these inputs separately, including all dependency edges and re-exports.
FIELD = "third_party/plonky3/field"
PASTE_INPUTS = {
    "plonky3": (338, "9012a3a4ece54be677557c0d30781541b0a15fe3101f81a1e17231f214ea0381"),
    "citrate-stark": (16, "9281533f7df66665c746c69701c94cd43ae555691f2c63a638f2e077a4e7b334"),
    "cargo": (57, "5f2b81db68fe0c7bc5cf610aa7444ffa8563b6f2af563d0f50ff4333ac74ae3a"),
}
# The sole identifier concatenation is fn [<from_ $type>] in integers.rs,
# instantiated for primitive integers in field.rs. The other invocations wrap
# arithmetic trait implementations. None form a macro name or a module path.
FIELD_CALLS = {
    f"{FIELD}/src/integers.rs": (25, 192, 202),
    f"{FIELD}/src/op_assign_macros.rs": (25, 42, 61, 81, 107, 137, 167, 200, 231, 268, 301, 321),
    f"{FIELD}/src/packed/interleaves.rs": (396,),
}


def paste_inputs(entries):
    groups = {name: [] for name in PASTE_INPUTS}
    for mode, oid, path in entries:
        parts = path.lower().split(b"/")
        if parts[:2] in ([b"third_party", b"plonky3"], [b"crates", b"citrate-stark"]):
            group = parts[1].decode()
        elif b".cargo" in parts or parts[-1] in {
            b"cargo.toml", b"cargo.lock", b".gitattributes", b"rust-toolchain", b"rust-toolchain.toml"
        }:
            group = "cargo"
        elif mode != b"120000":
            continue
        if mode not in (b"100644", b"100755"):
            raise Fail(f"unreviewed link in paste dependency graph: {path!r}")
        groups[group].append((path, mode, oid))
    return groups


def reviewed_blobs(chain, group, rows, count, expected):
    """Hash sorted (mode, path, SHA-256 of blob bytes) records, without checking out code."""
    verified = {}
    if len(rows) != count:
        raise Fail(f"unreviewed paste inputs in {group}: {len(rows)} files, expected {count}")
    rows.sort()
    batch = b"".join(oid + b"\n" for _, _, oid in rows)
    cat = ["git", "--no-replace-objects", "-C", chain, "cat-file"]
    sizes = subprocess.run([*cat, "--batch-check=%(objectsize)"], input=batch, capture_output=True)
    lengths = sizes.stdout.splitlines()
    if (sizes.returncode or len(lengths) != count or not all(n.isdigit() for n in lengths)
            or sum(map(int, lengths)) > 8 * 1024 * 1024):
        raise Fail(f"missing or oversized paste inputs in {group}")
    result = subprocess.run([*cat, "--batch"], input=batch, capture_output=True)
    if result.returncode:
        raise Fail(f"cannot read paste inputs in {group}")
    stream, digest = io.BytesIO(result.stdout), hashlib.sha256()
    for path, mode, oid in rows:
        header = stream.readline().split()
        if len(header) != 3 or header[:2] != [oid, b"blob"] or not header[2].isdigit():
            raise Fail(f"cannot read paste input {path!r}")
        data = stream.read(int(header[2]))
        if len(data) != int(header[2]) or stream.read(1) != b"\n":
            raise Fail(f"short read of paste input {path!r}")
        digest.update(mode + b" " + path + b"\0" + hashlib.sha256(data).digest())
        verified[path.decode("utf-8", "surrogateescape")] = data
    if stream.read(1) or digest.hexdigest() != expected:
        raise Fail(f"unreviewed paste inputs in {group}: dependency or source bytes changed")
    return verified


def verify_paste_inputs(chain, entries):
    verified = {}
    for group, rows in paste_inputs(entries).items():
        verified.update(reviewed_blobs(chain, group, rows, *PASTE_INPUTS[group]))
    return verified


def paste_positions(code, site):
    """Recognize only exact sites in the authenticated field crate. Reject aliases too."""
    calls = list(re.finditer(r"\$crate::(paste)::(paste)!", code))
    if tuple(code.count("\n", 0, m.start()) + 1 for m in calls) != FIELD_CALLS.get(site, ()):
        raise Fail(f"unreviewed paste macro site in {site}")
    positions = {m.start(i) for m in calls for i in (1, 2)}
    if site == f"{FIELD}/src/lib.rs":
        export = re.search(r"(?m)^pub use (paste);$", code)
        if not export or code.count("\n", 0, export.start()) != 31:
            raise Fail("unreviewed field re-export")
        positions.add(export.start(1))
    if any(m.start() not in positions for m in re.finditer(r"(?<!\w)paste(?!\w)", code)):
        raise Fail(f"unreviewed paste reference in {site}")
    return positions


def lex(src):
    """(code, spans): code is src with comments, string and char literals blanked to spaces (same
    length, newlines kept), so structure can be read without a literal's text faking it; spans maps
    each string literal's start to (end, value), value None for a prefixed (b, c) literal."""
    code, spans, i, n = list(src), {}, 0, len(src)

    def blank(a, b):
        for k in range(a, b):
            if code[k] != "\n":
                code[k] = " "
    while i < n:
        c = src[i]
        prev_ident = i > 0 and IDENT_CH.match(src[i - 1])
        if src.startswith("//", i):
            j = src.find("\n", i)
            j = n if j < 0 else j
            blank(i, j)
            i = j
            continue
        if src.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if src.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif src.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        m = None if prev_ident else re.compile(r'([bc]?)r(#*)"').match(src, i)
        if m:
            close = '"' + m.group(2)
            j = src.find(close, m.end())
            j = n if j < 0 else j + len(close)
            spans[i] = (j, None if m.group(1) else src[m.end():j - len(close)])
            blank(i, j)
            i = j
            continue
        m = None if prev_ident else re.compile(r'([bc]?)"').match(src, i)
        if m:
            j, val = m.end(), []
            while j < n and src[j] != '"':
                if src[j] == "\\" and j + 1 < n:
                    e = src[j + 1]
                    val.append({"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}.get(e, "\\" + e))
                    j += 2
                else:
                    val.append(src[j])
                    j += 1
            spans[i] = (j + 1, None if m.group(1) else "".join(val))
            blank(i, j + 1)
            i = j + 1
            continue
        if c == "'":
            m = re.compile(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]{1,6}\}|.)|[^\\'\n])'").match(src, i)
            if m:
                blank(i, m.end())
                i = m.end()
                continue
        i += 1
    return "".join(code), spans


def match_close(code, i):
    """Index just past the bracket that closes the one at code[i]."""
    want, depth = [CLOSE[code[i]]], 1
    j = i + 1
    while j < len(code) and want:
        ch = code[j]
        if ch in CLOSE:
            want.append(CLOSE[ch])
        elif ch == want[-1]:
            want.pop()
        elif ch in ")]}":
            raise Fail(f"unbalanced '{ch}' in Rust source (fail closed)")
        j += 1
    if want:
        raise Fail("unbalanced brackets in Rust source (fail closed)")
    return j


class Cur:
    """A cursor over lexed code that steps over whitespace but stops at a string literal."""

    def __init__(self, code, spans, pos):
        self.code, self.spans, self.pos = code, spans, pos

    def ws(self):
        while self.pos < len(self.code) and self.code[self.pos].isspace() and self.pos not in self.spans:
            self.pos += 1

    def ch(self, chars):
        self.ws()
        if self.pos < len(self.code) and self.code[self.pos] in chars and self.pos not in self.spans:
            self.pos += 1
            return self.code[self.pos - 1]
        return None

    def word(self, w):
        self.ws()
        end = self.pos + len(w)
        if self.code.startswith(w, self.pos) and not (end < len(self.code) and IDENT_CH.match(self.code[end])):
            self.pos = end
            return True
        return False

    def lit(self):
        self.ws()
        sp = self.spans.get(self.pos)
        if sp is None or sp[1] is None:
            return None
        self.pos = sp[0]
        return sp[1]


def include_arg(code, spans, pos, opener):
    """(base, path) for an include macro's argument starting after its opener: ('file', p) for a
    literal, ('crate'|'out', p) for concat!(env!("CARGO_MANIFEST_DIR"|"OUT_DIR"), p); None otherwise."""
    c = Cur(code, spans, pos)
    v = c.lit()
    if v is not None:
        c.ch(",")
        return ("file", v) if c.ch(CLOSE[opener]) else None
    c = Cur(code, spans, pos)
    if not (c.word("concat") and c.ch("!")):
        return None
    o1 = c.ch("([{")
    if not (o1 and c.word("env") and c.ch("!")):
        return None
    o2 = c.ch("([{")
    var = c.lit() if o2 else None
    if var not in ("CARGO_MANIFEST_DIR", "OUT_DIR") or not c.ch(CLOSE[o2]) or not c.ch(","):
        return None
    rel = c.lit()
    c.ch(",")
    if rel is None or not c.ch(CLOSE[o1]):
        return None
    c.ch(",")
    if not c.ch(CLOSE[opener]):
        return None
    return ("crate" if var == "CARGO_MANIFEST_DIR" else "out", rel.lstrip("/"))


def test_only_ranges(code):
    """[(start, end)] of `#[cfg(test)]` modules only (`mod name { ... }` or `mod name;`, after any
    other attributes and a visibility): compiled only into test builds. A cfg(test) on anything else
    (a field, a variant, a statement) skips nothing."""
    out = []
    # Macro call arguments (`name!(...)`, `[...]`, `{...}`): a macro can strip the attribute before
    # rustc sees it, so a cfg(test) module inside one is never skipped.
    calls = []
    for mc in re.finditer(r"(?<!\w)(?:r#)?\w+\s*!\s*(?:(?:r#)?\w+\s*)?([(\[{])", code):
        calls.append((mc.end() - 1, match_close(code, mc.end() - 1)))
    for m in CFG_TEST_RE.finditer(code):
        if any(a < m.start() < b for a, b in calls):
            continue
        j = m.end()
        while True:
            k = re.compile(r"\s*").match(code, j).end()
            a = ATTR_RE.match(code, k)
            if not a:
                break
            j = match_close(code, a.end() - 1)
        v = re.compile(r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+(?:r#)?\w+\s*([;{])").match(code, j)
        if v:
            out.append((m.start(), match_close(code, v.end() - 1) if v.group(1) == "{" else v.end()))
    return out


def macro_hazards(code, in_test):
    """Macro forms whose file reads the lint cannot place: an include macro inside a macro_rules
    body (rustc resolves it at the outermost call site, in whatever file invokes it), and a
    `mod $name` a macro declares. [why]"""
    out = []
    for m in MACRO_RULES_RE.finditer(code):
        if in_test(m.start()):
            continue
        body = code[m.end():match_close(code, m.end() - 1)]
        if INCLUDE_RE.search(body):
            out.append("an include macro inside a macro_rules body (its path is resolved where the macro is invoked)")
        if META_CALL_RE.search(body):
            out.append("a macro_rules body that calls a metavariable as a macro (`$m!`, which can be an include macro)")
        if MOD_META_RE.search(body):
            out.append("a macro_rules body that declares a module (any `mod`: its files are placed where the macro is invoked)")
        if ATTR_RE.search(body) and PATH_KEY_RE.search(body):
            out.append("a macro_rules body with a path attribute (resolved where the macro is invoked)")
    return out


def token_hazards(code, spans, in_test, paste_site=None):
    """Tokens that can only be part of a file read the lint resolves: an include macro name not in a
    recognized `include*!(literal)` call, a `mod` that is not `mod name;` or `mod name {`, a
    `path = "..."` outside an attribute, and paste (it builds names from pieces). [why]"""
    out = []
    calls = {m.start() for m in INCLUDE_RE.finditer(code)}
    for m in INCLUDE_WORD_RE.finditer(code):
        if not in_test(m.start()) and m.start() not in calls:
            out.append(f"the token {m.group(0)} outside an {m.group(0)}!(...) call (a spliced or passed include macro)")
    for m in MOD_WORD_RE.finditer(code):
        if not in_test(m.start()) and not MOD_FORM_RE.match(code, m.start()):
            out.append("a `mod` that is not `mod name;` or `mod name { ... }` (a spliced module)")
    attrs = [(a.start(), match_close(code, a.end() - 1)) for a in ATTR_RE.finditer(code)]
    for m in PATH_ASSIGN_RE.finditer(code):
        if in_test(m.start()) or any(a <= m.start() < b for a, b in attrs):
            continue
        if Cur(code, spans, m.end()).lit() is not None:
            out.append("`path = \"...\"` outside an attribute (a spliced path attribute)")
    permitted = paste_positions(code, paste_site) if paste_site is not None else set()
    for m in PASTE_RE.finditer(code):
        if not in_test(m.start()) and m.start() not in permitted:
            out.append("paste (it builds identifiers, an include macro name included, from pieces)")
    return out


def scan_rust(src, hazards_only=False, skip_tests=True, paste_site=None):
    """What one Rust file reads at compile time, outside #[cfg(test)] items: [(kind, ...)]
      ('include', base, path)            an include macro
      ('path', path, mods, mod_pos)      a #[path]/cfg_attr path module; mods = enclosing inline mods
      ('mod', name, mods)                a `mod name;` with no path attribute
      ('bad', why)                       a form that cannot be resolved (fail closed)"""
    code, spans = lex(src)
    tests = test_only_ranges(code) if skip_tests else []
    in_test = lambda p: any(a <= p < b for a, b in tests)  # noqa: E731
    inline = [(m.start(), match_close(code, m.end() - 1), m.group(1)) for m in MOD_DECL_RE.finditer(code) if m.group(2) == "{"]
    mods_at = lambda p: [nm for a, b, nm in sorted(inline) if a < p < b]  # noqa: E731
    out, path_mods = [], set()
    for m in INCLUDE_USE_RE.finditer(code):
        if not in_test(m.start()):
            out.append(("bad", f"re-imports {m.group(1)}! under another path or name"))
    out += [("bad", w) for w in macro_hazards(code, in_test)]
    out += [("bad", w) for w in token_hazards(code, spans, in_test, paste_site)]
    if hazards_only:
        return [x for x in out if x[0] == "bad"]
    for m in INCLUDE_RE.finditer(code):
        if in_test(m.start()):
            continue
        arg = include_arg(code, spans, m.end(), m.group(2))
        out.append(("include", *arg) if arg else ("bad", f"{m.group(1)}! with an argument that is not a literal path"))
    for m in ATTR_RE.finditer(code):
        if in_test(m.start()):
            continue
        end = match_close(code, m.end() - 1)
        paths = []
        for pm in re.compile(r"(?<![A-Za-z0-9_])path\s*=").finditer(code, m.end(), end):
            v = Cur(code, spans, pm.end()).lit()
            if v is None:
                out.append(("bad", "a path attribute whose value is not a literal"))
            else:
                paths.append(v)
        if paths:
            nm = MOD_DECL_RE.search(code, end)
            if not nm:
                out.append(("bad", "a path attribute with no mod after it"))
                continue
            path_mods.add(nm.start())
            for v in paths:
                out.append(("path", v, mods_at(m.start()), nm.start()))
    for m in MOD_DECL_RE.finditer(code):
        if m.group(2) == ";" and m.start() not in path_mods and not in_test(m.start()):
            out.append(("mod", m.group(1), mods_at(m.start())))
    return out


def lint_includes(chain, rev, entries, cls, is_a, linked=()):
    """Bring into class A every file class A code reads at compile time, transitively, and refuse
    what cannot be resolved inside the checkout. Returns the included paths. Mutates cls."""
    by = {e[2].decode("utf-8", "surrogateescape"): e for e in entries}
    lower = {}
    for q in by:
        lower.setdefault(q.lower(), q)
    crates = {}
    for q in by:
        if q == "Cargo.toml" or q.endswith("/Cargo.toml"):
            raw = show(chain, rev, q) or b""
            try:
                doc = tomllib.loads(raw.decode("utf-8"))
            except (UnicodeDecodeError, tomllib.TOMLDecodeError):
                doc = {}
            if isinstance(doc.get("package"), dict):
                crates[q[: -len("Cargo.toml")].rstrip("/")] = doc

    norm = lambda p: os.path.normpath(p).replace(os.sep, "/")  # noqa: E731

    def targets(crate):
        """Normalized crate-relative paths of the manifest's explicit targets and build script."""
        doc, out = crates[crate], []
        lib = doc.get("lib")
        if isinstance(lib, dict) and isinstance(lib.get("path"), str):
            out.append(lib["path"])
        for k in ("bin", "test", "bench", "example"):
            for t in doc.get(k, []) if isinstance(doc.get(k), list) else []:
                if isinstance(t, dict) and isinstance(t.get("path"), str):
                    out.append(t["path"])
        b = doc["package"].get("build")
        if isinstance(b, str):
            out.append(b)
        return [norm(t) for t in out]

    def build_script(crate):
        b = crates[crate]["package"].get("build", "build.rs")
        if b is False:
            return None
        if not isinstance(b, str):
            b = "build.rs"
        return norm(posixpath_join(crate, b))

    def crate_of(p):
        d = os.path.dirname(p)
        while True:
            if d in crates:
                return d
            if not d:
                return None
            d = os.path.dirname(d)

    def resolve(rel, why, depth=0):
        """A tree path for rel ('..' applied after following each symlink component)."""
        if rel.startswith("/"):
            raise Fail(f"{why}: an absolute path ({rel}); refusing to fingerprint")
        if depth > 32:
            raise Fail(f"{why}: a symlink loop at {rel}")
        cur = []
        for part in rel.split("/"):
            if part in ("", "."):
                continue
            if part == "..":
                if not cur:
                    raise Fail(f"{why} points outside the checkout ({rel}); refusing to fingerprint")
                cur.pop()
                continue
            cur.append(part)
            e = by.get("/".join(cur))
            if e is not None and e[0] == b"160000":
                raise Fail(f"{why} reads into the submodule {'/'.join(cur)}; refusing to fingerprint")
            if e is not None and e[0] == b"120000":
                link = (show(chain, rev, "/".join(cur)) or b"").decode("utf-8", "surrogateescape")
                if link.startswith("/"):
                    raise Fail(f"{why}: symlink {'/'.join(cur)} points at the absolute path {link}; refusing to fingerprint")
                tgt = resolve("/".join(cur[:-1] + [link]), f"symlink {'/'.join(cur)}", depth + 1)
                cur = tgt.split("/") if tgt else []
        return "/".join(cur)

    included, queue, seen = set(), [], set()
    # cfg(test) is not set in a normal node build unless a build script or Cargo configuration sets
    # it; then test-only code is compiled in, and nothing is skipped.
    cfg_test_on = []
    # Any Rust file that names rustc-cfg (a build script, whatever its name or how it builds the
    # line) can set cfg(test): the chain has none. One git grep over the rev's objects.
    g = subprocess.run(["git", "--no-replace-objects", "-C", chain, "grep", "-l", "-F", "rustc-cfg", rev, "--", "*.rs"], capture_output=True)
    if g.returncode not in (0, 1):
        raise Fail(f"git grep rustc-cfg: {g.stderr.decode(errors='replace').strip()}")
    cfg_test_on += [ln.split(":", 1)[1] for ln in g.stdout.decode("utf-8", "replace").splitlines() if ":" in ln]
    for q, e in by.items():
        if e[0] not in (b"100644", b"100755"):
            continue
        if re.fullmatch(r"(?:.*/)?\.cargo/config(?:\.toml)?", q, re.I):
            # A program Cargo runs in the build (a rustc or wrapper, a linker, a runner) is not
            # hashed, so a config that names one is refused (the chain sets none). Parsed as TOML,
            # so every key spelling reads the same; an unparsable config fails closed.
            try:
                cfg_doc = tomllib.loads((show(chain, rev, q) or b"").decode("utf-8"))
            except (UnicodeDecodeError, tomllib.TOMLDecodeError) as e:
                raise Fail(f"{q} does not parse as TOML ({e}); refusing to fingerprint")
            progs = []
            bld = cfg_doc.get("build")
            if isinstance(bld, dict):
                progs += [f"build.{k}" for k in ("rustc", "rustc-wrapper", "rustc-workspace-wrapper") if k in bld]
            for sect in ("target", "host"):
                t = cfg_doc.get(sect)
                if isinstance(t, dict):
                    tables = [t] + [v for v in t.values() if isinstance(v, dict)]
                    progs += [f"{sect}...{k}" for tb in tables for k in ("linker", "runner") if k in tb]
            if progs:
                raise Fail(f"{q} sets {', '.join(sorted(set(progs)))}: a program Cargo runs during the build, which the fingerprint does not hash; refusing to fingerprint")
            # Any --cfg or rustflags in Cargo configuration, in any TOML form.
            raw = (show(chain, rev, q) or b"").decode("utf-8", "replace")
            if re.search(r"--cfg|rustflags", raw, re.I):
                cfg_test_on.append(q)
    skip_tests = not cfg_test_on

    def files_at(t):
        return [q for q in by if q == t or q.startswith(t + "/")]

    def bring(t, why, crate, required=True):
        under = files_at(t)
        if not under:
            if t.lower() in lower or any(q.startswith(t.lower() + "/") for q in lower):
                raise Fail(f"{why}: {t} is in the tree only with different letter case (a case-insensitive build reads it); refusing to fingerprint")
            if required:
                raise Fail(f"{why}: {t} is not in the tree (fail closed)")
            return False
        for q in under:
            e = by[q]
            if e[0] == b"160000":
                raise Fail(f"{why}: {q} is a submodule; refusing to fingerprint")
            if cls.get(e[2]) != "A":
                cls[e[2]] = "A"
                included.add(q)
            if q.endswith(".rs"):
                queue.append((q, crate, q))
        return True

    for q, e in sorted(by.items()):
        if e[0] == b"120000" and (is_a(q) or is_a(q + "/")):
            cls[e[2]] = "A"
            link = (show(chain, rev, q) or b"").decode("utf-8", "surrogateescape")
            if link.startswith("/"):
                raise Fail(f"symlink {q} points at the absolute path {link}; refusing to fingerprint")
            bring(resolve("/".join(q.split("/")[:-1] + [link]), f"symlink {q}"), f"symlink {q}", crate_of(q))
    # Reject paste under any name outside the exact field graph and call
    # sites verified below. It can build include macro names from pieces.
    manifests = dict(crates)
    root_raw = show(chain, rev, "Cargo.toml")
    if root_raw is not None and "" not in manifests:
        try:
            manifests[""] = tomllib.loads(root_raw.decode("utf-8"))
        except (UnicodeDecodeError, tomllib.TOMLDecodeError):
            raise Fail("the root Cargo.toml does not parse (fail closed)")
    verified = {}
    for cd, doc in sorted(manifests.items()):
        man = (cd + "/Cargo.toml") if cd else "Cargo.toml"
        if cd and not (any((cd + "/").startswith(dd) for dd in linked) or cls[by[man][2]] == "A"):
            continue
        def deps(t):
            for k, v in t.items():
                if k in ("dependencies", "dev-dependencies", "build-dependencies") and isinstance(v, dict):
                    for name, spec in v.items():
                        yield name, spec
                elif isinstance(v, dict) and k != "package":
                    yield from deps(v)
        for name, spec in deps(doc):
            if name == "paste" or (isinstance(spec, dict) and spec.get("package") == "paste"):
                if (not verified and cd == FIELD and name == "paste" and spec == {"version": "1.0.15"}
                        and FIELD + "/" in linked and "crates/citrate-stark/" in linked):
                    verified = verify_paste_inputs(chain, entries)
                    for q in verified:
                        e = by[q]
                        if cls[e[2]] != "A":
                            cls[e[2]] = "A"
                            included.add(q)
                    continue
                raise Fail(f"{man} depends on paste (as {name}); it builds identifiers from pieces, so the include lint cannot see its file reads")

    def scan_file(q, crate, hazards_only=False):
        # Always scan the authenticated bytes, including normal include and
        # module resolution. An include in another crate changes macro scope.
        raw = verified[q] if q in verified else show(chain, rev, q)
        if raw is None:
            raise Fail(f"cannot read {q} for include lint")
        if q in verified and crate != crate_of(q):
            raise Fail(f"unreviewed source or module context for {q}")
        return scan_rust(raw.decode("utf-8", "replace"), hazards_only=hazards_only,
                         skip_tests=skip_tests, paste_site=q if verified else None)

    # Every crate the node links (class B too): no include wrapper, re-exported include macro or
    # macro-declared module, since those place a file read in the invoking (class A) code.
    for q, e in sorted(by.items()):
        if q.endswith(".rs") and e[0] in (b"100644", b"100755") and any(q.startswith(dd) for dd in linked) and cls[e[2]] != "A":
            for item in scan_file(q, crate_of(q), hazards_only=True):
                raise Fail(f"{q} (a crate the node links): {item[1]}; refusing to fingerprint")
    for q, e in sorted(by.items()):
        if not q.endswith(".rs") or e[0] != b"100644" and e[0] != b"100755" or cls[e[2]] != "A":
            continue
        crate = crate_of(q)
        if crate is None:
            continue  # in no package: compiled only if a crate file pulls it in (followed from there)
        rel = q[len(crate) + 1:] if crate else q
        top = rel.split("/")[0]
        if top in ("tests", "benches", "examples") and not any(t.split("/")[0] in (top, "..") for t in targets(crate)):
            continue  # an integration test, bench or example: not linked into the node
        queue.append((q, crate, q))
    while queue:
        f, crate, modbase = queue.pop()
        if (f, crate, modbase) in seen:
            continue
        seen.add((f, crate, modbase))
        d = os.path.dirname(modbase)
        stem_dir = d if os.path.basename(modbase) in ROOT_FILES else posixpath_join(d, os.path.splitext(os.path.basename(modbase))[0])
        for item in scan_file(f, crate):
            why = f"{f}: {item[0]}"
            if item[0] == "bad":
                raise Fail(f"{f}: {item[1]}; refusing to fingerprint")
            if item[0] == "include":
                _, base, p = item
                if base == "out":
                    b = build_script(crate) if crate is not None else None
                    if b is None or b not in by or cls[by[b][2]] != "A":
                        raise Fail(f"{why} reads OUT_DIR, but its build script ({b}, package.build) is missing or not class A")
                    continue
                if crate is None and base == "crate":
                    raise Fail(f"{why}: CARGO_MANIFEST_DIR outside any crate")
                t = resolve(posixpath_join(crate if base == "crate" else os.path.dirname(f), p), why)
                under = files_at(t)
                if not under:
                    bring(t, why, crate)
                for q in under:
                    if cls.get(by[q][2]) != "A":
                        cls[by[q][2]] = "A"
                        included.add(q)
                    if q.endswith(".rs"):
                        queue.append((q, crate, modbase))  # include! compiles in the includer's module
                continue
            if item[0] == "path":
                _, p, mods, _pos = item
                bases = [d, stem_dir] + [posixpath_join(b, "/".join(mods)) for b in (d, stem_dir) if mods]
            else:
                _, name, mods = item
                sub = "/".join(mods + [name])
                bases = None
                cands = [f"{posixpath_join(b, sub)}.rs" for b in (d, stem_dir)] + [posixpath_join(b, sub) + "/mod.rs" for b in (d, stem_dir)]
            if bases is not None:
                cands = [posixpath_join(b, p) for b in dict.fromkeys(bases)]
            found = False
            for cnd in dict.fromkeys(cands):
                try:
                    t = resolve(cnd, why)
                except Fail:
                    if cnd == cands[0]:
                        raise
                    continue
                if files_at(t) and bring(t, why, crate, required=False):
                    found = True
            if not found:
                bring(resolve(cands[0], why), why, crate)
    return sorted(included)


def posixpath_join(a, b):
    return b if not a else f"{a}/{b}"


def preimage(tag, entries, toolchain, lockv):
    """The hashed bytes. entries: [(mode, oid, path)] bytes; sorted here, so input order is irrelevant."""
    body = b"".join(m + b" " + o + b" " + p + b"\n" for m, o, p in sorted(entries, key=lambda e: e[2]))
    return tag.encode() + b"\n" + body + f"toolchain={toolchain}\nlock={lockv}\n".encode()


def fingerprint(chain, rev, map_path=DEFAULT_MAP):
    is_a, is_b = load_classes(map_path)
    full, tree = resolve(chain, rev)
    entries = tree_entries(chain, full)
    cls = {e[2]: classify(e[2], is_a, is_b) for e in entries}
    tc = toolchain_of(show(chain, full, TOOLCHAIN.decode()), TOOLCHAIN in cls)
    lfp, lock_pkgs, path_pkgs = lock_fp(show(chain, full, LOCK.decode()))
    dirs = package_dirs(chain, full, entries)
    missing = sorted(n for n in path_pkgs if n not in dirs)
    if missing:
        # A path package the node links whose manifest is not in this tree (a submodule, a path
        # outside the repo) would be covered by neither fingerprint: fail closed.
        raise Fail(f"node lock-closure path package(s) with no Cargo.toml in the tree: {', '.join(missing)}")
    linked = sorted({d for n, ds in dirs.items() if n in path_pkgs for d in ds if d})
    # The manifest of every path package the node links picks features (consensus code paths such
    # as precompiles), which Cargo.lock does not record: each is class A, even in a class B crate.
    for n, ds in dirs.items():
        if n in path_pkgs:
            for d in ds:
                m = (d + "Cargo.toml").encode("utf-8", "surrogateescape")
                if m in cls:
                    cls[m] = "A"
    promoted = set()
    for p, c in cls.items():
        ps = p.decode("utf-8", "surrogateescape")
        if c == "none" and any(ps.startswith(d) for d in linked):
            cls[p] = "A"
            promoted.add(next(d for d in linked if ps.startswith(d)))
    included = lint_includes(chain, full, entries, cls, is_a, linked)
    a = [e for e in entries if cls[e[2]] == "A" and e[2] != LOCK]
    ab = [e for e in entries if cls[e[2]] in ("A", "B") and e[2] != LOCK]
    sha = lambda b: "0x" + hashlib.sha256(b).hexdigest()  # noqa: E731
    counts = {k: sum(1 for c in cls.values() if c == k) for k in ("A", "B", "none")}
    return {
        "rev": full,
        "tree": tree,
        "rules_fp": sha(preimage("citrate-rules-src-v1", a, tc, lfp)),
        "node_fp": sha(preimage("citrate-node-src-v1", ab, tc, lfp)),
        "toolchain": tc,
        "lock_fp": lfp,
        "files": {**counts, "lock_closure_packages": lock_pkgs},
        "promoted": sorted(promoted),
        "included": included,
        "_entries": {e[2]: (e[0], e[1], cls[e[2]]) for e in entries},
    }


def compare(head, base):
    changed = {"A": [], "B": [], "none": []}
    for p in sorted(set(head["_entries"]) | set(base["_entries"])):
        h, b = head["_entries"].get(p), base["_entries"].get(p)
        if h is None or b is None or h[:2] != b[:2]:
            changed[(h or b)[2]].append(p.decode("utf-8", "backslashreplace"))
    return {
        "rev": base["rev"], "tree": base["tree"], "rules_fp": base["rules_fp"], "node_fp": base["node_fp"],
        "rules_equal": head["rules_fp"] == base["rules_fp"], "node_equal": head["node_fp"] == base["node_fp"],
        "changed": changed,
    }


def public(fp):
    return {k: v for k, v in fp.items() if not k.startswith("_")}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--chain", help="a citrate-chain git checkout")
    ap.add_argument("--rev", help="the rev to fingerprint")
    ap.add_argument("--base", help="compare with this rev")
    ap.add_argument("--require", choices=["rules", "node"], help="with --base: exit 1 when this fingerprint differs")
    ap.add_argument("--map", default=DEFAULT_MAP, help="release/chain-touch.json")
    ap.add_argument("--json", action="store_true", help="print JSON only")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()
    if not a.chain or not a.rev or (a.require and not a.base):
        ap.print_usage(sys.stderr)
        return 2
    try:
        head = fingerprint(a.chain, a.rev, a.map)
        out = public(head)
        if a.base:
            out["base"] = compare(head, fingerprint(a.chain, a.base, a.map))
    except Fail as e:
        print(f"consensus-source-fingerprint: {e}", file=sys.stderr)
        return e.code
    if a.json:
        print(json.dumps(out, indent=2))
    else:
        for k in ("rev", "tree", "rules_fp", "node_fp", "toolchain", "lock_fp"):
            print(f"{k:9} {out[k]}")
        if a.base:
            b = out["base"]
            print(f"base      {b['rev']}\nrules     {'equal' if b['rules_equal'] else 'DIFFERS'}\n"
                  f"node      {'equal' if b['node_equal'] else 'DIFFERS'}")
            for k in ("A", "B", "none"):
                for p in b["changed"][k]:
                    print(f"  {k:4} {p}")
    if a.require and not out["base"][f"{a.require}_equal"]:
        print(f"consensus-source-fingerprint: {a.require}_fp of {head['rev'][:12]} differs from the base "
              f"{out['base']['rev'][:12]}", file=sys.stderr)
        return 1
    return 0


# --- self-test ------------------------------------------------------------------------------------

LOCK_FIXTURE = """version = 4
[[package]]
name = "citrate-node"
version = "0.4.0"
dependencies = ["citrate-consensus", "citrate-storage", "serde"]
[[package]]
name = "citrate-storage"
version = "0.1.0"
[[package]]
name = "citrate-consensus"
version = "0.1.0"
dependencies = ["citrate-verify", "serde"]
[[package]]
name = "citrate-verify"
version = "0.1.0"
[[package]]
name = "serde"
version = "1.0.200"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{serde}"
[[package]]
name = "bench-tool"
version = "0.1.0"
dependencies = ["rand"]
[[package]]
name = "rand"
version = "0.8.5"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{rand}"
"""

FIXTURE = {
    "Cargo.toml": "[workspace]\n",
    "rust-toolchain.toml": '[toolchain]\nchannel = "1.96.0"\n',
    "core/consensus/src/lib.rs": "pub const K: u64 = 18;\n",
    "core/consensus/Cargo.toml": '[package]\nname = "citrate-consensus"\n',
    "crates/citrate-verify/Cargo.toml": '[package]\nname = "citrate-verify"\n',
    "crates/citrate-verify/src/lib.rs": "pub fn verify() {}\n",
    "node/Cargo.toml": '[package]\nname = "citrate-node"\n[features]\ndefault = ["fold"]\n',
    "core/storage/Cargo.toml": '[package]\nname = "citrate-storage"\n[features]\ndefault = []\n',
    "scripts/genesis/r1007/inputs.r1007.env": "ROLE=0x01\n",
    "node/src/finality_driver.rs": "fn drive() {}\n",
    "node/src/main.rs": "fn main() {}\n",
    "core/storage/src/db/rocks_db.rs": "const MAX_OPEN_FILES: i32 = 512;\n",
    "docs/README.md": "# chain\n",
    "tools/citrate-bench/src/main.rs": "fn main() {}\n",
}


def paste_self_test():
    """Exercise the closed scope without trusting a synthetic vendor tree."""
    fails = []
    inputs = {
        b"third_party/plonky3/field/src/integers.rs": "plonky3",
        b"third_party/plonky3/new-crate/build.rs": "plonky3",
        b"crates/citrate-stark/src/lib.rs": "citrate-stark",
        b"crates/citrate-stark/build.rs": "citrate-stark",
        b"Cargo.lock": "cargo",
        b"Cargo.toml": "cargo",
        b"new/alias/Cargo.toml": "cargo",
        b".cargo/config.toml": "cargo",
        b"new/.cargo/config": "cargo",
        b"rust-toolchain.toml": "cargo",
    }
    for path, group in inputs.items():
        if not paste_inputs([(b"100644", b"0" * 40, path)])[group]:
            fails.append(f"{path!r} missing from {group} provenance")

    def refuses(label, operation):
        try:
            operation()
        except Fail:
            return
        fails.append(f"unreviewed paste input accepted: {label}")

    refuses("vendor filename alone", lambda: verify_paste_inputs(".", [(b"100644", b"0" * 40, next(iter(inputs)))]))
    refuses("symlink", lambda: paste_inputs([(b"120000", b"0" * 40, b"other/link")]))
    refuses("submodule", lambda: paste_inputs([(b"160000", b"0" * 40, b"third_party/plonky3/field")]))
    for text in [
        "use p3_field::paste as helper;", "pub use paste;", "use x::{paste as y};",
        "use x::r#paste as p;", "paste::paste! {}", "$crate::paste::paste! {}",
        "#[cfg(test)] mod t { pub use paste; }",
    ]:
        refuses(text, lambda: scan_rust(text, paste_site="core/consensus/src/lib.rs"))
    for site in FIELD_CALLS:
        refuses(f"wrong macro site in {site}", lambda: scan_rust("$crate::paste::paste! {}", paste_site=site))
    # Keep the generic include, alias and macro checks active in provenance mode.
    for text in ['include_str!(value)', 'use std::include_bytes as copy;', 'macro_rules! m { () => { mod x; } }']:
        if not any(x[0] == "bad" for x in scan_rust(text, paste_site="core/consensus/src/lib.rs")):
            fails.append(f"ordinary include lint lost for {text}")
    return fails


def self_test():
    env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}
    fails = paste_self_test()

    with tempfile.TemporaryDirectory(prefix="lq-src-fp-") as d:
        def run(*args):
            return subprocess.run(["git", "-C", d, *args], env=env, capture_output=True, check=True).stdout.decode().strip()

        def commit(files, msg, chmod=None):
            for p, body in files.items():
                os.makedirs(os.path.dirname(os.path.join(d, p)) or d, exist_ok=True)
                with open(os.path.join(d, p), "w") as f:
                    f.write(body)
            if chmod:
                os.chmod(os.path.join(d, chmod), 0o755)
            run("add", "-A")
            run("commit", "-q", "--allow-empty", "-m", msg)
            return run("rev-parse", "HEAD")

        run("init", "-q")
        lock = lambda s="a" * 64, r="b" * 64: LOCK_FIXTURE.format(serde=s, rand=r)  # noqa: E731
        base = commit({**FIXTURE, "Cargo.lock": lock()}, "base")
        fp = lambda rev: fingerprint(d, rev)  # noqa: E731
        b = fp(base)

        # Portable byte-boundary fixture. Its identity is local to this test.
        # It must never satisfy the real graph or change the production pins.
        site = f"{FIELD}/src/packed/interleaves.rs"
        field_fixture = {
            f"{FIELD}/Cargo.toml": '[dependencies.paste]\nversion = "1.0.15"\n',
            f"{FIELD}/src/lib.rs": "\n" * 31 + "pub use paste;\n",
            site: "\n" * 395 + "$crate::paste::paste! { impl Marker for Item {} }\n",
        }
        sample = commit(field_fixture, "site fixture")
        entries = tree_entries(d, sample)
        rows = paste_inputs(entries)["plonky3"]
        fixture_digest = "86a8fdaa06ba9ae813e363fdcb61bc59745cfe139fc0fce9b1a577184d27df70"
        exact = reviewed_blobs(d, "fixture", rows[::-1], 3, fixture_digest)
        if exact != {k: v.encode() for k, v in field_fixture.items()}:
            fails.append("the authenticated inputs must be the original bytes")
        for q, data in exact.items():
            if q.endswith(".rs") and scan_rust(data.decode(), paste_site=q):
                fails.append(f"authenticated fixture site failed: {q}")
        if not scan_rust(exact[site].decode(), hazards_only=True):
            fails.append("the same macro without provenance must fail")
        try:
            verify_paste_inputs(d, entries)
            fails.append("a fixture must not establish production provenance")
        except Fail:
            pass
        for what, files, chmod in [
            ("site body", {site: field_fixture[site].replace("impl Marker for Item {}", '[<inc lude>]!("file")')}, None),
            ("manifest alias", {f"{FIELD}/Cargo.toml": '[dependencies.hidden]\npackage = "paste"\n'}, None),
            ("mode", {}, site),
        ]:
            run("checkout", "-q", sample)
            changed = paste_inputs(tree_entries(d, commit(files, what, chmod)))["plonky3"]
            try:
                reviewed_blobs(d, "fixture", changed, 3, fixture_digest)
                fails.append(f"same file count with changed {what} must fail")
            except Fail as e:
                if "dependency or source bytes changed" not in str(e):
                    fails.append(f"{what} must fail on content, got {e}")

        def case(name, files, rules_moves, node_moves, chmod=None, start=base):
            run("checkout", "-q", start)
            h = fp(commit(files, name, chmod))
            got = (h["rules_fp"] != b["rules_fp"], h["node_fp"] != b["node_fp"])
            if got != (rules_moves, node_moves):
                fails.append(f"{name}: rules moved {got[0]} (want {rules_moves}), node moved {got[1]} (want {node_moves})")
            return h

        h = case("identical trees equal", {}, False, False)
        if h["rev"] == b["rev"] or h["tree"] != b["tree"]:
            fails.append("identical trees equal: fixture is not another commit with the same tree")
        case("a class B file change moves only node_fp", {"core/storage/src/db/rocks_db.rs": "const MAX_OPEN_FILES: i32 = 4096;\n"}, False, True)
        case("a class A file change moves rules_fp", {"core/consensus/src/lib.rs": "pub const K: u64 = 19;\n"}, True, True)
        case("a class A glob file (node/src/finality_*.rs) moves rules_fp", {"node/src/finality_floor.rs": "fn f() {}\n"}, True, True)
        case("a class A mode change moves rules_fp", {}, True, True, chmod="core/consensus/src/lib.rs")
        case("a toolchain change moves rules_fp", {"rust-toolchain.toml": '[toolchain]\nchannel = "1.97.0"\n'}, True, True)
        case("a Cargo.lock change in the node closure moves rules_fp", {"Cargo.lock": lock(s="c" * 64)}, True, True)
        case("a Cargo.lock change outside the node closure moves nothing", {"Cargo.lock": lock(r="d" * 64)}, False, False)
        case("a docs change moves nothing", {"docs/README.md": "# chain, edited\n"}, False, False)
        case("a linked crate outside A and B (node lock closure) moves rules_fp", {"crates/citrate-verify/src/lib.rs": "pub fn verify() { x() }\n"}, True, True)
        case("a bench tool change moves nothing", {"tools/citrate-bench/src/main.rs": "fn main() { run() }\n"}, False, False)
        last = run("rev-parse", "HEAD")
        # Independent review (P1): a feature default in the node's or a linked class B crate's
        # manifest picks consensus code (Cargo.lock does not record features).
        case("a node feature default change moves rules_fp", {"node/Cargo.toml": '[package]\nname = "citrate-node"\n[features]\ndefault = ["fold", "halo2"]\n'}, True, True)
        case("a linked class B crate's feature default change moves rules_fp", {"core/storage/Cargo.toml": '[package]\nname = "citrate-storage"\n[features]\ndefault = ["x"]\n'}, True, True)
        # Independent review (P2): class A code include_str!s the r1007 genesis inputs.
        case("a scripts/genesis input change moves rules_fp", {"scripts/genesis/r1007/inputs.r1007.env": "ROLE=0x02\n"}, True, True)
        case("a legacy rust-toolchain file moves rules_fp", {"rust-toolchain": "1.97.0\n"}, True, True)
        # Review round 3 (P1): Cargo configuration at the chain root picks build flags and sources.
        case("a .cargo/config.toml change moves rules_fp", {".cargo/config.toml": '[build]\nrustflags = ["-C", "x"]\n'}, True, True)
        # Review round 3 (P1): a standalone manifest sharing a linked crate's name must not hide it.
        run("checkout", "-q", base)
        dup = commit({"zz-standalone/Cargo.toml": '[package]\nname = "citrate-verify"\nversion = "0.0.0"\n'}, "standalone dup")
        dup_fp = fp(dup)
        moved = fp(commit({"crates/citrate-verify/src/lib.rs": "pub fn verify() { y() }\n"}, "edit linked crate behind a dup name"))
        if moved["rules_fp"] == dup_fp["rules_fp"]:
            fails.append("a linked crate edit moves rules_fp even when a standalone manifest shares its name")
        # Review round 2 (P1): a path with a newline would make the line pre-image ambiguous.
        run("checkout", "-q", base)
        nl = commit({"core/consensus/a\nb.rs": "x\n"}, "newline path")
        try:
            fp(nl)
            fails.append("a path with a newline is refused")
        except Fail as e:
            if e.code != 1:
                fails.append(f"a path with a newline exits 1, got {e.code}")
        # Independent review (P2): a closure path package with no manifest in the tree fails closed.
        run("checkout", "-q", base)
        run("rm", "-q", "crates/citrate-verify/Cargo.toml")
        run("commit", "-q", "-m", "no manifest")
        try:
            fp(run("rev-parse", "HEAD"))
            fails.append("a lock-closure path package with no manifest in the tree is refused")
        except Fail as e:
            if e.code != 1:
                fails.append(f"a lock-closure path package with no manifest exits 1, got {e.code}")
        run("checkout", "-q", last)

        # LQ hardening (item 4): code in the rules set that pulls in another file (include_str!,
        # include_bytes!, include!, #[path], a symlink) makes that file part of the rules: it is
        # hashed as class A (listed in "included"), and one outside the checkout is refused.
        def inc_case(name, files, rules_moves_on, edit, want_included=None, symlink=None):
            run("checkout", "-q", base)
            start = commit(files, f"{name} (start)")
            if symlink:
                os.symlink(symlink[1], os.path.join(d, symlink[0]))
                run("add", "-A")
                run("commit", "-q", "-m", "link")
                start = run("rev-parse", "HEAD")
            s0 = fp(start)
            if want_included is not None and s0["included"] != want_included:
                fails.append(f"{name}: included {s0['included']} (want {want_included})")
            h = fp(commit(edit, f"{name} (edit)"))
            if (h["rules_fp"] != s0["rules_fp"]) != rules_moves_on:
                fails.append(f"{name}: rules moved {h['rules_fp'] != s0['rules_fp']} (want {rules_moves_on})")
        inc_case("an include_str! target outside class A moves rules_fp", {"core/consensus/src/k.rs": 'const K: &str = include_str!("../../../docs/k.txt");\n', "docs/k.txt": "18\n"},
                 True, {"docs/k.txt": "19\n"}, ["docs/k.txt"])
        inc_case("an include_bytes! target outside class A moves rules_fp", {"core/consensus/src/w.rs": 'const W: &[u8] = include_bytes!("../../../docs/w.bin");\n', "docs/w.bin": "a"},
                 True, {"docs/w.bin": "b"}, ["docs/w.bin"])
        inc_case("an include! target is followed transitively", {"core/consensus/src/i.rs": 'include!("../../../docs/gen.rs");\n', "docs/gen.rs": 'const X: &str = include_str!("deep.txt");\n', "docs/deep.txt": "1\n"},
                 True, {"docs/deep.txt": "2\n"}, ["docs/deep.txt", "docs/gen.rs"])
        inc_case("a #[path] module outside class A moves rules_fp", {"core/consensus/src/lib.rs": '#[path = "../../../docs/m.rs"]\nmod m;\npub const K: u64 = 18;\n', "docs/m.rs": "pub fn f() {}\n"},
                 True, {"docs/m.rs": "pub fn f() { g() }\n"}, ["docs/m.rs"])
        inc_case("a CARGO_MANIFEST_DIR include resolves from the crate", {"core/consensus/src/v.rs": 'const V: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/vk.bin"));\n', "docs/vk.bin": "a"},
                 True, {"docs/vk.bin": "b"}, ["docs/vk.bin"])
        inc_case("an include from an integration test does not widen the rules", {"core/consensus/tests/t.rs": 'const S: &str = include_str!("../../../docs/spec.tla");\n', "docs/spec.tla": "x\n"},
                 False, {"docs/spec.tla": "y\n"}, [])
        inc_case("a symlink in class A to a file outside it moves rules_fp", {"docs/real.rs": "pub fn r() {}\n"},
                 True, {"docs/real.rs": "pub fn r() { s() }\n"}, ["docs/real.rs"], symlink=("core/consensus/src/link.rs", "../../../docs/real.rs"))
        inc_case("a symlinked directory in class A brings its files in", {"docs/dir/a.rs": "pub fn a() {}\n"},
                 True, {"docs/dir/a.rs": "pub fn a() { b() }\n"}, ["docs/dir/a.rs"], symlink=("core/consensus/src/dir", "../../../docs/dir"))
        for name, files, link in [
            ("an include outside the checkout is refused", {"core/consensus/src/x.rs": 'const X: &str = include_str!("../../../../etc/x");\n'}, None),
            ("an absolute include path is refused", {"core/consensus/src/x.rs": 'const X: &str = include_str!("/etc/hostname");\n'}, None),
            ("an include whose path is not a literal is refused", {"core/consensus/src/x.rs": 'const X: &str = include_str!(concat!(env!("HOME"), "/x"));\n'}, None),
            ("a symlink in class A pointing outside the checkout is refused", {}, ("core/consensus/src/out.rs", "../../../../etc/hostname")),
        ]:
            run("checkout", "-q", base)
            rev = commit(files, name) if files else None
            if link:
                os.symlink(link[1], os.path.join(d, link[0]))
                run("add", "-A")
                run("commit", "-q", "-m", "out link")
                rev = run("rev-parse", "HEAD")
            try:
                fp(rev)
                fails.append(f"{name}: not refused")
            except Fail as e:
                if e.code != 1:
                    fails.append(f"{name}: exit {e.code}, want 1")
        # Independent review of #998 round 1: forms the first lint missed, and its false positives.
        k = {"docs/k.txt": "18\n"}
        for name, src in [
            ("brackets as macro delimiters", 'const K: &str = include_str!["../../../docs/k.txt"];\n'),
            ("braces as macro delimiters", 'const K: &str = include_str!{"../../../docs/k.txt"};\n'),
            ("whitespace before the !", 'const K: &str = include_str !("../../../docs/k.txt");\n'),
            ("a byte raw string that desynced the comment stripper", 'const A: &[u8] = br"\\";\nconst B: &str = "/*";\nconst K: &str = include_str!("../../../docs/k.txt");\nconst C: &str = "*/";\n'),
            ("a cfg_attr path", '#[cfg_attr(not(test), path = "../../../docs/k.rs")]\nmod m;\n'),
        ]:
            files = {"core/consensus/src/lib.rs": src, **k, "docs/k.rs": "pub fn f() {}\n"}
            edit = {"docs/k.txt": "19\n"} if "k.txt" in src else {"docs/k.rs": "pub fn f() { g() }\n"}
            inc_case(f"{name} is followed", files, True, edit)
        inc_case("a linked module named examples is followed", {"core/consensus/src/lib.rs": "mod examples;\n", "core/consensus/src/examples/mod.rs": 'const K: &str = include_str!("../../../../docs/k.txt");\n', **k}, True, {"docs/k.txt": "19\n"})
        inc_case("a crate whose lib is under tests/ is followed", {"core/consensus/Cargo.toml": '[package]\nname = "citrate-consensus"\n[lib]\npath = "tests/lib.rs"\n', "core/consensus/tests/lib.rs": 'const K: &str = include_str!("../../../docs/k.txt");\n', **k}, True, {"docs/k.txt": "19\n"})
        inc_case("a symlinked directory followed by .. resolves through the link", {"docs/d/x.txt": "x\n", **k, "core/consensus/src/lib.rs": 'const K: &str = include_str!("lnk/../k.txt");\n'}, True, {"docs/k.txt": "19\n"}, symlink=("core/consensus/src/lnk", "../../../docs/d"))
        inc_case("CARGO_MANIFEST_DIR in an included file is the compiling crate's", {"core/consensus/src/lib.rs": '#[path = "../../../docs/a/b/m.rs"]\nmod m;\n', "docs/a/b/Cargo.toml": '[package]\nname = "decoy"\n', "docs/a/b/m.rs": 'const V: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../evil.bin"));\n', "evil.bin": "a", "docs/evil.bin": "decoy"}, True, {"evil.bin": "b"})
        inc_case("a #[path] inside an inline mod block resolves under it", {"core/consensus/src/lib.rs": 'mod a {\n    #[path = "m.rs"]\n    mod m;\n}\n', "core/consensus/src/a/m.rs": 'const K: &str = include_str!("../../../../docs/k.txt");\n', **k}, True, {"docs/k.txt": "19\n"})
        inc_case("a plain mod declaration into a non-A directory is followed", {"node/src/genesis.rs": "mod helper;\n", "node/src/genesis/helper.rs": "pub fn h() {}\n"}, True, {"node/src/genesis/helper.rs": "pub fn h() { i() }\n"})
        inc_case("an include inside a #[cfg(test)] mod does not widen the rules (fn form)", {"core/consensus/src/lib.rs": '#[cfg(test)]\nmod t {\n    #[test]\n    fn f() { let _ = include_str!("../../../docs/k.txt"); }\n}\n', **k}, False, {"docs/k.txt": "19\n"}, [])
        inc_case("an include inside #[cfg(test)] does not widen the rules", {"core/consensus/src/lib.rs": '#[cfg(test)]\nmod tests {\n    const S: &str = include_str!("../../../docs/k.txt");\n}\n', **k}, False, {"docs/k.txt": "19\n"}, [])
        inc_case("an include written inside a string is not an include", {"core/consensus/src/lib.rs": 'const D: &str = "include_str!(x)";\n'}, False, {"docs/README.md": "# chain, edited again\n"}, [])
        for name, files, link in [
            ("a renamed include macro is refused", {"core/consensus/src/lib.rs": 'use std::include_str as inc;\nconst K: &str = inc!("../../../docs/k.txt");\n', **k}, None),
            ("an include target missing from the tree is refused", {"core/consensus/src/lib.rs": 'const K: &str = include_str!("../../../docs/none.txt");\n'}, None),
            ("an include target that differs only in case is refused", {"core/consensus/src/lib.rs": 'const K: &str = include_str!("../../../docs/K.txt");\n', **k}, None),
            ("a mod declaration with no file is refused", {"core/consensus/src/lib.rs": "mod nowhere;\n"}, None),
        ]:
            run("checkout", "-q", base)
            rev = commit(files, name)
            try:
                fp(rev)
                fails.append(f"{name}: not refused")
            except Fail as e:
                if e.code != 1:
                    fails.append(f"{name}: exit {e.code}, want 1")
        # Independent review of #998 round 2: macros resolve include paths at the call site, and a
        # wrapper or re-export in any linked crate (class B too) hides one, so they are refused; Cargo
        # targets and build scripts are read from the parsed manifest; absolute links are refused.
        inc_case("a lib target under tests/ named with a literal string and ./ is followed", {"core/consensus/Cargo.toml": "[package]\nname = \"citrate-consensus\"\n[lib]\npath = './tests/lib.rs'\n", "core/consensus/tests/lib.rs": 'const K: &str = include_str!("../../../docs/k.txt");\n', **k}, True, {"docs/k.txt": "19\n"})
        for name, files, link in [
            ("an include wrapper macro in a linked class B crate is refused", {"core/storage/src/lib.rs": "#[macro_export]\nmacro_rules! inc { ($p:literal) => { include_str!($p) } }\n"}, None),
            ("an include macro re-exported by a linked class B crate is refused", {"core/storage/src/lib.rs": "pub use core::include_str as inc;\n"}, None),
            ("an include inside a class A macro body (resolved at the call site) is refused", {"core/consensus/src/lib.rs": '#[macro_export]\nmacro_rules! k { () => { include_str!("k.txt") } }\n', "core/consensus/src/k.txt": "x\n"}, None),
            ("a macro that declares mod $name is refused", {"node/src/genesis.rs": "macro_rules! m { ($n:ident) => { mod $n; } }\nm!(helper);\n", "node/src/genesis/helper.rs": "x\n"}, None),
            ("an OUT_DIR include whose build script (package.build) is not class A is refused", {"core/consensus/Cargo.toml": '[package]\nname = "citrate-consensus"\nbuild = "../../docs/b.rs"\n', "core/consensus/build.rs": "fn main() {}\n", "docs/b.rs": "fn main() {}\n", "core/consensus/src/lib.rs": 'include!(concat!(env!("OUT_DIR"), "/gen.rs"));\n'}, None),
            ("a macro that calls a metavariable as a macro ($m!) is refused", {"core/consensus/src/lib.rs": 'macro_rules! call { ($m:ident, $p:literal) => { $m!($p) } }\nconst K: &str = call!(include_str, "../../../docs/k.txt");\n', **k}, None),
            ("a raw-identifier macro name wrapping an include is refused", {"core/consensus/src/lib.rs": '#[macro_export]\nmacro_rules! r#k { () => { include_str!("k.txt") } }\n', "core/consensus/src/k.txt": "x\n"}, None),
            ("a Unicode macro name wrapping an include is refused", {"core/consensus/src/lib.rs": '#[macro_export]\nmacro_rules! k\u00e9 { () => { include_str!("k.txt") } }\n', "core/consensus/src/k.txt": "x\n"}, None),
            ("a macro body that declares a file module is refused", {"core/consensus/src/lib.rs": "#[macro_export]\nmacro_rules! mk { () => { mod helper; } }\n", "core/consensus/src/helper.rs": "x\n"}, None),
            ("a macro body with a path attribute is refused", {"core/storage/src/lib.rs": '#[macro_export]\nmacro_rules! mk { () => { #[path = "h.rs"] mod h; } }\n'}, None),
            ("a repeated metavariable path called as a macro is refused", {"core/consensus/src/lib.rs": 'macro_rules! call { ($($m:ident)::+ ; $p:literal) => { $($m)::+!($p) } }\nconst K: &str = call!(std::include_str; "../../../docs/k.txt");\n', **k}, None),
            ("an include name spliced from macro arguments is refused", {"core/consensus/src/lib.rs": 'macro_rules! j { ($a:tt, $b:tt, $c:tt) => { $a $b $c } }\nconst K: &str = j!(include_str, !, ("../../../docs/k.txt"));\n', **k}, None),
            ("an include name spliced through a class B macro is refused", {"core/storage/src/lib.rs": "#[macro_export]\nmacro_rules! j { ($a:tt, $b:tt, $c:tt) => { $a $b $c } }\n", "core/consensus/src/lib.rs": 'const K: &str = citrate_storage::j!(include_str, !, ("../../../docs/k.txt"));\n', **k}, None),
            ("a module spliced from macro arguments is refused", {"node/src/genesis.rs": "macro_rules! j { ($($t:tt)*) => { $($t)*; } }\nj!(mod helper);\n", "node/src/genesis/helper.rs": "x\n"}, None),
            ("a path attribute spliced from macro arguments is refused", {"core/consensus/src/lib.rs": 'macro_rules! j { ($($t:tt)*) => { $($t)* } }\nj!(#, [path = "../../../docs/k.rs"] mod m;);\n', "docs/k.rs": "x\n"}, None),
            ("paste in a linked crate is refused", {"core/consensus/src/lib.rs": 'paste::paste! { const K: &str = [<incl ude_str>]!("k.txt"); }\n'}, None),
            ("a #[cfg(test)] struct field does not hide a following include", {"core/consensus/src/lib.rs": 'pub const K: S = S { #[cfg(test)] a: 1, b: include_str!("../../../docs/none.txt") };\n'}, None),
            ("a #[cfg(test)] enum variant does not hide a following mod", {"node/src/genesis.rs": "pub enum E { #[cfg(test)] A, B }\nmod nowhere;\n"}, None),
            ("a macro body that wraps tokens in an inline mod is refused", {"core/storage/src/lib.rs": "#[macro_export]\nmacro_rules! wrap { ($($t:tt)*) => { mod inner { $($t)* } } }\n"}, None),
            ("a linked crate that depends on paste under another name is refused", {"core/consensus/Cargo.toml": '[package]\nname = "citrate-consensus"\n[dependencies]\np = { package = "paste", version = "1" }\n'}, None),
            ("a cfg(test) mod inside a macro call (attribute-stripping macro) is followed", {"core/consensus/src/lib.rs": 'macro_rules! strip { ($h:tt $a:tt $($rest:tt)*) => { $($rest)* } }\nstrip!(#[cfg(test)] mod t { pub const K: &str = include_str!("../../../docs/none.txt"); });\n'}, None),
            ("a cfg(test) file mod inside a macro call is followed", {"node/src/genesis.rs": "strip!(#[cfg(test)] mod nowhere;);\n"}, None),
            ("paste through workspace inheritance is refused", {"Cargo.toml": '[workspace]\n[workspace.dependencies]\np = { package = "paste", version = "1" }\n', "core/consensus/Cargo.toml": '[package]\nname = "citrate-consensus"\n[dependencies]\np = { workspace = true }\n'}, None),
            ("a build script that sets cfg(test) disables the cfg(test) skip", {"core/consensus/build.rs": 'fn main() { println!("cargo:rustc-cfg=test"); }\n', "core/consensus/src/lib.rs": '#[cfg(test)]\nmod t { const K: &str = include_str!("../../../docs/none.txt"); }\n'}, None),
            ("cargo config rustflags with --cfg test disable the cfg(test) skip", {".cargo/config.toml": '[build]\nrustflags = ["--cfg", "test"]\n', "core/consensus/src/lib.rs": '#[cfg(test)]\nmod t { const K: &str = include_str!("../../../docs/none.txt"); }\n'}, None),
            ("cargo config rustflags with --cfg=test disable the cfg(test) skip", {".cargo/config": '[target.x86_64-unknown-linux-gnu]\nrustflags = ["--cfg=test"]\n', "core/consensus/src/lib.rs": '#[cfg(test)]\nmod t { const K: &str = include_str!("../../../docs/none.txt"); }\n'}, None),
            ("literal-string rustflags with --cfg test disable the cfg(test) skip", {".cargo/config.toml": "[build]\nrustflags = ['--cfg', 'test']\n", "core/consensus/src/lib.rs": '#[cfg(test)]\nmod t { const K: &str = include_str!("../../../docs/none.txt"); }\n'}, None),
            ("string-form rustflags with --cfg test disable the cfg(test) skip", {".cargo/config.toml": '[build]\nrustflags = "--cfg test"\n', "core/consensus/src/lib.rs": '#[cfg(test)]\nmod t { const K: &str = include_str!("../../../docs/none.txt"); }\n'}, None),
            ("a build script that formats rustc-cfg disables the cfg(test) skip", {"core/consensus/build.rs": 'fn main() { println!("cargo:rustc-cfg={}", "test"); }\n', "core/consensus/src/lib.rs": '#[cfg(test)]\nmod t { const K: &str = include_str!("../../../docs/none.txt"); }\n'}, None),
            ("a package.build script with rustc-cfg disables the cfg(test) skip", {"core/consensus/Cargo.toml": '[package]\nname = "citrate-consensus"\nbuild = "mk.rs"\n', "core/consensus/mk.rs": 'fn main() { println!("cargo::rustc-cfg=test"); }\n', "core/consensus/src/lib.rs": '#[cfg(test)]\nmod t { const K: &str = include_str!("../../../docs/none.txt"); }\n'}, None),
            ("a cargo config naming a rustc wrapper is refused", {".cargo/config.toml": '[build]\nrustc-wrapper = "docs/w.sh"\n', "docs/w.sh": "exec \"$@\"\n"}, None),
            ("a cargo config naming a target linker is refused", {".cargo/config.toml": '[target.x86_64-unknown-linux-gnu]\nlinker = "docs/ld.sh"\n'}, None),
            ("a quoted rustc-wrapper key is refused", {".cargo/config.toml": '[build]\n"rustc-wrapper" = "docs/w.sh"\n'}, None),
            ("an inline build table with rustc is refused", {".cargo/config.toml": 'build = { rustc = "docs/w.sh" }\n'}, None),
            ("a dotted quoted build.rustc key is refused", {".cargo/config.toml": 'build."rustc" = "docs/w.sh"\n'}, None),
            ("a literal-quoted target linker key is refused", {".cargo/config.toml": "[target.x]\n'linker' = 'docs/ld.sh'\n"}, None),
            ("a host runner is refused", {".cargo/config.toml": '[host]\nrunner = "docs/r.sh"\n'}, None),
            ("an unparsable cargo config is refused", {".cargo/config.toml": "[build\n"}, None),
            ("an absolute symlink target is refused", {"core/consensus/src/lib.rs": 'const K: &str = include_str!("l/k.txt");\n', "core/consensus/src/tmp/k.txt": "decoy\n"}, ("core/consensus/src/l", "/tmp")),
        ]:
            run("checkout", "-q", base)
            rev = commit(files, name)
            if link:
                os.symlink(link[1], os.path.join(d, link[0]))
                run("add", "-A")
                run("commit", "-q", "-m", "link")
                rev = run("rev-parse", "HEAD")
            try:
                fp(rev)
                fails.append(f"{name}: not refused")
            except Fail as e:
                if e.code != 1:
                    fails.append(f"{name}: exit {e.code}, want 1")
        run("checkout", "-q", base)
        sub = commit({"core/consensus/src/lib.rs": 'const K: &str = include_str!("../../../vendor/x/k.txt");\n'}, "submodule include")
        run("update-index", "--add", "--cacheinfo", f"160000,{'a' * 40},vendor/x")
        run("commit", "-q", "-m", "gitlink")
        try:
            fp(run("rev-parse", "HEAD"))
            fails.append("an include into a submodule is refused: not refused")
        except Fail:
            pass
        run("checkout", "-q", last)

        head = fp(run("rev-parse", "HEAD"))

        def quiet(*argv):
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                try:
                    return main(list(argv))
                except SystemExit as e:
                    return e.code

        if quiet("--chain", d, "--rev", "0" * 40, "--json") != 3:
            fails.append("a missing rev exits 3")
        with tempfile.TemporaryDirectory(prefix="lq-src-fp-nogit-") as nogit:
            if quiet("--chain", nogit, "--rev", "0" * 40, "--json") != 1:
                fails.append("a checkout that is not a readable git repo exits 1 (fail closed), not the missing-rev 3")
        # Independent review (P2): a plain directory inside another repo is not that repo's checkout.
        nested = os.path.join(d, "nested-chain")
        os.makedirs(nested)
        if quiet("--chain", nested, "--rev", "0" * 40, "--json") != 1:
            fails.append("a --chain directory nested in another repo (not its own checkout) exits 1, not 3")
        if quiet("--chain", d, "--rev", "--output=x", "--json") != 2:
            fails.append("a rev that starts with '-' is a usage error (2)")
        if quiet("--chain", d, "--bogus") != 2:
            fails.append("a usage error exits 2, not the missing-rev code")
        if quiet("--chain", d, "--rev", "HEAD", "--base", base, "--require", "node") != 0:
            fails.append("--require node passes for a docs-only/bench-only delta")
        run("checkout", "-q", base)
        brev = commit({"core/storage/src/db/rocks_db.rs": "x\n"}, "b-only")
        if quiet("--chain", d, "--rev", brev, "--base", base, "--require", "rules") != 0:
            fails.append("--require rules passes for a class B delta")
        if quiet("--chain", d, "--rev", brev, "--base", base, "--require", "node") != 1:
            fails.append("--require node fails for a class B delta")
        c = compare(fp(brev), b)["changed"]
        if c != {"A": [], "B": ["core/storage/src/db/rocks_db.rs"], "none": []}:
            fails.append(f"compare names the changed class B file, got {c}")
        if head["files"]["lock_closure_packages"] != 5:
            fails.append(f"lock closure is citrate-node, citrate-consensus, citrate-storage, citrate-verify, serde; got {head['files']['lock_closure_packages']}")
        if head["promoted"] != ["crates/citrate-verify/"]:
            fails.append(f"the linked crate outside A and B is promoted to A, got {head['promoted']}")

    # Ordering and encoding: input order does not matter, and the format is pinned by a golden value.
    e = [(b"100644", b"1" * 40, b"z.rs"), (b"100755", b"2" * 40, "é/a.rs".encode())]
    p1, p2 = preimage("citrate-rules-src-v1", e, "1.96.0", "0x00"), preimage("citrate-rules-src-v1", e[::-1], "1.96.0", "0x00")
    want = (b"citrate-rules-src-v1\n100644 " + b"1" * 40 + b" z.rs\n100755 " + b"2" * 40 + " é/a.rs\n".encode()
            + b"toolchain=1.96.0\nlock=0x00\n")
    if p1 != p2 or p1 != want:
        fails.append("preimage is sorted by path bytes and encodes '<mode> <oid> <path>\\n' lines")

    # Partition: every path is exactly one class; A wins over B (node/src/genesis.rs is in both).
    is_a, is_b = load_classes(DEFAULT_MAP)
    for p, want_cls in [("node/src/genesis.rs", "A"), ("node/src/main.rs", "B"), ("node/src/finality_sync.rs", "A"),
                        ("core/storage/src/state/trie.rs", "A"), ("core/storage/src/fd_limit.rs", "B"),
                        ("Cargo.lock", "A"), ("tests/load/x.rs", "none"), ("core/consensusX/a.rs", "none"),
                        (".cargo/config.toml", "A"), (".cargo/config", "A"), ("node/.cargo/config.toml", "A"),
                        ("node/Cargo.toml", "A"), ("node/build.rs", "A"), ("scripts/genesis/r1007/inputs.r1007.env", "A"),
                        ("rust-toolchain", "A")]:
        if classify(p.encode(), is_a, is_b) != want_cls:
            fails.append(f"classify {p} is {want_cls}")

    for f in fails:
        print(f"FAIL {f}", file=sys.stderr)
    print(f"consensus-source-fingerprint self-test: {'FAILED' if fails else 'ok'} ({len(fails)} failures)")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
