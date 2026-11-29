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
compile time (include_str!, include_bytes!, include!, #[path], a symlink) is hashed as class A too
and listed in `included`; one outside the checkout, or a non-literal include, fails (exit 1). Cargo.lock is the one class A file not hashed by blob:
it is represented by lock_fp, so a lockfile move outside the node's dependency closure (a tool or
a test-only crate) is not a consensus change, and one inside it is. Paths are git's bytes, mode is
git's octal mode (a chmod +x moves the value), and submodule entries hash their commit id.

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
    r = subprocess.run(["git", "-C", chain, *args], capture_output=True)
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
    r = subprocess.run(["git", "-C", chain, "rev-parse", "--verify", "--quiet", f"{rev}^{{commit}}"], capture_output=True)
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
    r = subprocess.run(["git", "-C", chain, "show", f"{rev}:{path}"], capture_output=True)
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
    r = subprocess.run(["git", "-C", chain, "cat-file", "--batch"], input=b"".join(e[1] + b"\n" for e in tomls), capture_output=True)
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


# Code that reads another file at compile time. In class A that file is part of the rules.
INCLUDE_RE = re.compile(r"\b(include_str|include_bytes|include)!\s*\(")
PATH_ATTR_RE = re.compile(r"#\s*\[\s*path\s*=\s*")
LIT_RE = re.compile(r'\s*(?:r(#*)"(.*?)"\1|"((?:[^"\\]|\\.)*)")', re.S)
ENV_CONCAT_RE = re.compile(r'\s*concat!\s*\(\s*env!\s*\(\s*"(CARGO_MANIFEST_DIR|OUT_DIR)"\s*\)\s*,\s*"((?:[^"\\]|\\.)*)"\s*\)', re.S)
# Not linked into the node binary: integration tests, benches and examples of a crate.
NOT_LINKED = {"tests", "benches", "examples"}


def strip_comments(src):
    """Rust source with // and /* */ comments blanked (strings, raw strings and char literals kept)."""
    out, i, n = [], 0, len(src)
    while i < n:
        c = src[i]
        if src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if src.startswith("/*", i):
            depth, i = 1, i + 2
            while i < n and depth:
                if src.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif src.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
            out.append(" ")
            continue
        m = re.compile(r'r(#*)"').match(src, i) if c == "r" and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")) else None
        if m:
            end = src.find('"' + m.group(1), m.end())
            end = n if end < 0 else end + 1 + len(m.group(1))
            out.append(src[i:end])
            i = end
            continue
        if c == '"':
            j = i + 1
            while j < n and src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            out.append(src[i:j + 1])
            i = j + 1
            continue
        if c == "'":
            m = re.compile(r"'(?:\\.[^']*|[^'\\])'").match(src, i)
            if m:
                out.append(m.group(0))
                i = m.end()
                continue
        out.append(c)
        i += 1
    return "".join(out)


def include_targets(src):
    """[(kind, path or None, base)] for each include macro and #[path] in comment-free source: base
    is 'file' (relative to the file's directory), 'crate' (CARGO_MANIFEST_DIR) or 'out' (OUT_DIR).
    A macro whose argument is anything else is ('bad', text, None)."""
    out = []
    for m in INCLUDE_RE.finditer(src):
        rest = src[m.end():]
        lit = LIT_RE.match(rest)
        env = ENV_CONCAT_RE.match(rest)
        if lit and re.match(r"\s*\)", rest[lit.end():]):
            out.append((m.group(1), lit.group(2) if lit.group(2) is not None else lit.group(3), "file"))
        elif env and re.match(r"\s*\)", rest[env.end():]):
            out.append((m.group(1), env.group(2).lstrip("/"), "crate" if env.group(1) == "CARGO_MANIFEST_DIR" else "out"))
        else:
            out.append(("bad", rest[:60].strip(), None))
    for m in PATH_ATTR_RE.finditer(src):
        lit = LIT_RE.match(src, m.end())
        if not lit:
            out.append(("bad", src[m.end():m.end() + 60].strip(), None))
        else:
            out.append(("path", lit.group(2) if lit.group(2) is not None else lit.group(3), "file"))
    return out


def lint_includes(chain, rev, entries, cls, is_a):
    """Bring into class A every file class A code reads at compile time (include_str!, include_bytes!,
    include!, #[path], a symlink), transitively; refuse one outside the checkout or not a literal.
    Returns (included paths, missing paths). Mutates cls."""
    by = {e[2].decode("utf-8", "surrogateescape"): e for e in entries}
    norm = lambda p: os.path.normpath(p).replace(os.sep, "/")  # noqa: E731

    def inside(target, why):
        if target.startswith("/") or norm(target) in ("..", ".") or norm(target).startswith("../"):
            raise Fail(f"{why} points outside the checkout ({target}); refusing to fingerprint")
        return norm(target)

    def follow(p, why, depth=0):
        """The tree path p resolves to through symlinks in its own components."""
        if depth > 16:
            raise Fail(f"{why}: symlink loop at {p}")
        parts = p.split("/")
        for k in range(1, len(parts) + 1):
            pre = "/".join(parts[:k])
            e = by.get(pre)
            if e is not None and e[0] == b"120000":
                link = show(chain, rev, pre) or b""
                tgt = inside(posixpath_join(os.path.dirname(pre), link.decode("utf-8", "surrogateescape")), f"symlink {pre}")
                return follow("/".join([tgt] + parts[k:]), why, depth + 1)
        return p

    included, missing = set(), set()

    def bring(target, why, queue):
        t = follow(target, why)
        under = [q for q in by if q == t or q.startswith(t + "/")]
        if not under:
            missing.add(t)
            return
        for q in under:
            if by[q][0] == b"120000":
                bring(q, f"symlink {q}", queue)
                continue
            qb = q.encode("utf-8", "surrogateescape")
            if cls.get(qb) != "A":
                cls[qb] = "A"
                included.add(q)
                if q.endswith(".rs"):
                    queue.append(q)

    def crate_dir(p):
        d = os.path.dirname(p)
        while True:
            if (d + "/Cargo.toml" if d else "Cargo.toml") in by:
                return d
            if not d:
                raise Fail(f"{p}: no Cargo.toml above it for CARGO_MANIFEST_DIR")
            d = os.path.dirname(d)

    queue = sorted(p for p, e in by.items() if p.endswith(".rs") and e[0] != b"120000" and cls[e[2]] == "A"
                   and not NOT_LINKED.intersection(p.split("/")[:-1]))
    # A symlink inside class A (or one that stands where a class A directory would be).
    for p, e in sorted(by.items()):
        if e[0] == b"120000" and (is_a(p) or is_a(p + "/")):
            cls[e[2]] = "A"
            link = (show(chain, rev, p) or b"").decode("utf-8", "surrogateescape")
            bring(inside(posixpath_join(os.path.dirname(p), link), f"symlink {p}"), f"symlink {p}", queue)
    seen = set()
    while queue:
        f = queue.pop()
        if f in seen:
            continue
        seen.add(f)
        raw = show(chain, rev, f)
        if raw is None:
            continue
        for kind, arg, base in include_targets(strip_comments(raw.decode("utf-8", "replace"))):
            why = f"{f}: {kind}"
            if kind == "bad":
                raise Fail(f"{why}! with an argument that is not a literal path ({arg!r}); refusing to fingerprint")
            if base == "out":
                b = crate_dir(f)
                build = (b + "/build.rs") if b else "build.rs"
                if build not in by or cls[by[build][2]] != "A":
                    raise Fail(f"{why}! reads OUT_DIR, but {build} (which writes it) is not class A")
                continue
            if arg.startswith("/"):
                raise Fail(f"{why} uses an absolute path ({arg}); refusing to fingerprint")
            root = crate_dir(f) if base == "crate" else os.path.dirname(f)
            target = inside(posixpath_join(root, arg), why)
            if kind == "path":
                # A #[path] in a non-mod file may resolve beside it or in its module directory.
                stem = os.path.join(os.path.dirname(f), os.path.splitext(os.path.basename(f))[0])
                alt = norm(posixpath_join(stem, arg))
                if alt != target and not alt.startswith("../") and any(q == alt for q in by):
                    bring(alt, why, queue)
            bring(target, why, queue)
    return sorted(included), sorted(missing - set(by))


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
    included, include_missing = lint_includes(chain, full, entries, cls, is_a)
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
        "include_missing": include_missing,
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


def self_test():
    env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}
    fails = []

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
