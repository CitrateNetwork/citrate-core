#!/usr/bin/env python3
r"""Keep the RUSTSEC-2026-0620 audit ignore honest (curve25519-dalek < 5.1.0).

The advisory is a scalar multiplication bug in curve25519-dalek's AVX-512
(IFMA) backend, fixed in 5.1.0. The audit step ignores it, and this check
fails CI when the reason for that ignore stops being true:

1. lockfile: a curve25519-dalek row below 5.1.0 that is not on the 4.x line
   (5.0.x selects the AVX-512 backend from target features, not only from a
   nightly compiler: bump it to 5.1.0, never accept it); or no 4.x row at all
   (the acceptance is stale: delete the ignore, and this check with it);
2. toolchain: a workflow `toolchain:` or `RUSTUP_TOOLCHAIN`, the release
   config's toolchain.rust, a rust-toolchain.toml channel or a legacy
   rust-toolchain file's first line that is not an exact stable 1.N.M (rustup
   prefers the legacy file when both exist), or a build file that names a
   nightly or beta toolchain (`+nightly`, `toolchain: nightly`,
   `channel = "nightly..."`, `RUSTUP_TOOLCHAIN=nightly`, `rustup default |
   override set | run | toolchain install nightly`), or stores a nightly or
   beta name in a variable. A toolchain chosen through a variable (`cargo
   "+$X"`, `rustup toolchain install "$X"`, `RUSTUP_TOOLCHAIN="$X"`, a
   `toolchain:` input from `${{ env.X }}` or `${{ matrix.X }}`) is resolved
   from every definition of X in the same file and each value must be an
   exact stable 1.N.M; a value from a command, a loop, `read`, a default
   expansion, `${{ inputs | vars | secrets }}` or nowhere is refused. The
   release build script's two reads of release/components.json resolve to
   the manifest's toolchain.rust and component build.toolchain values;
3. flags: a build file that sets `curve25519_dalek_backend` to simd, avx512
   or unstable_avx512, names `avx512ifma` or `avx512vl`, sets
   `target-cpu=native`, sets RUSTC_BOOTSTRAP, forces `--cfg nightly`, or
   takes RUSTFLAGS, RUSTC_BOOTSTRAP or RUSTUP_TOOLCHAIN from a `${{ }}`
   expression the guard cannot read. Matching runs on the whole file after
   decoding \x1f / \037 / \u001f / \^_ / \t / \n escapes and escaped quotes,
   so a flag split over lines (a TOML array, a YAML list, a heredoc) or over
   an encoded separator (CARGO_ENCODED_RUSTFLAGS) still matches. Build
   files: everything under .github/ (workflows and actions), scripts/,
   deploy/ and release/*.json, and anywhere: Dockerfile*, Makefile*, *.mk,
   justfile, *.sh, *.bash, *.ps1, .env*, *.env, .envrc, Cargo.toml, build.rs,
   package.json, .cargo/config*, rust-toolchain*. Tests, fixtures, this script and the probe
   are not scanned. A scanned file that is not UTF-8 fails;
4. fail closed: `git ls-files` fails, or its list is blind (Cargo.lock or
   .github/workflows/ci.yml not in it);
5. today is after EXPIRES (decide again; do not renew by reflex).

Verified 2026-11-29 against the curve25519-dalek 4.1.3 source (crates.io
registry copy, checksum 97fb8b7c...) and by building it on citrate-core's
stable toolchain:

- Cargo.lock holds one curve25519-dalek, 4.1.3. Its only user is
  ed25519-dalek 2.2.0, which citrate-core uses directly and through
  citrate-wallet-core at the pinned citrate-chain rev. The backend is chosen
  per build of the crate, not per user, so the user is not part of the check.
- In 4.1.3 every AVX-512 code path is behind cfg(nightly): the
  backend::vector::ifma module, and each spec_avx512ifma_avx512vl dispatch
  in src/backend/mod.rs and src/backend/vector/scalar_mul/*.rs. build.rs
  sets cfg(nightly) only when rustc reports the nightly channel. On x86_64
  the default backend is "simd", which without cfg(nightly) is AVX2 only.
- Built on stable 1.98.1 (2026-11-29, citrate-core-linux-build): the default
  build has no cfg(nightly); RUSTFLAGS="--cfg nightly" alone fails with
  E0554 (the crate's #![feature] lines are refused on stable); the same
  flags with RUSTC_BOOTSTRAP=1 build, with the AVX-512 code compiled in.
  So a stable toolchain is not enough on its own: the guard also refuses
  RUSTC_BOOTSTRAP and a forced nightly cfg.
- No compatible upgrade: 5.1.0 needs ed25519-dalek 3.0 (curve25519-dalek
  ^5.0.0, a semver-major API move), and citrate-wallet-core at the pinned
  citrate-chain rev still uses ed25519-dalek 2.2. The 4.1.3 entry leaves the
  lock only when citrate-chain and citrate-core move to ed25519-dalek 3
  together (tracking issue: see the ci.yml comment).

scripts/build-component.sh drops a caller's RUSTFLAGS (target-cpu=native
among them) from reproducible sidecar builds, and build-component.test.mjs
asserts it; that test is outside the scan and agrees with rule 3.

One exemption (lead decision 2026-11-30, core #1349): cargo-fuzz needs a
nightly compiler, so .github/workflows/acp-fuzz.yml may use a date-pinned
nightly set through a variable. It holds only while
crates/citrate-acp-host/fuzz/Cargo.lock (that crate's own build graph) is
tracked and has no curve25519-dalek row, which is checked whenever the
workflow exists, so the lock gaining one always fails; only while each job's
last toolchain: input (the one the toolchain action leaves as the default)
is an exact stable, so a cargo call the scan cannot see builds on stable;
and only while every cargo call in the file names its toolchain, every cd or working-directory is
the fuzz crate, nothing points cargo at another manifest or config, each
nightly call follows the cd in its run block, and nothing else can start a
build on the nightly (no RUSTUP_TOOLCHAIN, no local action, no repo script,
shell or build tool, no env -C or -S, no command named by a variable or a
substitution, no cargo-* binary run directly, in a run block), the file uses only
actions/checkout, dtolnay/rust-toolchain and actions/upload-artifact, and its YAML keeps to block
style with plain keys (a flow mapping, quoted key, anchor, alias, merge key or tag fails closed). Every other finding in the file
stands, and no other file can use it.

Deliberate obfuscation (a name split across string concatenation, a value
built by string operations) is out of scope for this text check. The second
layer, scripts/probe-dalek-backend.py, builds the crate with the job's real
toolchain, config and environment and fails if the IFMA backend is in it.

Usage: check-dalek-avx512.py [--lock Cargo.lock] [--root .] [--self-test]
"""
import argparse
import json
import re
import shlex
import subprocess
import sys
import tomllib
from datetime import date, timedelta
from pathlib import Path

ADVISORY = "RUSTSEC-2026-0620"
EXPIRES = date(2027, 2, 28)
FIXED = (5, 1, 0, 1)  # 5.1.0 itself; 5.1.0-rc.N is below it
ALLOWED_LINE = 4

SELF = "scripts/check-dalek-avx512.py"
PROBE = "scripts/probe-dalek-backend.py"  # forces the backend on in its self-test, by design

SEP = r"""[\s"',\[\]\\=-]*"""
REFUSED = [
    ("RUSTC_BOOTSTRAP", re.compile(r"RUSTC_BOOTSTRAP")),
    ("cfg(nightly) from a build script", re.compile(r"rustc-cfg" + SEP + r"nightly\b")),
    ("a rustc override (RUSTC, a rustc wrapper, [build] rustc)", re.compile(
        r"(?:^|[^\w])(?:RUSTC|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|CARGO_BUILD_RUSTC|CARGO_BUILD_RUSTC_WRAPPER"
        r"|CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER)\s*[:=]|^\s*rustc(?:-wrapper|-workspace-wrapper)?\s*=", re.MULTILINE)),
    ("--cfg nightly", re.compile(r"--cfg" + SEP + r"nightly\b")),
    ("curve25519_dalek_backend = simd/avx512", re.compile(
        r"curve25519_dalek_backend" + SEP + r"(?:simd|avx512|unstable_avx512)\b")),
    ("an AVX-512 target feature", re.compile(r"avx512(?:ifma|vl)", re.IGNORECASE)),
    ("target-cpu=native", re.compile(r"target-cpu" + SEP + r"native\b")),
    ("a nightly or beta toolchain", re.compile(
        r"""\+(?:[0-9.]+-)?(?:nightly|beta)\b|rust-toolchain@(?:nightly|beta)|toolchain:\s*["']?(?:nightly|beta)"""
        r"""|RUSTUP_TOOLCHAIN\s*[:=]\s*["']?(?:nightly|beta)|channel\s*=\s*["'](?:nightly|beta)"""
        # Options may come first (`--profile minimal`); a trailing comment never counts.
        r"""|rustup\s+(?:default|override\s+set|run|toolchain\s+install|install)\b[^\n#]*?["']?\b(?:nightly|beta)\b""")),
    ("a build variable from an expression the guard cannot read", re.compile(
        r"""(?:RUSTFLAGS|RUSTC_BOOTSTRAP|RUSTUP_TOOLCHAIN)\w*\s*[:=][^\n]*\$\{\{""")),
]
ESCAPES = re.compile(r"\\(?:x1[fF]|037|u001[fF]|\^_|t|n)")
NUMBERED = re.compile(r"^1\.\d+\.\d+$")
WORKFLOW_TOOLCHAIN = re.compile(r"""^\s*(?:toolchain|RUSTUP_TOOLCHAIN)\s*:\s*["']?([^"'\s#]+)""")
TOOLCHAIN_CHANNEL = re.compile(r"""^\s*channel\s*=\s*["']([^"']+)["']""")
MUST_SEE = ("Cargo.lock", ".github/workflows/ci.yml")

# The one nightly exemption (lead decision 2026-11-30, core #1349): cargo-fuzz needs a nightly
# compiler. It covers this workflow file only, only date-pinned nightly cargo calls that run inside
# the fuzz crate, and only while that crate's own Cargo.lock (its build graph) has no
# curve25519-dalek at all. Any other finding in the file is never waived.
EXEMPT_WORKFLOW = ".github/workflows/acp-fuzz.yml"
EXEMPT_CRATE = "crates/citrate-acp-host/fuzz"
EXEMPT_LOCK = EXEMPT_CRATE + "/Cargo.lock"
PINNED_NIGHTLY = re.compile(r"^nightly-\d{4}-\d{2}-\d{2}$")
# The only actions the exempt workflow may use (review R2): another toolchain action could set the
# job's default toolchain through an input the guard does not read.
EXEMPT_ACTIONS = ("actions/checkout", "dtolnay/rust-toolchain", "actions/upload-artifact")
# Review R1b (#1349 @76cb18be): dtolnay/rust-toolchain pinned to the sha of one of its channel
# branches (nightly, beta) installs that channel when the step names no toolchain. In the exempt
# workflow every dtolnay step is pinned to the reviewed commit ci.yml uses and names its toolchain.
EXEMPT_TOOLCHAIN_ACTION_SHAS = ("6bed0761d98439e5a578e2877258200ad565ba87",)

# Reads of the release manifest's toolchain (a component's build.toolchain, else toolchain.rust) by
# the release build script. Exactly these assignments, in exactly this file, resolve to the
# manifest's values, and check_text requires every one of those to be an exact stable 1.N.M.
MANIFEST = "release/components.json"
MANIFEST_READS = {
    "scripts/build-component.sh": ('$(field_or_empty build.toolchain)', '$("${PINS[@]}" field - toolchain.rust)'),
    "scripts/release/linux-x86_64-build.sh": ('$(node scripts/component-pins.mjs field - toolchain.rust)',),
}
MANIFEST_VALUE = "@" + MANIFEST

# Toolchains chosen through a variable: the reference is resolved from the definitions in the same
# file (every one of them; a value from elsewhere, a command, a loop, `read` or a default expansion
# cannot be resolved and is refused).
EXPR_REF = re.compile(r"^\$\{\{\s*(?:env|matrix)\.([A-Za-z_][\w-]*)\s*\}\}$")
SHELL_REF = re.compile(r"^\$(?:([A-Za-z_]\w*)|\{([A-Za-z_]\w*)\})$")
EXPR = re.compile(r"\$\{\{.*?\}\}")
# Review R2 (#1349 @1cbf926c): outside run blocks the exempt workflow is an ALLOWLIST of YAML line
# shapes the line reader sees completely: `key:`, `key: value`, `- key: value` and `- value`, with a
# plain key and a value that starts on that line as a quoted string, a plain scalar (no YAML indicator
# first: no block scalar, anchor, alias, tag, flow mapping, complex key) or a one-line flow sequence
# of plain items. Expressions are replaced by `x` first. Anything else fails closed.
_PLAIN_KEY = r"[A-Za-z_][A-Za-z0-9_-]*"
_VALUE = (r"""(?:"[^"\\]*"|'[^']*'|\[[^\[\]{}&*!|>]*\]|[^\s"'|>&*!{}\[\]?:#@`%,-][^{}]*?)""")
_KEY_LINE = re.compile(rf"^\s*(?:-\s+)?{_PLAIN_KEY}\s*:(?:\s+{_VALUE})?\s*$")
_ITEM_LINE = re.compile(rf"^\s*-\s+{_VALUE}\s*$")


class _YamlLine:
    """match(line): the line is one of the allowed shapes (see above)."""

    @staticmethod
    def match(line: str) -> bool:
        return bool(_KEY_LINE.match(line) or _ITEM_LINE.match(line))


YAML_LINE = _YamlLine()
# In the exempt workflow nothing else may start a build: these programs (and any path to a script)
# could run cargo on the nightly default without the checked `cargo +<toolchain>` form.
OTHER_PROGRAMS = ("bash", "sh", "zsh", "dash", "ksh", "fish", "pwsh", "make", "gmake", "just", "cmake", "ninja",
                  "npm", "npx", "pnpm", "yarn", "bun", "node", "deno", "python", "python3", "perl", "ruby",
                  "xargs", "eval", "exec", "source", ".", "sudo", "docker", "podman", "cross", "rustup")
RUSTUP_VALUE_OPTS = ("--profile", "-c", "--component", "-t", "--target", "--path")
SHELL_SEPS = (";", "&&", "||", "|", "&", "then", "do")
TOOLCHAIN_INPUT = re.compile(r"""^\s*(?:-\s+)?toolchain\s*:\s*(.*?)\s*$""")
RUSTUP_TOOLCHAIN_SHELL = re.compile(r"""(?:^|[\s;&|("'])RUSTUP_TOOLCHAIN=("[^"]*"|'[^']*'|[^\s;&|)]*)""")
# A nightly or beta name parked in a variable (it may be used from another file).
STORED_NIGHTLY = re.compile(
    r"""(?:^|[\s;&|("'])(?:export\s+)?["']?[A-Za-z_][\w-]*["']?\s*[:=]\s*"""
    r"""(?:\[(?:\s*["']?[A-Za-z0-9][\w.-]*["']?\s*,)*\s*)?["']?((?:[0-9.]+-)?(?:nightly|beta)(?:-[\w.-]*)?)(?=["'\s,\]]|$)""")


def logical_lines(text: str) -> list[tuple[int, str]]:
    """(first line number, line) with `#` comments dropped and backslash continuations joined."""
    out, buf, start = [], "", 0
    for n, line in enumerate(uncommented(text).splitlines(), 1):
        if not buf:
            start = n
        if line.endswith("\\"):
            buf += line[:-1] + " "
            continue
        out.append((start, buf + line))
        buf = ""
    if buf:
        out.append((start, buf))
    return out


def tokens(line: str) -> tuple[list[str], dict[str, str]]:
    """Shell-like words of one line; each ${{ }} expression becomes one $__EXPRn__ word."""
    exprs: dict[str, str] = {}

    def keep(m: re.Match) -> str:
        key = f"$__EXPR{len(exprs)}__"
        exprs[key] = m.group(0)
        return key

    line = EXPR.sub(keep, line)
    try:
        lexer = shlex.shlex(line, posix=True, punctuation_chars=";&|()")
        lexer.whitespace_split = True
        words = list(lexer)
    except ValueError:
        words = [w.strip("\"'") for w in line.split()]
    return words, exprs


# Shell words after which the next word is a command.
COMMAND_STARTS = (";", "&&", "||", "|", "&", "(", ")", "!", "{", "}", "if", "then", "else", "elif", "do",
                  "while", "until", "time", "nohup", "command", "nice")
ENV_VALUE_OPTS = ("-u", "--unset")


def commands(words: list[str]) -> list[tuple[str, str]]:
    """(word, problem) for each command word the exempt workflow cannot check: one named by a
    variable or a substitution, a cargo-* binary run directly, or env changing the directory or
    splitting a string into a command."""
    out = []
    at_command = True
    i = 0
    while i < len(words):
        w = words[i]
        if w in COMMAND_STARTS:
            at_command = True
        elif at_command and re.match(r"^[A-Za-z_]\w*=", w):
            pass  # an assignment before the command
        elif at_command and w.rsplit("/", 1)[-1] == "env":
            while i + 1 < len(words) and (words[i + 1].startswith("-") or re.match(r"^[A-Za-z_]\w*=", words[i + 1])):
                i += 1
                opt = words[i]
                if opt in ("-C",) or opt.startswith(("--chdir", "-C")):
                    out.append((opt, "env -C changes the directory"))
                elif opt in ("-S",) or opt.startswith(("--split-string", "-S")):
                    out.append((opt, "env -S runs a command the guard cannot read"))
                elif opt in ENV_VALUE_OPTS:
                    i += 1
        elif at_command:
            at_command = False
            if "$" in w or "`" in w:
                out.append((w, "a command named by a variable or a substitution"))
            elif w.rsplit("/", 1)[-1].startswith("cargo-"):
                out.append((w, "a cargo-* binary run directly picks the job's default toolchain"))
        i += 1
    return out


def last_toolchains(text: str) -> list[tuple[str, int, str]]:
    """(job, line, toolchain) of the last `toolchain:` input in each job of a workflow."""
    lines = uncommented(text).splitlines()
    jobs_at = next((i for i, l in enumerate(lines) if re.match(r"^jobs\s*:\s*$", l)), None)
    out: dict[str, tuple[int, str]] = {}
    job, indent = "(workflow)", None
    for i, line in enumerate(lines):
        if jobs_at is not None and i > jobs_at and line.strip():
            col = len(line) - len(line.lstrip())
            if indent is None:
                indent = col
            head = re.match(r"^\s*([A-Za-z_][\w-]*)\s*:\s*$", line)
            if col == indent and head:
                job = head.group(1)
        m = TOOLCHAIN_INPUT.match(line)
        if m:
            out[job] = (i + 1, m.group(1).strip("\"'"))
    return [(j, n, v) for j, (n, v) in out.items()]


def definitions(name: str, text: str, reads: tuple[str, ...] = ()) -> list[str] | None:
    """Every value the file assigns to `name` (YAML key or shell assignment), or None when one of
    its assignments cannot be read (a block mapping, a command, read, a loop) or there is none."""
    lines = uncommented(text).splitlines()
    yaml_def = re.compile(r"""^(\s*)(?:-\s+)?["']?""" + re.escape(name) + r"""["']?\s*:(?:\s+(.*?))?\s*$""")
    shell_def = re.compile(r"""(?:^|[\s;&|("'`])(?:export\s+|local\s+|readonly\s+|declare\s+(?:-\w+\s+)*)?"""
                           + re.escape(name) + r"""=("[^"]*"|'[^']*'|[^\s;&|)]*)""")
    unknown = re.compile(r"""\bread\b[^\n;|&]*\b""" + re.escape(name) + r"""\b|\bfor\s+""" + re.escape(name)
                         + r"""\s+in\b|\b(?:getopts|printf\s+-v|declare\s+-n|mapfile|readarray)\b[^\n;|&]*\b"""
                         + re.escape(name) + r"""\b""")
    values: list[str] = []
    for i, line in enumerate(lines):
        if unknown.search(line):
            return None
        for expr in reads:
            read = re.compile(r"""(?:^|[\s;&|(])""" + re.escape(name) + '="' + re.escape(expr) + '"')
            if read.search(line):
                values.append(MANIFEST_VALUE)
                line = read.sub(" ", line)
        m = yaml_def.match(line)
        if m:
            indent, value = len(m.group(1)), (m.group(2) or "")
            if not value:
                items = []
                for nxt in lines[i + 1:]:
                    if not nxt.strip():
                        continue
                    if len(nxt) - len(nxt.lstrip()) <= indent:
                        break
                    item = re.match(r"^\s*-\s+(.*?)\s*$", nxt)
                    if not item:
                        return None  # a mapping, not a value
                    items.append(item.group(1))
                if not items:
                    return None
                values += [v.strip("\"'") for v in items]
            elif value.startswith("["):
                if not value.endswith("]"):
                    return None
                values += [v.strip().strip("\"'") for v in value[1:-1].split(",") if v.strip()]
            elif value[0] in "|>{&*!":
                return None
            else:
                values.append(value.strip("\"'"))
        for m in shell_def.finditer(line):
            values.append(m.group(1).strip("\"'"))
    return values or None


def resolve(ref: str, text: str, depth: int = 0, reads: tuple[str, ...] = (),
            manifest: list[str] | None = None) -> list[str] | None:
    """The values a toolchain reference can take in this file, or None when it cannot be resolved."""
    m = EXPR_REF.match(ref) or SHELL_REF.match(ref)
    if not m or depth > 5:
        return None
    values = definitions(next(g for g in m.groups() if g), text, reads)
    if values is None:
        return None
    out: list[str] = []
    for v in values:
        if v == MANIFEST_VALUE:
            if manifest is None:
                return None
            out += manifest
        elif "$" in v or "`" in v:
            sub = resolve(v, text, depth + 1, reads, manifest)
            if sub is None:
                return None
            out += sub
        else:
            out.append(v)
    return out


def toolchain_refs(path: str, text: str) -> list[tuple[int, str]]:
    """(line, reference) for every toolchain chosen through a variable: cargo/rustc/rustdoc +X,
    rustup default|run|install|toolchain install|override set X, RUSTUP_TOOLCHAIN=X, and a
    workflow's `toolchain:` input."""
    refs: list[tuple[int, str]] = []
    for n, line in logical_lines(text):
        if path.startswith(".github/"):
            m = TOOLCHAIN_INPUT.match(line)
            if m and "$" in m.group(1):
                refs.append((n, m.group(1).strip("\"'")))
        for m in RUSTUP_TOOLCHAIN_SHELL.finditer(line):
            if "$" in m.group(1):
                refs.append((n, m.group(1).strip("\"'")))
        words, exprs = tokens(line)
        for i, w in enumerate(words):
            base = w.rsplit("/", 1)[-1]
            picked: list[str] = []
            if (base in ("cargo", "rustc", "rustdoc") or "$" in w) and i + 1 < len(words) and words[i + 1].startswith("+"):
                picked = [words[i + 1][1:]]
            elif base == "rustup":
                rest = words[i + 1:]
                while rest and rest[0].startswith("-"):
                    rest = rest[1:]
                sub = rest[:2]
                if sub[:1] in (["default"], ["run"], ["install"]):
                    many, rest = sub[0] == "install", rest[1:]
                elif sub in (["toolchain", "install"], ["override", "set"]):
                    many, rest = sub[0] == "toolchain", rest[2:]
                else:
                    continue
                skip = False
                for x in rest:
                    if x in SHELL_SEPS:
                        break
                    if skip:
                        skip = False
                        continue
                    if x.startswith("-"):
                        skip = x in RUSTUP_VALUE_OPTS
                        continue
                    picked.append(x)
                    if not many:
                        break
            for p in picked:
                if "$" in p:
                    refs.append((n, _unexpr(p, exprs)))
    return refs


def _unexpr(word: str, exprs: dict[str, str]) -> str:
    for key, expr in exprs.items():
        word = word.replace(key, expr)
    return word


# A toolchain variable the same shell code checks right before it is used:
#   [[ "$X" =~ ^1\.[0-9]+\.[0-9]+$ ]] || { echo "..."; exit 1; }
# at the start of a line, with only `;`-separated commands in the group and one of them `exit`, so
# the script stops on anything that is not an exact stable 1.N.M. Between that line and the use,
# nothing may assign X (or read it, loop over it, or define it as a YAML key), in a workflow
# both lines are in the same `run:` block, and the check must run before the use: no block that
# holds the check closes or branches before it (fi, done, esac, } or ), else/elif, a case arm
# separator), and the use is not inside a function body ([`_runs_before`]). Only these regex spellings count: each matches exactly
# what NUMBERED matches.
VALIDATORS = (r"^1\.[0-9]+\.[0-9]+$", r"^1\.\d+\.\d+$")
RUN_BLOCK = re.compile(r"""^\s*(?:-\s+)?run\s*:""")


def _always_exits(rest: str) -> bool:
    """Whether the command after `||` always ends the script: `exit [N]`, or a `{ ...; }` group of
    plain `;`-separated commands one of which is `exit [N]`."""
    rest = rest.strip()
    if rest.startswith("{"):
        if not rest.endswith("}"):
            return False
        body = rest[1:-1]
        if re.search(r"&&|\|\||\||[{}()`<>]|\$\(", body):
            return False
        cmds = [c.strip() for c in body.split(";") if c.strip()]
        return any(re.fullmatch(r"exit(?:\s+\d+)?", c) for c in cmds)
    return re.fullmatch(r"exit(?:\s+\d+)?\s*;?", rest) is not None


# Shell block structure between a check and its use (REVIEWER-T on #1641, review 6272368215).
BLOCK_OPEN = {"if": "fi", "case": "esac", "for": "done", "while": "done", "until": "done", "select": "done",
              "{": "}", "(": ")"}
BLOCK_CLOSE = {"fi", "esac", "done", "}", ")"}
ARM_SEPARATORS = {";;", ";&", ";;&"}


def _operators(words: list[str]) -> list[str]:
    """shlex joins adjacent punctuation (`();`, `);;`): split each such run into shell operators."""
    out: list[str] = []
    for w in words:
        if not w or any(ch not in ";&|()" for ch in w):
            out.append(w)
            continue
        while w:
            op = next((o for o in (";;&", ";;", ";&", "&&", "||", "|&") if w.startswith(o)), w[0])
            out.append(op)
            w = w[len(op):]
    return out


def _runs_before(between: list[str], use_line: str, var: str) -> bool:
    """Whether a check right before the shell code `between` runs before the use on `use_line` (read
    up to the first word that names `var`, a regex for the variable). Fails closed: False when
    anything closes or splits a block that was open at the check (fi, done, esac, a closing } or ),
    else/elif, a case arm separator), when the use is inside a function body, or when a block is
    closed by the wrong keyword."""
    stack: list[tuple[str, bool]] = []  # (closing word, is a function body)
    func_next = False
    for k, line in enumerate(between + [use_line]):
        words = _operators(tokens(line)[0])
        if k == len(between):
            at = next((i for i, w in enumerate(words) if re.search(var, w)), None)
            if at is None:
                return False
            words = words[:at]
        skip = False
        for i, w in enumerate(words):
            if skip:
                skip = False
                continue
            top = stack[-1][0] if stack else None
            if top == "esac" and w in ("(", ")"):
                continue  # a case pattern
            if w in ARM_SEPARATORS:
                if top != "esac":
                    return False
                continue
            if w in ("else", "elif"):
                if top != "fi":
                    return False
                continue
            if w == "function":
                func_next = True
                continue
            if w == "(" and i + 1 < len(words) and words[i + 1] == ")":
                func_next, skip = True, True  # name ( ) { ... }: a function body follows
                continue
            if w in BLOCK_OPEN:
                stack.append((BLOCK_OPEN[w], func_next and w in ("{", "(")))
                if w in ("{", "("):
                    func_next = False
                continue
            if w in BLOCK_CLOSE:
                if not stack or stack[-1][0] != w:
                    return False
                stack.pop()
    return not any(is_func for _, is_func in stack)


def validated(path: str, text: str, n: int, ref: str) -> bool:
    """Whether the shell variable `ref` used on logical line `n` is checked to be an exact stable
    1.N.M (and stops the script otherwise) earlier in the same block, with no assignment between."""
    m = SHELL_REF.match(ref)
    if not m:
        return False
    name = next(g for g in m.groups() if g)
    lines = logical_lines(text)
    use = next((i for i, (k, _) in enumerate(lines) if k == n), None)
    if use is None:
        return False
    var = r"\$(?:" + re.escape(name) + r"|\{" + re.escape(name) + r"\})"
    check = re.compile(r"""^\s*\[\[\s+"?""" + var + r""""?\s+=~\s+(\S+)\s+\]\]\s*\|\|(.*)$""")
    assign = re.compile(r"""(?:^|[\s;&|("'`])(?:export\s+|local\s+|readonly\s+|declare\s+(?:-\w+\s+)*)?"""
                        + re.escape(name) + r"""\+?=""")
    yaml_key = re.compile(r"""^\s*(?:-\s+)?["']?""" + re.escape(name) + r"""["']?\s*:""")
    other = re.compile(r"""\b(?:read|for|getopts|printf\s+-v|declare\s+-n|mapfile|readarray|unset)\b[^\n;|&]*\b"""
                       + re.escape(name) + r"""\b""")
    if assign.search(lines[use][1]):
        return False
    for j in range(use - 1, -1, -1):
        line = lines[j][1]
        c = check.match(line)
        if c:
            if not (c.group(1) in VALIDATORS and _always_exits(c.group(2))):
                return False
            return _runs_before([l for _, l in lines[j + 1:use]], lines[use][1], var)
        if assign.search(line) or yaml_key.match(line) or other.search(line):
            return False
        if path.startswith(".github/") and RUN_BLOCK.match(line):
            return False
    return False


def toolchain_findings(path: str, text: str, manifest: list[str] | None = None) -> list[tuple[str, bool]]:
    """(message, waivable) for each toolchain chosen through a variable that is not an exact stable
    1.N.M. Waivable means every bad value is a date-pinned nightly (only the exemption uses it)."""
    out = []
    for n, ref in toolchain_refs(path, text):
        values = resolve(ref, text, reads=MANIFEST_READS.get(path, ()), manifest=manifest)
        if values is None and validated(path, text, n, ref):
            continue
        if values is None:
            out.append((f"{path}:{n}: Rust toolchain '{ref}' comes from a variable the guard cannot resolve "
                        f"to an exact stable 1.N.M ({ADVISORY})", False))
            continue
        bad = sorted({v for v in values if not NUMBERED.match(v)})
        if bad:
            out.append((f"{path}:{n}: Rust toolchain '{ref}' resolves to {', '.join(repr(v) for v in bad)}, "
                        f"not an exact stable 1.N.M ({ADVISORY})", all(PINNED_NIGHTLY.match(v) for v in bad)))
    return out


def vtuple(v: str) -> tuple[int, ...]:
    """(major, minor, patch, release): a pre-release (5.1.0-rc.1) sorts before its release."""
    core = v.split("+")[0]
    nums = tuple(int(p) for p in core.split("-")[0].split(".")[:3])
    return nums + ((0,) if "-" in core else (1,))


def check_lock(lock: dict, today: date) -> list[str]:
    """Return the Cargo.lock failures (empty list = pass)."""
    pkgs = lock.get("package", [])
    versions = [p["version"] for p in pkgs if p.get("name") == "curve25519-dalek"]
    old = {v for v in versions if vtuple(v) < FIXED}
    errors = []
    if today > EXPIRES:
        errors.append(f"the {ADVISORY} ignore expired on {EXPIRES}: decide again")
    if not old:
        errors.append(
            f"no curve25519-dalek below 5.1.0 in Cargo.lock: "
            f"the {ADVISORY} ignore is stale, remove it and this check"
        )
        return errors
    for v in sorted(old):
        if vtuple(v)[0] != ALLOWED_LINE:
            errors.append(
                f"curve25519-dalek {v}: only the {ALLOWED_LINE}.x line is covered by the {ADVISORY} "
                f"ignore; move it to 5.1.0 or later"
            )
    return errors


def scanned(path: str) -> bool:
    """The build configuration this check reads: never tests, fixtures or this script."""
    p = Path(path)
    name = p.name
    if path in (SELF, PROBE) or re.search(r"\.test\.[cm]?[jt]sx?$|_tests?\.(py|rs)$", name) or "fixtures" in p.parts:
        return False
    if path.startswith((".github/", "scripts/", "deploy/")):
        return True
    if path.startswith("release/") and name.endswith(".json"):
        return True
    if name in ("Cargo.toml", "package.json", "build.rs", "justfile", "Justfile", ".envrc", "rust-toolchain", "rust-toolchain.toml"):
        return True
    if name.startswith(("Dockerfile", "Makefile", ".env")) or name.endswith((".sh", ".bash", ".ps1", ".mk", ".env")):
        return True
    return p.parent.name == ".cargo" and name in ("config", "config.toml")


def normalized(text: str) -> str:
    """Escaped separators and newlines become spaces, escaped quotes plain quotes; lengths change."""
    return re.sub(r"\\([\"'])", r"\1", ESCAPES.sub(" ", text))


def uncommented(text: str) -> str:
    """The text without `#` comments (TOML, YAML, shell), so a comment between two tokens of a
    split setting does not hide it. Only for the whole-file pass; each line is also read as is."""
    return re.sub(r"(?m)(^|[ \t])#[^\n]*", r"\1", text)


def check_text(path: str, text: str, waive_nightly: bool = False, manifest: list[str] | None = None) -> list[str]:
    """The refused build settings and unnumbered toolchains in one file. waive_nightly (only ever
    True for EXEMPT_WORKFLOW once check_exemption passed) drops the date-pinned nightly findings
    of toolchains set through variables; every other finding stays."""
    errors = []
    # Each line, and the whole file normalized (a setting split over lines or escapes).
    seen = set()
    literal_toolchain = set()
    for n, line in enumerate(text.splitlines(), 1):
        for what, rx in REFUSED:
            if rx.search(normalized(line)):
                seen.add(what)
                if what == "a nightly or beta toolchain":
                    literal_toolchain.add(n)
                errors.append(f"{path}:{n}: {what} can compile the curve25519-dalek 4.x AVX-512 backend ({ADVISORY})")
    if Path(path).name != "build.rs":  # build scripts refuse the bare word below
        for n, line in enumerate(uncommented(text).splitlines(), 1):
            m = STORED_NIGHTLY.search(normalized(line))
            if m and n not in literal_toolchain and not (waive_nightly and PINNED_NIGHTLY.match(m.group(1))):
                errors.append(f"{path}:{n}: a nightly or beta toolchain name stored in a variable ('{m.group(1)}') "
                              f"can select the curve25519-dalek 4.x AVX-512 backend ({ADVISORY})")
    for message, waivable in toolchain_findings(path, text, manifest):
        if not (waive_nightly and waivable):
            errors.append(message)
    flat = normalized(uncommented(text))
    for what, rx in REFUSED:
        if what not in seen and rx.search(flat):
            errors.append(f"{path}: {what} (across lines or escapes) can compile the curve25519-dalek 4.x AVX-512 backend ({ADVISORY})")
    if Path(path).name == "build.rs" and re.search(r"(?<![\w])nightly(?![\w])", text):
        # A build script can emit any cfg from a formatted string; none here has a reason to
        # name nightly, so the bare word is refused in build scripts.
        errors.append(f"{path}: a build script names nightly (it could emit cfg(nightly)) ({ADVISORY})")
    for n, line in enumerate(text.splitlines(), 1):
        if path.startswith(".github/"):
            m = WORKFLOW_TOOLCHAIN.match(line)
            through_variable = TOOLCHAIN_INPUT.match(line) and "$" in m.group(1) if m else False
            if m and not NUMBERED.match(m.group(1)) and not through_variable:  # variables: toolchain_findings
                errors.append(f"{path}:{n}: Rust toolchain '{m.group(1)}' is not an exact stable 1.N.M ({ADVISORY})")
        if Path(path).name == "rust-toolchain.toml":
            m = TOOLCHAIN_CHANNEL.match(line)
            if m and not NUMBERED.match(m.group(1)):
                errors.append(f"{path}:{n}: channel '{m.group(1)}' is not an exact stable 1.N.M ({ADVISORY})")
    if Path(path).name == "rust-toolchain":
        # The legacy file: a bare toolchain name, or TOML. rustup prefers it over rust-toolchain.toml.
        first = next((l.strip() for l in text.splitlines() if l.strip() and not l.strip().startswith("#")), "")
        m = TOOLCHAIN_CHANNEL.match(first)
        value = m.group(1) if m else first
        if first.startswith("[toolchain]"):
            m = next((TOOLCHAIN_CHANNEL.match(l) for l in text.splitlines() if TOOLCHAIN_CHANNEL.match(l)), None)
            value = m.group(1) if m else ""
        if not NUMBERED.match(value):
            errors.append(f"{path}: legacy rust-toolchain names '{value}', not an exact stable 1.N.M ({ADVISORY})")
    if path == MANIFEST:
        try:
            rust = json.loads(text).get("toolchain", {}).get("rust", "")
        except (ValueError, AttributeError):
            rust = ""
        if not NUMBERED.match(str(rust)):
            errors.append(f"{path}: toolchain.rust '{rust}' is not an exact stable 1.N.M ({ADVISORY})")
        for cid, tc in component_toolchains(text):
            if not NUMBERED.match(tc):
                errors.append(f"{path}: {cid} build.toolchain '{tc}' is not an exact stable 1.N.M ({ADVISORY})")
    return errors


def tracked(root: Path) -> list[str] | None:
    """The tracked files, or None when git cannot list them (the check then fails closed)."""
    r = subprocess.run(["git", "-c", f"safe.directory={root.resolve()}", "ls-files", "-z"], cwd=root, capture_output=True)
    if r.returncode != 0:
        return None
    return [f for f in r.stdout.decode().split("\0") if f]


def component_toolchains(text: str) -> list[tuple[str, str]]:
    """(component id, build.toolchain) for each manifest component that names one."""
    try:
        comps = json.loads(text).get("components", [])
    except (ValueError, AttributeError):
        return []
    return [(str(c.get("id", "?")), str(c["build"]["toolchain"])) for c in comps if isinstance(c, dict)
            and isinstance(c.get("build"), dict) and c["build"].get("toolchain") is not None]


def manifest_toolchains(root: Path, files: list[str]) -> list[str] | None:
    """Every toolchain the release manifest can hand the build script, or None if it cannot be read."""
    if MANIFEST not in files:
        return None
    try:
        text = (root / MANIFEST).read_bytes().decode("utf-8")
        rust = json.loads(text)["toolchain"]["rust"]
    except (OSError, UnicodeDecodeError, ValueError, KeyError, TypeError):
        return None
    return [str(rust)] + [tc for _, tc in component_toolchains(text)]


def check_exemption(root: Path, files: list[str]) -> list[str]:
    """Why the acp-fuzz nightly exemption does not hold (empty list = it holds). Checked whenever
    the workflow is tracked, so the fuzz lock gaining curve25519-dalek always fails."""
    if EXEMPT_WORKFLOW not in files:
        return []
    errors = []
    why = f"the nightly exemption for {EXEMPT_WORKFLOW} ({ADVISORY})"
    if EXEMPT_LOCK not in files:
        errors.append(f"{EXEMPT_LOCK} is not tracked, so {why} cannot be checked")
    else:
        try:
            lock = tomllib.loads((root / EXEMPT_LOCK).read_bytes().decode("utf-8"))
        except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as e:
            errors.append(f"{EXEMPT_LOCK} cannot be read ({type(e).__name__}), so {why} cannot be checked")
        else:
            dalek = sorted(str(p.get("version", "?")) for p in lock.get("package", []) if p.get("name") == "curve25519-dalek")
            if dalek:
                errors.append(f"{EXEMPT_LOCK} has curve25519-dalek {', '.join(dalek)}, so {why} no longer holds: "
                              f"fuzz that crate on an exact stable 1.N.M or keep curve25519-dalek out of its build")
    try:
        text = (root / EXEMPT_WORKFLOW).read_bytes().decode("utf-8")
    except (OSError, UnicodeDecodeError):
        return errors + [f"{EXEMPT_WORKFLOW} cannot be read, so {why} cannot be checked"]
    return errors + exemption_scope(text)


def toolchain_action_steps(text: str, where: str) -> list[str]:
    """Each dtolnay/rust-toolchain step in the exempt workflow is pinned to a reviewed sha and
    names its toolchain: (review R1b: a channel-branch sha with no input installs that channel)."""
    errors = []
    lines = uncommented(text).splitlines()
    for i, line in enumerate(lines):
        m = re.match(r"""^(\s*)(-\s+)?uses\s*:\s*["']?dtolnay/rust-toolchain@([^"'\s#]*)""", line)
        if not m:
            continue
        step_col = len(m.group(1))
        if m.group(3) not in EXEMPT_TOOLCHAIN_ACTION_SHAS:
            errors.append(f"{EXEMPT_WORKFLOW}:{i + 1}: dtolnay/rust-toolchain@{m.group(3)}: only the reviewed "
                          f"commit {', '.join(EXEMPT_TOOLCHAIN_ACTION_SHAS)} may be used here {where}")
        named = False
        for nxt in lines[i + 1:]:
            if not nxt.strip():
                continue
            col = len(nxt) - len(nxt.lstrip())
            if col < step_col or (col == step_col and nxt.lstrip().startswith("- ")) or (
                    m.group(2) is None and col <= step_col and nxt.lstrip().startswith("- ")):
                break
            if TOOLCHAIN_INPUT.match(nxt):
                named = True
                break
        if not named:
            errors.append(f"{EXEMPT_WORKFLOW}:{i + 1}: a dtolnay/rust-toolchain step with no toolchain: input "
                          f"installs whatever channel its commit defaults to {where}")
    return errors


def exemption_scope(text: str) -> list[str]:
    """The exempt workflow's nightly cargo calls run inside EXEMPT_CRATE and nowhere else. Structural
    first: each job's last toolchain: input (the toolchain action installed last is the default) is
    an exact stable, so a cargo call the scan does not see builds on stable. Then the scan: every
    cargo call names its toolchain, every cd or working-directory is the fuzz crate, nothing points
    cargo at another manifest or config, a nightly cargo call comes after `cd EXEMPT_CRATE` in its
    own run block, and no command in a run block is named by a variable or substitution, is a
    cargo-* binary, or is env changing the directory."""
    errors = []
    where = f"({EXEMPT_WORKFLOW} nightly exemption, {ADVISORY})"
    for job, n, tc in last_toolchains(text):
        values = resolve(tc, text) if "$" in tc else [tc]
        if values is None or not values or any(not NUMBERED.match(v) for v in values):
            errors.append(f"{EXEMPT_WORKFLOW}:{n}: the last toolchain: input in job {job} is '{tc}', not an exact "
                          f"stable 1.N.M, so the job's default toolchain is not stable {where}")
    errors.extend(toolchain_action_steps(text, where))
    in_crate, run_col = False, None
    for n, line in logical_lines(text):
        run = re.match(r"^(\s*(?:-\s+)?)run\s*:", line)
        shell = None
        if run:
            in_crate, run_col = False, len(run.group(1))
            shell = line[run.end():]
        elif run_col is not None and line.strip() and len(line) - len(line.lstrip()) <= run_col:
            run_col = None  # the next key or step: the run block ended
        elif run_col is not None:
            shell = line
        if shell is not None:
            for w, problem in commands(tokens(shell)[0]):
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: '{w}': {problem} {where}")
        wd = re.match(r"^\s*(?:-\s+)?working-directory\s*:\s*[\"']?([^\"'\s]*)", line)
        if wd and wd.group(1).rstrip("/") != EXEMPT_CRATE:
            errors.append(f"{EXEMPT_WORKFLOW}:{n}: working-directory '{wd.group(1)}' is not {EXEMPT_CRATE} {where}")
        if shell is None:
            # The YAML layer is read line by line, so the exempt file keeps to the subset that
            # reading sees completely: block style and plain keys. A flow mapping, a quoted key, an
            # anchor, alias, merge key or tag outside a run block fails closed (review R2).
            yaml_part = EXPR.sub("x", line)
            if yaml_part.strip() and not YAML_LINE.match(yaml_part):
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: only block style with plain keys may be used here: each "
                              f"line `key:`, `key: value`, `- key: value` or `- value`, with a plain key and the "
                              f"value on that line (no flow mapping, quoted or complex key, anchor, alias, merge "
                              f"key, tag, block scalar or continuation line) {where}")
        if re.match(r"""^\s*(?:-\s+)?uses\s*:\s*["']?\.""", line):
            errors.append(f"{EXEMPT_WORKFLOW}:{n}: a local action can build outside the checked cargo calls {where}")
        else:
            act = re.match(r"""^\s*(?:-\s+)?uses\s*:\s*["']?([^@"'\s]+)""", line)
            if act and act.group(1) not in EXEMPT_ACTIONS:
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: action '{act.group(1)}': only {', '.join(EXEMPT_ACTIONS)} "
                              f"may run here (another could set the job's default toolchain) {where}")
        if "RUSTUP_TOOLCHAIN" in line:
            errors.append(f"{EXEMPT_WORKFLOW}:{n}: RUSTUP_TOOLCHAIN is not allowed here; name the toolchain on each cargo call {where}")
        words, exprs = tokens(line)
        for i, w in enumerate(words):
            if run_col is not None and (w.rsplit("/", 1)[-1] in OTHER_PROGRAMS or w.startswith(("./", "../", "scripts/", ".github/"))):
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: '{w}' runs another program, which could build on the nightly default {where}")
            if w in ("cd", "pushd"):
                target = words[i + 1].rstrip("/") if i + 1 < len(words) else ""
                if target == EXEMPT_CRATE:
                    in_crate = True
                else:
                    in_crate = False
                    errors.append(f"{EXEMPT_WORKFLOW}:{n}: cd '{target}': the only directory allowed is {EXEMPT_CRATE} {where}")
            if w.startswith(("--manifest-path", "--config", "-Z")):
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: '{w}' can point cargo outside {EXEMPT_CRATE} {where}")
            if w.rsplit("/", 1)[-1] != "cargo":
                continue
            nxt = words[i + 1] if i + 1 < len(words) else ""
            if not nxt.startswith("+"):
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: a cargo call that names no toolchain (+1.N.M) {where}")
                continue
            if i + 2 < len(words) and words[i + 2] == "-C":
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: 'cargo -C' can point cargo outside {EXEMPT_CRATE} {where}")
            choice = _unexpr(nxt[1:], exprs)
            values = resolve(choice, text) if "$" in choice else [choice]
            if values is not None and any(not NUMBERED.match(v) for v in values) and not in_crate:
                errors.append(f"{EXEMPT_WORKFLOW}:{n}: a nightly cargo call outside {EXEMPT_CRATE} {where}")
    return errors


def check_tree(root: Path, files: list[str] | None) -> list[str]:
    if files is None:
        return [f"git ls-files failed in {root}: the build files cannot be checked ({ADVISORY})"]
    missing = [f for f in MUST_SEE if f not in files]
    if missing:
        return [f"git ls-files in {root} does not list {', '.join(missing)}: the list is blind ({ADVISORY})"]
    errors = check_exemption(root, files)
    exempt = EXEMPT_WORKFLOW in files and not errors
    manifest = manifest_toolchains(root, files)
    for path in sorted(f for f in files if scanned(f)):
        try:
            text = (root / path).read_bytes().decode("utf-8")
        except FileNotFoundError:
            continue  # deleted in the work tree; git still lists it until the change is staged
        except UnicodeDecodeError:
            errors.append(f"{path}: not UTF-8, so it cannot be checked ({ADVISORY})")
            continue
        errors += check_text(path, text, waive_nightly=exempt and path == EXEMPT_WORKFLOW, manifest=manifest)
    return errors


def _lock(*pkgs: tuple[str, str, list[str]]) -> dict:
    return {"package": [{"name": n, "version": v, "dependencies": d} for n, v, d in pkgs]}


def self_test() -> None:
    # Dates derive from EXPIRES, so renewing the window can never leave the
    # expiry case testing a day that is no longer past it.
    ok_day = EXPIRES - timedelta(days=30)
    base = [("curve25519-dalek", "4.1.3", []), ("ed25519-dalek", "2.2.0", ["curve25519-dalek"])]
    lock_cases = [
        ("4.x accepted", _lock(*base), ok_day, 0),
        ("last day of the window", _lock(*base), EXPIRES, 0),
        ("expired", _lock(*base), EXPIRES + timedelta(days=1), 1),
        ("5.0.0 is never accepted",
         _lock(("curve25519-dalek", "5.0.0", []), ("ed25519-dalek", "3.0.0", ["curve25519-dalek"])), ok_day, 1),
        ("4.x beside 5.0.0", _lock(*base, ("curve25519-dalek", "5.0.0", [])), ok_day, 1),
        ("4.x beside 5.1.0", _lock(*base, ("curve25519-dalek", "5.1.0", [])), ok_day, 0),
        ("stale: only 5.1.0",
         _lock(("curve25519-dalek", "5.1.0", []), ("ed25519-dalek", "3.0.0", ["curve25519-dalek"])), ok_day, 1),
        ("stale: none at all", _lock(("serde", "1.0.0", [])), ok_day, 1),
        ("5.1.0-rc.1 is below the fix", _lock(*base, ("curve25519-dalek", "5.1.0-rc.1", [])), ok_day, 1),
        ("only 5.1.0-rc.1 is not stale but not covered",
         _lock(("curve25519-dalek", "5.1.0-rc.1", []), ("ed25519-dalek", "3.0.0", ["curve25519-dalek"])), ok_day, 1),
    ]
    wf = ".github/workflows/x.yml"
    text_cases = [
        ("pinned toolchain", wf, '          toolchain: "1.99.1"\n', 0),
        ("crt-static flag", "release/components.json", '{"toolchain": {"rust": "1.96.0"}, "env": "-Ctarget-feature=+crt-static"}', 0),
        ("serial backend", ".cargo/config.toml", "[build]\nrustflags = ['--cfg', 'curve25519_dalek_backend=\"serial\"']\n", 0),
        ("pinned toolchain file", "rust-toolchain.toml", '[toolchain]\nchannel = "1.99.1"\n', 0),
        ("bootstrap override", wf, "        env:\n          RUSTC_BOOTSTRAP: 1\n", 1),
        ("cfg nightly", "scripts/build.sh", 'RUSTFLAGS="--cfg nightly" cargo build\n', 1),
        ("cfg=nightly", "scripts/build.sh", "RUSTFLAGS=--cfg=nightly cargo build\n", 1),
        ("cfg nightly in config", "src-tauri/.cargo/config.toml", '[build]\nrustflags = ["--cfg", "nightly"]\n', 1),
        ("backend simd", "scripts/build.sh", 'RUSTFLAGS=\'--cfg curve25519_dalek_backend="simd"\' cargo build\n', 1),
        ("backend simd in config", ".cargo/config.toml", "[build]\nrustflags = ['--cfg', 'curve25519_dalek_backend=\"simd\"']\n", 1),
        ("backend avx512", "Dockerfile", 'ENV RUSTFLAGS=--cfg=curve25519_dalek_backend=\\"avx512\\"\n', 1),
        ("backend unstable_avx512", "deploy/build.sh", "--cfg curve25519_dalek_backend=unstable_avx512\n", 1),
        ("avx512 features", wf, "  RUSTFLAGS: -Ctarget-feature=+avx512ifma,+avx512vl\n", 1),
        ("avx512vl alone", "build.rs", 'println!("cargo:rustc-env=X=+avx512vl");\n', 1),
        ("native cpu", "scripts/build.sh", "export RUSTFLAGS='-C target-cpu=native'\n", 1),
        ("cargo +nightly", "scripts/build.sh", "cargo +nightly build\n", 1),
        ("cargo +beta", "Dockerfile.node", "RUN cargo +beta build\n", 1),
        ("nightly toolchain action", wf, "      - uses: dtolnay/rust-toolchain@nightly\n", 1),
        ("nightly toolchain input", wf, "          toolchain: nightly\n", 2),
        ("RUSTUP_TOOLCHAIN nightly", wf, "      RUSTUP_TOOLCHAIN: nightly-2026-11-01\n", 2),
        ("floating stable", wf, "          toolchain: stable\n", 1),
        ("toolchain file nightly", "rust-toolchain.toml", '[toolchain]\nchannel = "nightly-2026-11-01"\n', 2),
        ("toolchain file stable", "rust-toolchain.toml", '[toolchain]\nchannel = "stable"\n', 1),
        ("unpinned release toolchain", "release/components.json", '{"toolchain": {"rust": "stable"}}', 1),
        # Review of #1045, one case per gap.
        ("a: encoded separator in YAML", wf, '      CARGO_ENCODED_RUSTFLAGS: "--cfg\\x1fnightly"\n', 1),
        ("a: octal separator in printf", "scripts/b.sh", "export CARGO_ENCODED_RUSTFLAGS=$(printf -- '--cfg\\037nightly')\n", 1),
        ("a: unicode separator in JSON", "package.json", '{"scripts": {"b": "CARGO_ENCODED_RUSTFLAGS=--cfg\\u001fnightly cargo build"}}', 1),
        ("b: TOML array over lines", ".cargo/config.toml", '[build]\nrustflags = [\n  "--cfg",\n  "nightly",\n]\n', 1),
        ("b: target table over lines", ".cargo/config.toml", "[target.'cfg(all())']\nrustflags = [\n  '--cfg',\n  'curve25519_dalek_backend=\"simd\"',\n]\n", 1),
        ("b: YAML list", wf, "        with:\n          flags:\n            - --cfg\n            - nightly\n", 1),
        ("b: heredoc writing a config", wf, "        run: |\n          cat > .cargo/config.toml <<EOF\n          [build]\n          rustflags = [\"--cfg\",\n            \"nightly\"]\n          EOF\n", 1),
        ("c: escaped quotes in a JSON string", "package.json", '{"scripts": {"b": "cargo build --config \\"build.rustflags=[\\\\\\"--cfg\\\\\\",\\\\\\"nightly\\\\\\"]\\""}}', 1),
        ("d: legacy rust-toolchain nightly", "rust-toolchain", "nightly-2026-11-01\n", 1),
        ("d: legacy rust-toolchain stable", "rust-toolchain", "stable\n", 1),
        ("d: legacy rust-toolchain pinned", "rust-toolchain", "1.99.1\n", 0),
        ("d: legacy rust-toolchain TOML nightly", "rust-toolchain", '[toolchain]\nchannel = "nightly"\n', 2),
        ("e: rustup default", "scripts/b.sh", "rustup default nightly\n", 1),
        ("e: rustup override", "Makefile", "\trustup override set nightly\n", 1),
        ("e: rustup run", "justfile", "build:\n    rustup run beta cargo build\n", 1),
        ("e: rustup toolchain install", ".github/actions/setup/action.yml", "      run: rustup toolchain install nightly\n", 1),
        ("f: composite action", ".github/actions/setup/action.yml", "    env:\n      RUSTC_BOOTSTRAP: 1\n", 1),
        ("f: env file", "deploy/.env", "RUSTFLAGS=--cfg nightly\n", 1),
        ("f: env file at the root", ".env", "RUSTC_BOOTSTRAP=1\n", 1),
        ("f: script outside scripts/", "src-tauri/scripts/b.sh", "cargo +nightly build\n", 1),
        ("nit: flags from an expression", wf, "      RUSTFLAGS: ${{ vars.RUSTFLAGS }}\n", 1),
        # Review round 2.
        ("TOML comment between the tokens", ".cargo/config.toml", '[build]\nrustflags = [\n  "--cfg", # needed for x\n  "nightly",\n]\n', 1),
        ("rustup install with options first", "scripts/b.sh", "rustup toolchain install --profile minimal nightly\n", 1),
        ("rustup default quoted", "scripts/b.sh", 'rustup default "nightly"\n', 1),
        ("rustup default pinned with a comment", "scripts/b.sh", "rustup default 1.99.1 # not nightly\n", 0),
        ("expression after literal flags", wf, '      RUSTFLAGS: "-D warnings ${{ vars.EXTRA }}"\n', 1),
        ("encoded flags from an expression", wf, "      CARGO_ENCODED_RUSTFLAGS: ${{ env.X }}\n", 1),
        # Signals shared with citrate-comms#73.
        ("RUSTC override", wf, "      RUSTC: /opt/rustc-nightly/bin/rustc\n", 1),
        ("rustc wrapper", "scripts/b.sh", "export RUSTC_WRAPPER=/usr/local/bin/w\n", 1),
        ("cargo build rustc", ".github/actions/a/action.yml", "    env:\n      CARGO_BUILD_RUSTC: x\n", 1),
        ("[build] rustc in config", ".cargo/config.toml", '[build]\nrustc = "/opt/x/rustc"\n', 1),
        ("[build] rustc-wrapper in config", ".cargo/config.toml", '[build]\nrustc-wrapper = "sccache"\n', 1),
        ("cargo +1.N.M-nightly", "scripts/b.sh", "cargo +1.99.0-nightly build\n", 1),
        ("build.rs emits cfg nightly", "crate/build.rs", 'fn main() { println!("cargo:rustc-cfg=nightly"); }\n', 2),
        ("build.rs names nightly", "crate/build.rs", 'fn main() { let c = "night"; println!("cargo:rustc-cfg={}ly", c); let _ = "nightly"; }\n', 1),
        ("build.rs without it", "crate/build.rs", 'fn main() { println!("cargo:rerun-if-changed=build.rs"); }\n', 0),
        # v: a toolchain chosen through a variable is resolved within the file, or refused.
        ("v: cargo +$X resolved to a stable pin", "scripts/b.sh", 'TC=1.99.1\ncargo "+$TC" build\n', 0),
        ("v: cargo +$X resolved to a nightly", "scripts/b.sh", 'TC=nightly-2026-11-01\ncargo "+$TC" build\n', 2),
        ("v: cargo +$X never defined", "scripts/b.sh", 'cargo "+$TC" build\n', 1),
        ("v: cargo +${X} from workflow env", wf, 'env:\n  TC: "1.99.1"\njobs:\n  a:\n    steps:\n      - run: cargo +${TC} build\n', 0),
        ("v: cargo +${{ env.X }} nightly", wf, "env:\n  TC: nightly-2026-11-01\njobs:\n  a:\n    steps:\n      - run: cargo +${{ env.TC }} build\n", 2),
        ("v: rustc +$X", "scripts/b.sh", 'rustc +"$TC" --version\n', 1),
        ("v: toolchain input from env, pinned", wf, 'env:\n  TC: "1.99.1"\njobs:\n  a:\n    steps:\n      - uses: x/y@z\n        with:\n          toolchain: ${{ env.TC }}\n', 0),
        ("v: toolchain input from env, nightly", wf, "env:\n  TC: nightly-2026-11-01\njobs:\n  a:\n    steps:\n      - uses: x/y@z\n        with:\n          toolchain: ${{ env.TC }}\n", 2),
        ("v: toolchain input from a matrix with a nightly", wf, '    strategy:\n      matrix:\n        rust: ["1.99.1", nightly]\n    steps:\n      - uses: x/y@z\n        with:\n          toolchain: ${{ matrix.rust }}\n', 2),
        ("v: toolchain input from a block-list matrix with a nightly", wf, '    strategy:\n      matrix:\n        rust:\n          - "1.99.1"\n          - nightly\n    steps:\n      - uses: x/y@z\n        with:\n          toolchain: ${{ matrix.rust }}\n', 1),
        ("v: toolchain input from a pinned matrix", wf, '    strategy:\n      matrix:\n        rust: ["1.98.1", "1.99.1"]\n    steps:\n      - uses: x/y@z\n        with:\n          toolchain: ${{ matrix.rust }}\n', 0),
        ("v: toolchain input from action inputs", ".github/actions/setup/action.yml", "      with:\n        toolchain: ${{ inputs.toolchain }}\n", 1),
        ("v: toolchain input from vars", wf, "          toolchain: ${{ vars.RUST }}\n", 1),
        ("v: rustup toolchain install from a variable", "scripts/b.sh", 'rustup toolchain install --profile minimal "$X"\n', 1),
        ("v: rustup default from a variable, pinned", "scripts/b.sh", 'X=1.99.1\nrustup default "$X"\n', 0),
        ("v: rustup override set from a variable", "Makefile", "\trustup override set $(TC)\n", 1),
        ("v: rustup run from a command substitution", "scripts/b.sh", 'X=$(cat tc)\nrustup run "$X" cargo build\n', 1),
        ("v: rustup run pinned, a later variable is not the toolchain", "scripts/b.sh", 'rustup run 1.99.1 cargo build --target "$T"\n', 0),
        ("v: RUSTUP_TOOLCHAIN from a shell variable", "scripts/b.sh", 'export RUSTUP_TOOLCHAIN="$X"\n', 1),
        ("v: a variable also set by read", "scripts/b.sh", 'X=1.99.1\nread -r X < f\ncargo +$X build\n', 1),
        ("v: a loop variable", "scripts/b.sh", 'for X in 1.99.1 nightly; do cargo "+$X" build; done\n', 1),
        ("v: chained variables", "scripts/b.sh", 'A=nightly\nB=$A\ncargo +"$B" build\n', 2),
        ("v: a default expansion", "scripts/b.sh", 'cargo +"${X:-1.99.1}" build\n', 1),
        ("v: a composite toolchain name", "scripts/b.sh", 'X=1.99\ncargo "+$X.1" build\n', 1),
        ("v: over a line continuation", "scripts/b.sh", 'cargo \\\n  +"$X" build\n', 1),
        ("v: a nightly name stored in a variable", "scripts/b.sh", "TC=nightly\n", 1),
        ("v: a dated nightly stored in workflow env", wf, "env:\n  NIGHTLY: nightly-2026-11-28\n", 1),
        ("v: a program from a variable with a toolchain from a variable", "scripts/b.sh", 'C=cargo\n"$C" "+$TC" build\n', 1),
        ("v: a git refspec +$ref is not a toolchain", wf, '        run: git fetch origin "+$want:refs/lq/judged"\n', 0),
        ("v: a branch name beta/x is not a toolchain", wf, "      ref: beta/k1a-gate0\n", 0),
        # Checked right before use (#1641): the script itself stops on anything but 1.N.M.
        ("v: checked 1.N.M before use", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || { echo "bad"; exit 2; }\ncargo "+$X" build\n', 0),
        ("v: checked with \\d, exit alone", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.\\d+\\.\\d+$ ]] || exit 1\nRUSTUP_TOOLCHAIN="$X" rustc -V\n', 0),
        ("v: a looser check", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^[0-9]+\\.[0-9]+\\.[0-9]+$ ]] || exit 1\ncargo "+$X" build\n', 1),
        ("v: a check that does not stop", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || echo bad\ncargo "+$X" build\n', 1),
        ("v: a check whose group may skip exit", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || { false && exit 1; }\ncargo "+$X" build\n', 1),
        ("v: a negated check", "scripts/b.sh",
         'X=$(cat tc)\n! [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\ncargo "+$X" build\n', 1),
        ("v: checked, then assigned again", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nX=$(cat other)\ncargo "+$X" build\n', 1),
        ("v: checked, then read again", "scripts/b.sh",
         '[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nread -r X < f\ncargo "+$X" build\n', 1),
        ("v: checked after the use", "scripts/b.sh",
         'X=$(cat tc)\ncargo "+$X" build\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n', 1),
        ("v: checked in another variable", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$Y" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\ncargo "+$X" build\n', 1),
        ("v: checked in the same run step", wf,
         '      - run: |\n          X="$(cat tc)"\n          [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n          cargo "+$X" build\n', 0),
        # REVIEWER-T on #1641 (review 6272368215): the check must run before the use. A block that
        # holds the check and closes before the use, a branch, a case arm or a function body is refused.
        ("v: checked inside an if, used after fi", "scripts/b.sh",
         'X=$(cat tc)\nif [ -n "$SKIP" ]; then\n  [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nfi\ncargo "+$X" build\n', 1),
        ("v: checked inside a subshell, used after", "scripts/b.sh",
         'X=$(cat tc)\n(\n  [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n)\ncargo "+$X" build\n', 1),
        ("v: checked inside an uncalled function, used after", "scripts/b.sh",
         'X=$(cat tc)\nchk() {\n  [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n}\ncargo "+$X" build\n', 1),
        ("v: checked in one case arm, used after esac", "scripts/b.sh",
         'X=$(cat tc)\ncase "$A" in\n  a)\n    [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n    ;;\nesac\nrustup toolchain install "$X"\n', 1),
        ("v: checked in one case arm, used in the next", "scripts/b.sh",
         'X=$(cat tc)\ncase "$A" in\n  a)\n    [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n    ;;\n  (b) cargo "+$X" build ;;\nesac\n', 1),
        ("v: checked in the then branch, used in the else branch", "scripts/b.sh",
         'X=$(cat tc)\nif [ -n "$A" ]; then\n  [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nelse\n  cargo "+$X" build\nfi\n', 1),
        ("v: checked in a loop body, used after done", "scripts/b.sh",
         'X=$(cat tc)\nwhile false; do\n  [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\ndone\ncargo "+$X" build\n', 1),
        ("v: checked, used inside a function defined after", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nb() {\n  cargo "+$X" build\n}\n', 1),
        ("v: checked, used in a one-line function body", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nb() { cargo "+$X" build; }\n', 1),
        ("v: checked, a one-line function between, used after", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nstep() { local n="$1"; shift; if "$@"; then echo ok; else echo no; fi; }\nstep fmt cargo "+$X" fmt\n', 0),
        ("v: checked inside an if, used in the same branch", "scripts/b.sh",
         'X=$(cat tc)\nif [ -n "$A" ]; then\n  [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n  cargo "+$X" build\nfi\n', 0),
        ("v: checked, used in a block opened after", "scripts/b.sh",
         'X=$(cat tc)\n[[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\nfor t in a b; do\n  cargo "+$X" build --target "$t"\ndone\n', 0),
        ("v: checked in an earlier run step", wf,
         '      - run: |\n          [[ "$X" =~ ^1\\.[0-9]+\\.[0-9]+$ ]] || exit 1\n      - run: |\n          cargo "+$X" build\n', 1),
    ]
    scan_cases = [
        (".github/workflows/ci.yml", True), ("scripts/build-component.sh", True),
        ("scripts/build-component.test.mjs", False), (SELF, False), (PROBE, False), ("release/components.json", True),
        ("src-tauri/Cargo.toml", True), ("kit/.cargo/config.toml", True), ("rust-toolchain", True),
        ("src-tauri/build.rs", True), ("Dockerfile", True), ("deploy/x.sh", True),
        ("src-tauri/src/lib.rs", False), ("scripts/fixtures/x.sh", False), ("src-tauri/src/a_tests.rs", False),
        # f: paths that can drive a build outside scripts/ and the workflows.
        (".github/actions/setup/action.yml", True), ("Makefile", True), ("justfile", True),
        ("src-tauri/scripts/build-sidecar.sh", True), ("templates/scripts/verify-templates.sh", True),
        (".env", True), ("deploy/prod.env", True), (".envrc", True), ("kit/x.mk", True),
    ]
    tree_cases = [
        ("git failed", None, 1),
        ("blind list", ["README.md"], 1),
    ]
    bad = []
    for name, lock, day, want in lock_cases:
        got = len(check_lock(lock, day))
        if got != want:
            bad.append(f"lock {name}: expected {want} failure(s), got {got}")
    for name, path, text, want in text_cases:
        got = len(check_text(path, text))
        if got != want:
            bad.append(f"text {name}: expected {want} failure(s), got {got}")
    for path, want in scan_cases:
        if scanned(path) != want:
            bad.append(f"scanned({path}) should be {want}")
    for name, files, want in tree_cases:
        got = len(check_tree(Path("."), files))
        if got != want:
            bad.append(f"tree {name}: expected {want} failure(s), got {got}")
    # g: a scanned file that is not UTF-8 fails; it is never skipped.
    import tempfile
    with tempfile.TemporaryDirectory() as d:
        root = Path(d)
        (root / ".github/workflows").mkdir(parents=True)
        (root / "Cargo.lock").write_text("")
        (root / ".github/workflows/ci.yml").write_bytes(b"# caf\xe9\nenv:\n  RUSTC_BOOTSTRAP: 1\n")
        got = check_tree(root, list(MUST_SEE))
        if not any("not UTF-8" in e for e in got):
            bad.append(f"tree g: a Latin-1 workflow should fail as not UTF-8, got {got}")
    # x: the one nightly exemption, .github/workflows/acp-fuzz.yml (cargo-fuzz needs nightly). It
    # holds only while the fuzz crate's own Cargo.lock has no curve25519-dalek at all, and only for
    # date-pinned nightly cargo calls that run inside that crate.
    ex = ".github/workflows/acp-fuzz.yml"
    fuzz_wf = (
        'env:\n  NIGHTLY: nightly-2026-11-28\n  STABLE: "1.99.1"\n'
        "jobs:\n  fuzz:\n    steps:\n"
        "      - uses: dtolnay/rust-toolchain@6bed0761d98439e5a578e2877258200ad565ba87\n        with:\n          toolchain: ${{ env.NIGHTLY }}\n"
        '      - uses: dtolnay/rust-toolchain@6bed0761d98439e5a578e2877258200ad565ba87\n        with:\n          toolchain: "1.99.1"\n'
        '      - run: cargo "+$STABLE" install cargo-fuzz --version 0.12.0 --locked\n'
        "      - run: |\n          cd crates/citrate-acp-host/fuzz\n"
        '          cargo "+$NIGHTLY" fetch --locked\n          cargo "+$NIGHTLY" fuzz run "$TARGET"\n'
    )
    no_dalek = '[[package]]\nname = "libfuzzer-sys"\nversion = "0.4.10"\n'
    with_dalek = no_dalek + '\n[[package]]\nname = "curve25519-dalek"\nversion = "4.1.3"\n'
    exemption_cases = [
        ("x1 the exempt workflow, fuzz lock without dalek", ex, fuzz_wf, no_dalek, None),
        ("x2 the fuzz lock gains curve25519-dalek", ex, fuzz_wf, with_dalek, "curve25519-dalek"),
        ("x3 the same workflow under another name", ".github/workflows/other-fuzz.yml", fuzz_wf, no_dalek, "nightly"),
        ("x4 the fuzz lock is missing", ex, fuzz_wf, False, "Cargo.lock"),
        ("x5 a cargo call that names no toolchain", ex, fuzz_wf + "      - run: cargo build\n", no_dalek, "names no toolchain"),
        ("x6 a nightly cargo call outside the fuzz crate", ex, fuzz_wf + '      - run: cargo "+$NIGHTLY" build\n', no_dalek, "outside"),
        ("x7 an undated nightly", ex, fuzz_wf.replace("nightly-2026-11-28", "nightly"), no_dalek, "nightly"),
        ("x8 RUSTC_BOOTSTRAP is never waived", ex, fuzz_wf + '          RUSTC_BOOTSTRAP=1 cargo "+$NIGHTLY" build\n', no_dalek, "RUSTC_BOOTSTRAP"),
        ("x9 a manifest outside the crate", ex, fuzz_wf + '          cargo "+$NIGHTLY" build --manifest-path ../../Cargo.toml\n', no_dalek, "manifest-path"),
        ("x10 a cd out of the crate", ex, fuzz_wf + '          cd ../../../src-tauri\n          cargo "+$NIGHTLY" build\n', no_dalek, "cd"),
        ("x11 an unresolved toolchain is never waived", ex, fuzz_wf + '          cargo "+$OTHER" build\n', no_dalek, "cannot resolve"),
        ("x12 a toolchain from a dispatch input", ex, fuzz_wf + "      - uses: x/y@z\n        with:\n          toolchain: ${{ inputs.tc }}\n", no_dalek, "cannot resolve"),
        # The toolchain action leaves the nightly as the default: nothing in the file may start a
        # build that does not go through a cargo call checked above.
        ("x13 RUSTUP_TOOLCHAIN set to the nightly", ex, fuzz_wf + '      - run: echo "RUSTUP_TOOLCHAIN=$NIGHTLY" >> "$GITHUB_ENV"\n', no_dalek, "RUSTUP_TOOLCHAIN"),
        ("x14 a repo script", ex, fuzz_wf + "      - run: ./scripts/build.sh\n", no_dalek, "another program"),
        ("x15 a shell running a script", ex, fuzz_wf + "      - run: bash scripts/build.sh\n", no_dalek, "another program"),
        ("x16 make", ex, fuzz_wf + "          make build\n", no_dalek, "another program"),
        ("x17 a local action", ex, fuzz_wf + "      - uses: ./.github/actions/setup\n", no_dalek, "local action"),
        # Review R2 (#1349 @b188fd97): word matching cannot see every cargo call in shell, so the
        # job's default toolchain must be the stable (the toolchain action installed last wins).
        ("x18 the nightly installed last is the default", ex,
         fuzz_wf.replace('toolchain: ${{ env.NIGHTLY }}', 'toolchain: "@S@"').replace('toolchain: "1.99.1"', "toolchain: ${{ env.NIGHTLY }}").replace("@S@", "1.99.1"),
         no_dalek, "last toolchain"),
        ("x19 a second job with only the nightly", ex,
         fuzz_wf + "  other:\n    steps:\n      - uses: dtolnay/rust-toolchain@x\n        with:\n          toolchain: ${{ env.NIGHTLY }}\n",
         no_dalek, "last toolchain"),
        ("x20 env -C out of the crate", ex, fuzz_wf + '          X=cargo; env -C "$GITHUB_WORKSPACE" "$X" build --workspace\n', no_dalek, "directory"),
        ("x21 a command from a substitution", ex, fuzz_wf + '          env $(echo cargo) build --workspace\n', no_dalek, "named by"),
        ("x22 a command name split over a variable", ex, fuzz_wf + "          C=car; ${C}go build\n", no_dalek, "named by"),
        ("x23 a quoted command substitution", ex, fuzz_wf + '          "$(command -v cargo)" build\n', no_dalek, "named by"),
        ("x24 cargo-fuzz run directly", ex, fuzz_wf + "          cargo-fuzz build -O\n", no_dalek, "cargo-fuzz"),
        ("x25 env -S", ex, fuzz_wf + "          env -S 'cargo build'\n", no_dalek, "env -S"),
        # Review R2 (#1349 @128e40cd): a toolchain action whose input is not named toolchain: (it
        # would set the nightly as the default after the stable step). Only the three actions the
        # workflow needs are allowed.
        ("x26 another toolchain action", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', "      - uses: actions-rust-lang/setup-rust-toolchain@0000000000000000000000000000000000000000\n        with:\n          rust-toolchain: ${{ env.NIGHTLY }}\n" + '      - run: cargo "+$STABLE"', 1),
         no_dalek, "only actions/checkout"),
        # Review R2 (#1349 @54701711): YAML shapes the line reader would not see. The exempt file
        # keeps to block style with plain keys; anything else fails closed.
        ("x27 a flow-style step", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', '      - { uses: actions-rust-lang/setup-rust-toolchain@0, with: { rust-toolchain: "${{ env.NIGHTLY }}" } }\n      - run: cargo "+$STABLE"', 1),
         no_dalek, "block style"),
        ("x28 a quoted key", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', '      - name: x\n        "uses": actions-rust-lang/setup-rust-toolchain@0\n        with:\n          rust-toolchain: ${{ env.NIGHTLY }}\n      - run: cargo "+$STABLE"', 1),
         no_dalek, "block style"),
        ("x29 an allowed action with a flow-style with:", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', '      - uses: dtolnay/rust-toolchain@x\n        with: { toolchain: "${{ env.NIGHTLY }}" }\n      - run: cargo "+$STABLE"', 1),
         no_dalek, "block style"),
        ("x30 an anchor and an alias", ex,
         fuzz_wf.replace("          toolchain: ${{ env.NIGHTLY }}\n", "          toolchain: &tc ${{ env.NIGHTLY }}\n", 1) + "  other:\n    steps:\n      - uses: dtolnay/rust-toolchain@x\n        with:\n          toolchain: *tc\n",
         no_dalek, "block style"),
        # Review R2 (#1349 @1cbf926c): two more block-style shapes; the YAML outside run blocks is
        # now an allowlist (key:, key: value, - key: value, - value; plain keys, value on the line).
        ("x31 a uses: value on the next line", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', '      - uses:\n          actions-rust-lang/setup-rust-toolchain@0\n        with:\n          rust-toolchain: ${{ env.NIGHTLY }}\n      - run: cargo "+$STABLE"', 1),
         no_dalek, "block style"),
        ("x33 a channel-branch sha with no toolchain: input", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', '      - uses: dtolnay/rust-toolchain@6bed0761d98439e5a578e2877258200ad565ba87\n      - run: cargo "+$STABLE"', 1),
         no_dalek, "no toolchain: input"),
        ("x34 an unreviewed dtolnay commit", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', '      - uses: dtolnay/rust-toolchain@1111111111111111111111111111111111111111\n        with:\n          toolchain: "1.99.1"\n      - run: cargo "+$STABLE"', 1),
         no_dalek, "reviewed"),
        ("x32 an explicit complex key", ex,
         fuzz_wf.replace('      - run: cargo "+$STABLE"', '      - ? uses\n        : actions-rust-lang/setup-rust-toolchain@0\n        with:\n          rust-toolchain: ${{ env.NIGHTLY }}\n      - run: cargo "+$STABLE"', 1),
         no_dalek, "block style"),
    ]
    for name, path, text, lock_text, needle in exemption_cases:
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            files = list(MUST_SEE) + [path]
            (root / ".github/workflows").mkdir(parents=True)
            (root / "Cargo.lock").write_text("")
            (root / ".github/workflows/ci.yml").write_text("name: ci\n")
            (root / path).write_text(text)
            if lock_text is not False:
                (root / "crates/citrate-acp-host/fuzz").mkdir(parents=True)
                (root / "crates/citrate-acp-host/fuzz/Cargo.lock").write_text(lock_text)
                files.append("crates/citrate-acp-host/fuzz/Cargo.lock")
            got = check_tree(root, files)
            if needle is None and got:
                bad.append(f"tree {name}: expected a pass, got {got}")
            if needle is not None and not any(needle in e for e in got):
                bad.append(f"tree {name}: expected a failure naming '{needle}', got {got}")
    # m: the release build script takes its toolchain from release/components.json (a component's
    # build.toolchain, else toolchain.rust). Those two reads resolve to the manifest's values, which
    # must all be exact stable 1.N.M; anything else in the script is resolved as usual.
    bc = "scripts/build-component.sh"
    bc_text = (
        'TOOLCHAIN="$(field_or_empty build.toolchain)"\n'
        '[ -n "$TOOLCHAIN" ] && [ "$TOOLCHAIN" != "undefined" ] || TOOLCHAIN="$("${PINS[@]}" field - toolchain.rust)"\n'
        '( cd "$SRC" && env RUSTUP_TOOLCHAIN="$TOOLCHAIN" cargo "${ARGS[@]}" )\n'
    )
    manifest = '{"toolchain": {"rust": "1.96.0"}, "components": [{"id": "a", "build": {}}, {"id": "b"}]}'
    lx = "scripts/release/linux-x86_64-build.sh"
    lx_text = (
        'RUST="$(node scripts/component-pins.mjs field - toolchain.rust)"\n'
        'rustup run "$RUST" rustc --version >/dev/null 2>&1 || die "rust $RUST is not installed"\n'
        'export RUSTUP_TOOLCHAIN="$RUST"\n'
    )
    manifest_cases = [
        ("m1 the release script with a pinned manifest", bc, bc_text, manifest, None),
        ("m2 a component build.toolchain nightly", bc, bc_text,
         '{"toolchain": {"rust": "1.96.0"}, "components": [{"id": "a", "build": {"toolchain": "nightly-2026-11-01"}}]}', "build.toolchain"),
        ("m3 the same reads in another script", "scripts/other.sh", bc_text, manifest, "cannot resolve"),
        ("m4 one more definition the guard cannot read", bc, bc_text + 'TOOLCHAIN="$X"\n', manifest, "cannot resolve"),
        ("m5 the manifest is not tracked", bc, bc_text, False, "cannot resolve"),
        # The Linux x86_64 release script reads toolchain.rust the same way (#1641).
        ("m6 the Linux release script with a pinned manifest", lx, lx_text, manifest, None),
        ("m7 the Linux release script with a nightly toolchain.rust", lx, lx_text,
         '{"toolchain": {"rust": "nightly-2026-11-01"}, "components": []}', "toolchain.rust"),
    ]
    for name, path, text, manifest_text, needle in manifest_cases:
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            files = list(MUST_SEE) + [path]
            (root / ".github/workflows").mkdir(parents=True)
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / "Cargo.lock").write_text("")
            (root / ".github/workflows/ci.yml").write_text("name: ci\n")
            (root / path).write_text(text)
            if manifest_text is not False:
                (root / "release").mkdir(parents=True)
                (root / "release/components.json").write_text(manifest_text)
                files.append("release/components.json")
            got = check_tree(root, files)
            if needle is None and got:
                bad.append(f"tree {name}: expected a pass, got {got}")
            if needle is not None and not any(needle in e for e in got):
                bad.append(f"tree {name}: expected a failure naming '{needle}', got {got}")
    if bad:
        print("self-test FAILED:", *bad, sep="\n  ")
        sys.exit(1)
    print(f"self-test: {len(lock_cases) + len(text_cases) + len(scan_cases) + len(tree_cases) + 1 + len(exemption_cases) + len(manifest_cases)} cases pass")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lock", default="Cargo.lock")
    ap.add_argument("--root", default=".")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return
    with open(args.lock, "rb") as f:
        lock = tomllib.load(f)
    root = Path(args.root)
    errors = check_lock(lock, date.today()) + check_tree(root, tracked(root))
    if errors:
        print(f"{ADVISORY} ignore check failed:", *errors, sep="\n  ")
        sys.exit(1)
    print(
        f"{ADVISORY}: curve25519-dalek < 5.1.0 only on the 4.x line, no build setting "
        f"compiles its AVX-512 backend; ignore expires {EXPIRES}"
    )


if __name__ == "__main__":
    main()
