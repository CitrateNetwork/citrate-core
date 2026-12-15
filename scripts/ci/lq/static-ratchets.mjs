#!/usr/bin/env node
// created: 2026-11-29 | branch: feat/v60-lq-wp17-static-ratchets
// author: Claude Opus 5.5 (LQ-WP17 worker) for Larry Klosowski
// status: active
//
// lq / ratchet, static part (LQ-WP17, planset 2026-11-07-v060 lanes/LQ_NON_REGRESSION_GUARD.md):
// the diff and tree checks for Rules 1, 5, 7 and 8 and the IPC surface, run by lq-compare.yml's
// ratchet job on every pull_request, merge group and push to main.
//
// Production paths: src/** minus *.test.*; src-tauri/src, kit/src and components/src minus
// *_tests.rs / tests.rs files, tests/ directories, #[cfg(test)] items and the files of modules
// declared `#[cfg(test)] mod name;`. A file that a module declaration without #[cfg(test)] loads is
// production whatever its name (`mod helper_tests;`, `#[path = "x_tests.rs"] mod x;`). On those paths:
//
//   Rule 1  No added line with a TODO, FIXME or XXX marker, todo!( or unimplemented!(. No new file,
//           and no identifier declared or imported on an added line, whose name contains mock, stub
//           or fake (strings, comments and JSX text are not identifiers). The web-dev sim (src/bridge/sim/**) may use those names.
//           Tripwire (tree): no production file imports the sim except the bridge composition
//           (src/bridge/index.ts, cx.ts, lanes/index.ts; `import type` is erased and allowed outside
//           src/bridge/tauri/), and src/bridge/index.ts returns the Tauri bridge before it builds
//           the sim one. Together with assertSimAllowed (src/bridge/mode.ts) this keeps the sim
//           unreachable in a Tauri build (sim_bridge_is_unreachable_in_tauri_builds).
//   Rule 5  Every added or changed .md under docs/ or .agentile/ has created, branch, author and
//           status in its YAML frontmatter.
//   Rule 7  Every registered command's function carries a `/// Data source: ...` doc line, except
//           the commands grandfathered by name in the baseline (static-ratchets.baseline.json).
//   Rule 8  No added line carries a lint attribute that lifts the deny (allow/expect/warn of
//           clippy::unwrap_used, clippy::all or clippy::restriction, inner or outer, on one line or
//           split over several) in any production Rust file: the three app roots above and every
//           workspace member's src/ (templates/renderer, crates/*), minus test code as above.
//           `cfg_attr(test, allow(...))` is allowed (it applies to test builds only).
//           Every crate root of a workspace member (src/lib.rs, src/main.rs, src/bin/*.rs) carries
//           #![cfg_attr(not(test), deny(clippy::unwrap_used))] (or a plain #![deny(...)]) as code,
//           not in a comment; the five roots of LQ section 4.5 always, any other root unless it is
//           grandfathered in the baseline. The count of .expect( calls on production lines never
//           goes up in any member crate (base tree count vs head tree count).
//   Locked  Every workflow builds Rust locked, with no cargo config, toolchain or env override
//           (scripts/ci/lq/cargo-overrides.mjs, LQ-WP17b; a tree check).
//   IPC     The registered command set (src-tauri/src/commands/l*.rs, or lib.rs generate_handler!
//           before the L0-WP03 split) is compared base vs head: a removed command must be named in
//           REMOVED (src-tauri/src/removed_commands_tests.rs) so it cannot come back silently, and
//           an added one must be in the ACL (src-tauri/permissions/l*-commands.toml) and pass Rule 7.
//
// The baseline is read from the base (a PR cannot widen its own grandfathering); a head copy that
// differs may only shrink the lists. When the base has none (the bootstrap PR) the head's is used.
//
// Rules 1 and 5, the .expect( count and the IPC surface judge the change (base vs head). The other
// checks judge the whole head tree; a tree finding the base already has is printed as a warning, not
// a refusal, so one bad merge to main cannot refuse every open PR (the merge queue runs this check on
// every group, so main should never carry one).
//
// Known edges (documented, not checked):
//   - Rule 1 identifiers are the names a line declares or imports (const/let/var/function/class/
//     type/enum/namespace, destructuring, imports; Rust fn/struct/enum/trait/type/mod/const/static/
//     let/use). Function parameters, struct fields, object keys and class members are not read.
//     src/sim/rewards (a production path) is the likeliest place an allowlist entry is needed.
//   - Rule 7 grandfathering is by command name (the last path segment), so a new command that
//     reuses a grandfathered name is not asked for a data source line. Tauri resolves commands by
//     that same name, so two registrations of one name do not both reach the app.
//   - The sim import scan reads relative specifiers in import/export ... from, import("...") and
//     import(`...`) without ${}. A computed specifier or a tsconfig path alias (none today) is not
//     followed.
//
// Data sources (Rule 7): `git diff` and `git cat-file --batch` over the base and head commits.
// Nothing here runs PR code or reads the work tree.
//
// Usage:
//   node scripts/ci/lq/static-ratchets.mjs check --base <ref> [--head <ref>] [--root <dir>]
//   node scripts/ci/lq/static-ratchets.mjs measure [--rev <ref>] [--root <dir>]
//   node scripts/ci/lq/static-ratchets.mjs baseline [--rev <ref>] [--root <dir>] --out <file>
//   node scripts/ci/lq/static-ratchets.mjs --self-test
// Exit: 0 pass, 1 refused (or unreadable input: fail closed), 2 usage (bad flag or unknown ref).
//
// Zero dependencies: node built-ins and git.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { cargoFindings, isWorkflowPath } from "./cargo-overrides.mjs";

export const BASELINE_PATH = "scripts/ci/lq/static-ratchets.baseline.json";
export const REQUIRED_ROOTS = [
  "src-tauri/src/lib.rs",
  "src-tauri/src/main.rs",
  "kit/src/lib.rs",
  "components/src/lib.rs",
  "templates/renderer/src/lib.rs",
];
const RUST_PROD_ROOTS = ["src-tauri/src/", "kit/src/", "components/src/"];
// A lint attribute (inner or outer, on one line or several) that lifts the unwrap deny. Read on
// code-only text, so the words in a comment or a string do not count.
const LIFT_RE = /#!?\[\s*(?:cfg_attr\s*\([^\]]*?,\s*)?(?:allow|expect|warn)\s*\([^)\]]*?\bclippy\s*::\s*(?:unwrap_used|all|restriction)\b[^\]]*\]/g;
const SIM_DIR = "src/bridge/sim";
const SIM_COMPOSITION = new Set(["src/bridge/index.ts", "src/bridge/cx.ts", "src/bridge/lanes/index.ts"]);
const REMOVED_FILE = "src-tauri/src/removed_commands_tests.rs";
const DOC_KEYS = ["created", "branch", "author", "status"];

class UsageError extends Error {}

// ---- git -----------------------------------------------------------------------------------------

function git(root, args, input) {
  const r = spawnSync("git", ["-c", "core.quotePath=false", ...args], {
    cwd: root,
    input,
    maxBuffer: 1 << 30,
  });
  if (r.status !== 0) throw new Error(`git ${args[0]} failed: ${String(r.stderr).trim()}`);
  return r.stdout;
}

function resolveRev(root, ref) {
  const r = spawnSync("git", ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`], { cwd: root, encoding: "utf8" });
  if (r.status !== 0) throw new UsageError(`unknown ref: ${ref}`);
  return r.stdout.trim();
}

/** One commit's tree: its path list and a cached blob reader (git cat-file --batch). */
function tree(root, rev) {
  const files = git(root, ["ls-tree", "-r", "-z", "--name-only", rev]).toString("utf8").split("\0").filter(Boolean);
  const set = new Set(files);
  const cache = new Map();
  function load(paths) {
    const want = paths.filter((p) => set.has(p) && !cache.has(p));
    if (!want.length) return;
    const out = git(root, ["cat-file", "--batch"], want.map((p) => `${rev}:${p}\n`).join(""));
    let at = 0;
    for (const p of want) {
      const nl = out.indexOf(10, at);
      const header = out.subarray(at, nl).toString("utf8").split(" ");
      if (header[1] !== "blob") {
        // A gitlink or anything that is not a file: no content, and no body follows the header.
        cache.set(p, "");
        at = nl + 1;
        continue;
      }
      const size = Number(header[2]);
      cache.set(p, out.subarray(nl + 1, nl + 1 + size).toString("utf8"));
      at = nl + 1 + size + 1;
    }
  }
  return {
    rev,
    files,
    has: (p) => set.has(p),
    load,
    read(p) {
      if (!set.has(p)) return null;
      load([p]);
      return cache.get(p);
    },
  };
}

// ---- lexing --------------------------------------------------------------------------------------

/** The text with every comment and string literal blanked (newlines kept), so code-only regexes
 *  never match inside them. `lang` is "rs" or "ts". */
export function codeOnly(text, lang) {
  const out = text.split("");
  const n = text.length;
  const blank = (a, b) => {
    for (let k = a; k < b && k < n; k++) if (out[k] !== "\n") out[k] = " ";
  };
  const ident = /[A-Za-z0-9_]/;
  let i = 0;
  while (i < n) {
    const c = text[i];
    const d = text[i + 1];
    if (c === "/" && d === "/") {
      let j = text.indexOf("\n", i);
      if (j < 0) j = n;
      blank(i, j);
      i = j;
      continue;
    }
    if (c === "/" && d === "*") {
      let depth = 1;
      let j = i + 2;
      while (j < n && depth > 0) {
        if (lang === "rs" && text[j] === "/" && text[j + 1] === "*") {
          depth++;
          j += 2;
        } else if (text[j] === "*" && text[j + 1] === "/") {
          depth--;
          j += 2;
        } else j++;
      }
      blank(i, j);
      i = j;
      continue;
    }
    if (lang === "rs" && (c === "r" || (c === "b" && d === "r")) && !ident.test(text[i - 1] ?? " ")) {
      const m = /^b?r(#*)"/.exec(text.slice(i, i + 80));
      if (m) {
        const close = `"${m[1]}`;
        let j = text.indexOf(close, i + m[0].length);
        j = j < 0 ? n : j + close.length;
        blank(i, j);
        i = j;
        continue;
      }
    }
    if (lang === "rs" && c === "'") {
      const m = /^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]{1,6}\}|.)|[^\\'\n])'/.exec(text.slice(i, i + 14));
      if (m) {
        blank(i, i + m[0].length);
        i += m[0].length;
      } else i++; // a lifetime
      continue;
    }
    if (c === '"' || (lang === "ts" && (c === "'" || c === "`"))) {
      let j = i + 1;
      while (j < n && text[j] !== c) {
        if (text[j] === "\\") j++;
        // A TS quote literal cannot span lines, so an unterminated one ends at the line. Rust
        // string literals (and TS template literals) may hold literal newlines.
        else if (lang === "ts" && c !== "`" && text[j] === "\n") break;
        j++;
      }
      blank(i, j + 1);
      i = j + 1;
      continue;
    }
    i++;
  }
  return out.join("");
}

/** 1-based line numbers of a Rust file that belong to #[cfg(test)] items. Reads code-only text,
 *  so braces in strings never count. An inner #![cfg(test)] marks the whole file only when it is
 *  one of the file's own inner attributes (nothing but whitespace and other inner attributes comes
 *  before it). Anywhere else it marks the body of its enclosing `mod name { ... }`, and when that
 *  enclosing item is not a module it marks nothing, so one nested attribute never hides the
 *  production code around it. */
export function rustTestLines(code) {
  const lines = code.split("\n");
  const test = new Set();
  const lineOf = (idx) => code.slice(0, idx).split("\n").length;
  if (/^(?:\s*#!\[[^\]]*\])*\s*#!\[cfg\(\s*test\s*\)\]/.test(code)) {
    for (let k = 1; k <= lines.length; k++) test.add(k);
    return test;
  }
  for (const m of code.matchAll(/#!\[cfg\(\s*test\s*\)\]/g)) {
    let depth = 0;
    let open = -1;
    for (let k = m.index - 1; k >= 0; k--) {
      if (code[k] === "}") depth++;
      else if (code[k] === "{") {
        if (depth === 0) {
          open = k;
          break;
        }
        depth--;
      }
    }
    if (open < 0) continue;
    const head = /\bmod\s+[A-Za-z_]\w*\s*$/.exec(code.slice(0, open));
    if (!head) continue;
    depth = 0;
    let close = code.length;
    for (let k = open; k < code.length; k++) {
      if (code[k] === "{") depth++;
      else if (code[k] === "}" && --depth === 0) {
        close = k;
        break;
      }
    }
    for (let k = lineOf(head.index); k <= lineOf(close); k++) test.add(k);
  }
  const attr = /#\[cfg\(\s*(?:all\(\s*)?test\b[^\]]*\]/;
  for (let i = 0; i < lines.length; i++) {
    const m = attr.exec(lines[i]);
    if (!m) continue;
    // The item ends at its closing brace, or before any brace opens at a `;`, a `,` outside the
    // signature's brackets (a field, a variant, a match arm, a tuple field) or a `}`/`)` that closes
    // the enclosing body (a last field with no trailing comma). So an attribute on a field never
    // marks the code after its struct, enum or match.
    let depth = 0;
    let nest = 0;
    let opened = false;
    let j = i;
    for (; j < lines.length; j++) {
      const seg = j === i ? lines[i].slice(m.index + m[0].length) : lines[j];
      test.add(j + 1);
      let done = false;
      for (let q = 0; q < seg.length; q++) {
        const ch = seg[q];
        if (ch === "{") {
          depth++;
          opened = true;
        } else if (ch === "}") {
          depth--;
          if (depth <= 0 && (opened || depth < 0)) {
            done = true;
            break;
          }
        } else if (opened) {
          continue;
        } else if (ch === "(" || ch === "[" || (ch === "<" && seg[q + 1] !== "=")) {
          nest++;
        } else if (ch === ")" || ch === "]" || (ch === ">" && seg[q - 1] !== "-" && seg[q - 1] !== "=")) {
          if (--nest < 0) {
            done = true;
            break;
          }
        } else if (ch === ";" || (ch === "," && nest <= 0)) {
          done = true;
          break;
        }
      }
      if (done) break;
    }
    i = j;
  }
  return test;
}

// ---- paths ---------------------------------------------------------------------------------------

const TS_EXT = /\.(ts|tsx|js|jsx|mjs|cjs)$/;

function isTsProd(p) {
  return p.startsWith("src/") && TS_EXT.test(p) && !/\.test\./.test(p);
}

function isRustTestFile(p) {
  const base = p.slice(p.lastIndexOf("/") + 1);
  return /(^|_)tests?\.rs$/.test(base) || /\/(tests|benches|examples)\//.test(p);
}

/** Rust files that are test code because a parent declares them `#[cfg(test)] mod name;`
 *  (optionally with #[path = "..."]), and every file under such a module's directory. Read
 *  line-anchored from the raw text, so a commented-out declaration does not count. */
function rustTestModuleFiles(t) {
  if (t.testModules) return t.testModules;
  const rs = t.files.filter((f) => f.endsWith(".rs"));
  t.load(rs);
  const decl = /^[ \t]*#\[cfg\(\s*(?:all\(\s*)?test\b[^\]]*\]\s*((?:#\[[^\]]*\]\s*)*)(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*;/gm;
  const files = new Set();
  const dirs = [];
  const prod = new Set();
  const anyDecl = /^([ \t]*(?:#\[[^\]]*\]\s*)*)(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*;/gm;
  for (const p of rs) {
    const text = t.read(p);
    const dir = path.posix.dirname(p);
    const base = path.posix.basename(p);
    const modDir = ["lib.rs", "main.rs", "mod.rs"].includes(base) ? dir : `${dir}/${base.slice(0, -3)}`;
    // A module declared without #[cfg(test)] (on its own line or the attribute lines above it) and
    // outside a #[cfg(test)] item is production code, whatever its file is named.
    const lines = text.split("\n");
    const testLines = rustTestLines(codeOnly(text, "rs"));
    for (const m of text.matchAll(anyDecl)) {
      const line = text.slice(0, m.index + m[1].length).split("\n").length;
      if (testLines.has(line)) continue;
      let attrs = m[1];
      for (let k = line - 2; k >= 0 && /^\s*#\[/.test(lines[k]); k--) attrs = `${lines[k]}\n${attrs}`;
      if (/#\[cfg\(\s*(?:all\(\s*)?test\b/.test(attrs)) continue;
      const attr = /#\[\s*path\s*=\s*"([^"]+)"\s*\]/.exec(attrs);
      if (attr) prod.add(path.posix.normalize(`${dir}/${attr[1]}`));
      else {
        prod.add(`${modDir}/${m[2]}.rs`);
        prod.add(`${modDir}/${m[2]}/mod.rs`);
      }
    }
    if (!text.includes("cfg(")) continue;
    for (const m of text.matchAll(decl)) {
      const attr = /#\[\s*path\s*=\s*"([^"]+)"\s*\]/.exec(m[1]);
      if (attr) {
        files.add(path.posix.normalize(`${dir}/${attr[1]}`));
        continue;
      }
      files.add(`${modDir}/${m[2]}.rs`);
      files.add(`${modDir}/${m[2]}/mod.rs`);
      dirs.push(`${modDir}/${m[2]}/`);
    }
  }
  t.testModules = (f) => files.has(f) || dirs.some((d) => f.startsWith(d));
  t.prodModules = (f) => prod.has(f);
  return t.testModules;
}

/** A Rust file that is test code by name, by directory, or by a #[cfg(test)] mod declaration. */
function isRustTest(t, p) {
  const testModule = rustTestModuleFiles(t);
  if (t.prodModules(p)) return false;
  return isRustTestFile(p) || testModule(p);
}

const isProd = (t, p) =>
  isTsProd(p) || (RUST_PROD_ROOTS.some((r) => p.startsWith(r)) && p.endsWith(".rs") && !isRustTest(t, p));

/** Workspace member directories from the root Cargo.toml (`dir/*` globs expanded from the tree). */
function members(t) {
  const toml = t.read("Cargo.toml");
  if (toml === null) return [];
  const m = /^\s*members\s*=\s*\[([\s\S]*?)\]/m.exec(toml);
  if (!m) return [];
  const globs = [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
  const out = [];
  for (const g of globs) {
    if (g.endsWith("/*")) {
      const dir = g.slice(0, -1);
      const subs = new Set();
      for (const f of t.files) {
        const rest = f.startsWith(dir) ? f.slice(dir.length) : null;
        if (rest && /^[^/]+\/Cargo\.toml$/.test(rest)) subs.add(dir + rest.slice(0, rest.indexOf("/")));
      }
      out.push(...[...subs].sort());
    } else out.push(g.replace(/\/$/, ""));
  }
  return out;
}

function crateRoots(t, mems) {
  const out = [];
  for (const m of mems) {
    for (const f of t.files) {
      if (!f.startsWith(`${m}/src/`)) continue;
      const rest = f.slice(m.length + 5);
      if (rest === "lib.rs" || rest === "main.rs" || /^bin\/[^/]+\.rs$/.test(rest) || /^bin\/[^/]+\/main\.rs$/.test(rest)) out.push(f);
    }
  }
  return [...new Set(out)].sort();
}

const DENY_RE = /^[ \t]*#!\[\s*(?:cfg_attr\(\s*not\(\s*test\s*\)\s*,\s*)?deny\(([^)\]]*)\)/gm;

function hasUnwrapDeny(text) {
  const code = codeOnly(text, "rs");
  for (const m of code.matchAll(DENY_RE)) if (/\bclippy::unwrap_used\b/.test(m[1])) return true;
  return false;
}

// ---- inventories ---------------------------------------------------------------------------------

function expectCounts(t, mems) {
  const counts = {};
  const byMember = new Map(mems.map((m) => [m, []]));
  for (const f of t.files) {
    if (!f.endsWith(".rs") || isRustTest(t, f)) continue;
    const m = mems.find((x) => f.startsWith(`${x}/src/`));
    if (m) byMember.get(m).push(f);
  }
  t.load([...byMember.values()].flat());
  for (const [m, files] of byMember) {
    let n = 0;
    for (const f of files) {
      const code = codeOnly(t.read(f), "rs");
      const test = rustTestLines(code);
      code.split("\n").forEach((line, k) => {
        if (!test.has(k + 1)) n += (line.match(/\.expect\s*\(/g) ?? []).length;
      });
    }
    counts[m] = n;
  }
  return counts;
}

/** Registered command names (the last path segment), from the per-lane lists or lib.rs. */
function registry(t) {
  const lanes = t.files.filter((f) => /^src-tauri\/src\/commands\/l\d+\.rs$/.test(f)).sort();
  const paths = [];
  const open = "[$($acc)*";
  if (lanes.length) {
    t.load(lanes);
    for (const f of lanes) {
      const src = t.read(f);
      const at = src.indexOf(open);
      if (at < 0) continue;
      const end = src.indexOf("])", at);
      paths.push(...listPaths(src.slice(at + open.length, end < 0 ? undefined : end)));
    }
  } else {
    const lib = t.read("src-tauri/src/lib.rs") ?? "";
    const at = lib.indexOf("generate_handler![");
    if (at >= 0) paths.push(...listPaths(lib.slice(at + 18, lib.indexOf("]", at))));
  }
  return new Set(paths.map((p) => p.split("::").pop()));
}

function listPaths(body) {
  return body
    .split("\n")
    .map((l) => l.split("//")[0])
    .flatMap((l) => l.split(","))
    .map((s) => s.trim())
    // A path (`module::command`) or a bare name (a command brought in with `use`).
    .filter((s) => /^(?:[A-Za-z_]\w*::)*[A-Za-z_]\w*$/.test(s));
}

function aclNames(t) {
  const files = t.files.filter((f) => /^src-tauri\/permissions\/(l\d+-commands|main-window)\.toml$/.test(f));
  t.load(files);
  const names = new Set();
  for (const f of files) {
    const toml = t
      .read(f)
      .split("\n")
      .map((l) => l.replace(/^([^"#]*(?:"[^"]*"[^"#]*)*)#.*$/, "$1"))
      .join("\n");
    for (const m of toml.matchAll(/allow\s*=\s*\[([\s\S]*?)\]/g)) for (const s of m[1].matchAll(/"([^"]+)"/g)) names.add(s[1]);
  }
  return names;
}

function removedNames(t) {
  const src = t.read(REMOVED_FILE) ?? "";
  const m = /const\s+REMOVED\s*:[^=]*=\s*\[([\s\S]*?)\]\s*;/.exec(codeOnlyKeepStrings(src));
  return new Set(m ? [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]) : []);
}

// Comments blanked, strings kept (for reading string lists out of Rust source).
function codeOnlyKeepStrings(src) {
  return src.replace(/\/\*[\s\S]*?\*\//g, " ").replace(/(^|[^:"])\/\/.*$/gm, "$1");
}

/** name -> [{file, line, dataSource}] for every #[tauri::command] fn in src-tauri/src production code. */
function commandFns(t) {
  const files = t.files.filter((f) => f.startsWith("src-tauri/src/") && f.endsWith(".rs") && !isRustTest(t, f));
  t.load(files);
  const out = new Map();
  const fnRe = /^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_]\w*)\s*[<(]/;
  for (const f of files) {
    const raw = t.read(f).split("\n");
    const code = codeOnly(raw.join("\n"), "rs");
    const test = rustTestLines(code);
    code.split("\n").forEach((line, k) => {
      const m = fnRe.exec(line);
      if (!m || test.has(k + 1)) return;
      const block = [];
      // The doc comments and attributes directly above the fn (a comment line always belongs to
      // the block; a blank line or the end of the previous item ends it).
      for (let j = k - 1; j >= 0; j--) {
        const s = raw[j].trim();
        if (!s) break;
        if (!s.startsWith("//") && !s.startsWith("#[") && /[;{}]$/.test(s)) break;
        block.push(s);
      }
      if (!block.some((s) => /^#\[\s*tauri::command\b/.test(s))) return;
      const entry = { file: f, line: k + 1, dataSource: block.some((s) => /^\/\/\/\s*Data source:\s*\S/i.test(s)) };
      out.set(m[1], [...(out.get(m[1]) ?? []), entry]);
    });
  }
  return out;
}

export function measure(t) {
  const mems = members(t);
  const roots = crateRoots(t, mems);
  t.load(roots);
  const commands = [...registry(t)].sort();
  const fns = commandFns(t);
  return {
    rev: t.rev,
    commands,
    acl: aclNames(t).size,
    commands_without_data_source: commands.filter((c) => !(fns.get(c) ?? []).some((e) => e.dataSource)),
    crate_roots: roots,
    crate_roots_without_deny: roots.filter((r) => !hasUnwrapDeny(t.read(r))),
    expect_used: expectCounts(t, mems),
  };
}

// ---- baseline ------------------------------------------------------------------------------------

function parseBaseline(text, where) {
  let b;
  try {
    b = JSON.parse(text);
  } catch {
    throw new Error(`${BASELINE_PATH} at ${where} is not JSON`);
  }
  const lists = ["rule7_grandfathered_commands", "rule8_grandfathered_crate_roots"];
  if (b?.version !== 1 || !lists.every((k) => Array.isArray(b[k]) && b[k].every((s) => typeof s === "string"))) {
    throw new Error(`${BASELINE_PATH} at ${where} does not match schema v1`);
  }
  return b;
}

// ---- the check -----------------------------------------------------------------------------------

/** The path in a `+++ ` diff header (the text after `+++ `), or null for /dev/null. git appends a
 *  tab when the path has a space in it, and C-quotes a path with a control character, a quote or
 *  a backslash (core.quotePath=false keeps other bytes as they are). Throws on a header it cannot
 *  read, so a path is never silently skipped. */
export function parseDiffPath(rest) {
  if (rest === "/dev/null") return null;
  let p;
  if (rest.startsWith('"')) {
    const bytes = [];
    let i = 1;
    for (; i < rest.length && rest[i] !== '"'; i++) {
      if (rest[i] !== "\\") {
        const cp = rest.codePointAt(i);
        bytes.push(...Buffer.from(String.fromCodePoint(cp), "utf8"));
        if (cp > 0xffff) i++;
        continue;
      }
      const e = rest[++i];
      const simple = { a: 7, b: 8, t: 9, n: 10, v: 11, f: 12, r: 13, '"': 34, "\\": 92 };
      if (e in simple) bytes.push(simple[e]);
      else if (/^[0-7]{3}$/.test(rest.slice(i, i + 3))) {
        bytes.push(parseInt(rest.slice(i, i + 3), 8));
        i += 2;
      } else throw new Error(`unreadable quoted path in a diff header: ${safe(rest)}`);
    }
    if (rest[i] !== '"') throw new Error(`unterminated quoted path in a diff header: ${safe(rest)}`);
    p = Buffer.from(bytes).toString("utf8");
  } else p = rest.endsWith("\t") ? rest.slice(0, -1) : rest;
  if (!p.startsWith("b/")) throw new Error(`diff header path without the b/ prefix: ${safe(rest)}`);
  return p.slice(2);
}

/** Added lines per path, as [{line, text}] in head line numbers (git diff -U0). Hunk bodies are
 *  read by the line counts in their @@ header, so a content line that starts with `+++ ` or
 *  `--- ` is never taken for a file header. Every path read must be one `changed` lists: a
 *  header this parser misreads fails closed instead of skipping the file. */
function addedLines(root, base, head, changed) {
  // Explicit prefixes: a runner's diff.noprefix or diff.mnemonicPrefix config cannot move the paths.
  const diff = git(root, ["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--src-prefix=a/", "--dst-prefix=b/", "-U0", "-M", base, head, "--"]).toString("utf8");
  const known = new Set(changed.map((c) => c.path));
  const out = new Map();
  let file = null;
  let ln = 0;
  let oldLeft = 0;
  let newLeft = 0;
  for (const l of diff.split("\n")) {
    if (oldLeft > 0 || newLeft > 0) {
      if (l.startsWith("\\")) continue; // "\ No newline at end of file"
      if (l.startsWith("+") && newLeft > 0) {
        if (file !== null) out.get(file).push({ line: ln, text: l.slice(1) });
        ln++;
        newLeft--;
      } else if (l.startsWith("-") && oldLeft > 0) oldLeft--;
      else if (l.startsWith(" ") && oldLeft > 0 && newLeft > 0) {
        ln++;
        oldLeft--;
        newLeft--;
      } else throw new Error(`diff hunk ended early in ${safe(file ?? "a deleted file")}`);
      continue;
    }
    if (l.startsWith("diff --git ")) file = null;
    else if (l.startsWith("+++ ")) {
      file = parseDiffPath(l.slice(4));
      if (file !== null) {
        if (!known.has(file)) throw new Error(`diff header path is not a changed file: ${safe(file)}`);
        if (!out.has(file)) out.set(file, []);
      }
    } else if (l.startsWith("@@")) {
      const m = /^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(l);
      if (!m) throw new Error(`unreadable hunk header: ${safe(l)}`);
      oldLeft = m[1] === undefined ? 1 : Number(m[1]);
      ln = Number(m[2]);
      newLeft = m[3] === undefined ? 1 : Number(m[3]);
    }
  }
  if (oldLeft > 0 || newLeft > 0) throw new Error(`diff ended inside a hunk of ${safe(file ?? "a deleted file")}`);
  return out;
}

function changedFiles(root, base, head) {
  const z = git(root, ["diff", "--name-status", "-z", "-M", base, head, "--"]).toString("utf8").split("\0");
  const out = [];
  for (let i = 0; i < z.length - 1; ) {
    const st = z[i];
    if (st.startsWith("R") || st.startsWith("C")) {
      out.push({ status: st[0], path: z[i + 2] });
      i += 3;
    } else {
      out.push({ status: st[0], path: z[i + 1] });
      i += 2;
    }
  }
  return out;
}

// The identifiers a code-only line introduces: declarations and imported names (JSX text and
// ordinary uses are not new identifiers, and reading them would refuse honest UI copy).
const TS_DECL = /\b(?:const|let|var|function\*?|class|interface|type|enum|namespace)\s+([A-Za-z_$][\w$]*)/g;
const TS_DESTRUCT = /\b(?:const|let|var)\s*[{[]([^}\]=]*)/g;
const TS_IMPORT = /\bimport\s+(?:type\s+)?([^;]*?)\s*\bfrom\b/g;
const RS_DECL = /\b(?:fn|struct|enum|trait|type|mod|const|static|union|macro_rules!)\s+([A-Za-z_]\w*)/g;
const RS_LET = /\blet\s+(?:mut\s+)?([^=:;]*)/g;
const RS_USE = /\buse\s+([^;]*)/g;

export function declaredIds(line, lang) {
  const ids = [];
  const words = (s) => s.match(/[A-Za-z_$][\w$]*/g) ?? [];
  if (lang === "rs") {
    for (const m of line.matchAll(RS_DECL)) ids.push(m[1]);
    for (const m of line.matchAll(RS_LET)) ids.push(...words(m[1]));
    for (const m of line.matchAll(RS_USE)) ids.push(...words(m[1]));
  } else {
    for (const m of line.matchAll(TS_DECL)) ids.push(m[1]);
    for (const m of line.matchAll(TS_DESTRUCT)) ids.push(...words(m[1]));
    for (const m of line.matchAll(TS_IMPORT)) ids.push(...words(m[1]));
  }
  return [...new Set(ids)];
}

// Text that came from the PR (lines, names, paths) is printed with control characters replaced,
// so it can never start a line and so never forms a workflow command.
const clean = (s) => String(s).replace(/[\u0000-\u001f\u007f\u2028\u2029]/g, " ");
const safe = (s) => clean(s).slice(0, 160);

const key = (f) => `${f.rule}\u0000${f.file}\u0000${f.msg}`;

/** The whole-tree findings of one commit: the sim tripwire (Rule 1), the unwrap deny on every crate
 *  root (Rule 8) and the data source line on every registered command (Rule 7). */
function treeFindings(t, baseline) {
  const findings = [];
  const add = (rule, file, line, msg) => findings.push({ rule, file, line, msg });
  const H = t;
  // Rule 1 tripwire: the sim is reachable only through the bridge composition.
  const tsFiles = H.files.filter(isTsProd);
  H.load(tsFiles);
  // Bounded, so a file with many `import` words and no `;` cannot make the scan quadratic.
  const specRe = /\b(import|export)\s+(type\s+)?[^;]{0,4000}?\bfrom\s*(["'])([^"']{1,400})\3|\bimport\(\s*(["'`])([^"'`$]{1,400})\5\s*\)/g;
  for (const f of tsFiles) {
    if (f.startsWith(`${SIM_DIR}/`) || SIM_COMPOSITION.has(f)) continue;
    const text = H.read(f);
    for (const m of text.matchAll(specRe)) {
      const spec = m[4] ?? m[6];
      if (!spec.startsWith(".")) continue;
      const target = path.posix.normalize(path.posix.join(path.posix.dirname(f), spec));
      if (target !== SIM_DIR && !target.startsWith(`${SIM_DIR}/`)) continue;
      if (m[2] && !f.startsWith("src/bridge/tauri")) continue; // type-only, erased at build
      const line = text.slice(0, m.index).split("\n").length;
      add("sim bridge", f, line, `imports the web-dev sim (${safe(spec)}); only ${[...SIM_COMPOSITION].join(", ")} compose it`);
    }
  }
  const index = H.read("src/bridge/index.ts");
  if (index !== null) {
    const code = codeOnly(index, "ts");
    const simCall = code.search(/\bcreateSimBridge\s*\(/);
    // The "tauri" literal is blanked in code-only text, so the guard is matched in the raw text at
    // the offset code-only text found (code-only text keeps every offset).
    let guard = -1;
    for (const m of code.matchAll(/\bif\s*\(\s*BRIDGE_MODE\b/g)) {
      if (/^if\s*\(\s*BRIDGE_MODE\s*===\s*(["'])tauri\1\s*\)\s*\{?\s*return\b/.test(index.slice(m.index, m.index + 120))) {
        guard = m.index;
        break;
      }
    }
    if (simCall >= 0 && (guard < 0 || guard > simCall)) {
      add("sim bridge", "src/bridge/index.ts", code.slice(0, simCall).split("\n").length, "createSimBridge( is reached without first returning the Tauri bridge when BRIDGE_MODE is tauri");
    }
  }

  // Rule 8: the unwrap deny on every crate root.
  const roots = crateRoots(H, members(H));
  H.load(roots);
  for (const r of REQUIRED_ROOTS) if (!H.has(r)) add("Rule 8", r, 0, "a required crate root (LQ section 4.5) is missing");
  for (const r of roots) {
    if (hasUnwrapDeny(H.read(r))) continue;
    if (!REQUIRED_ROOTS.includes(r) && baseline.rule8_grandfathered_crate_roots.includes(r)) continue;
    add("Rule 8", r, 1, "crate root has no #![cfg_attr(not(test), deny(clippy::unwrap_used))]");
  }

  // Rule 7: a `/// Data source:` line on every registered command's function, or a grandfathered name.
  const fns = commandFns(H);
  for (const c of [...registry(H)].sort()) {
    const entries = fns.get(c) ?? [];
    if (entries.some((e) => e.dataSource) || baseline.rule7_grandfathered_commands.includes(c)) continue;
    const at = entries[0];
    add("Rule 7", at?.file ?? "src-tauri/src", at?.line ?? 0, `command ${c} has no \`/// Data source: ...\` line on its function${at ? "" : " (no #[tauri::command] fn found)"}`);
  }
  // Locked builds (LQ-WP17b, scripts/ci/lq/cargo-overrides.mjs): every workflow builds Rust as
  // Cargo.lock and the checked-in cargo config say.
  const wfs = H.files.filter(isWorkflowPath);
  H.load(wfs);
  for (const f of cargoFindings(wfs.map((p) => ({ path: p, text: H.read(p) })))) add("locked builds", f.file, f.line, f.msg);
  return findings;
}

export function check({ root, base, head }) {
  const findings = [];
  const warnings = [];
  const add = (rule, file, line, msg) => findings.push({ rule, file, line, msg });
  const B = tree(root, base);
  const H = tree(root, head);

  // Baseline: the base's, or the head's when the base has none.
  let baseline;
  const bText = B.read(BASELINE_PATH);
  const hText = H.read(BASELINE_PATH);
  if (bText !== null) {
    baseline = parseBaseline(bText, "the base");
    if (hText === null) add("baseline", BASELINE_PATH, 0, "the baseline is deleted");
    else if (hText !== bText) {
      const hb = parseBaseline(hText, "the head");
      for (const k of ["rule7_grandfathered_commands", "rule8_grandfathered_crate_roots"]) {
        const grown = hb[k].filter((x) => !baseline[k].includes(x));
        if (grown.length) add("baseline", BASELINE_PATH, 0, `${k} may only shrink; added: ${grown.map(safe).join(", ")}`);
      }
    }
  } else if (hText !== null) baseline = parseBaseline(hText, "the head (bootstrap: the base has none)");
  else throw new Error(`no ${BASELINE_PATH} at the base or the head`);

  // Rule 1 and Rule 5 (diff).
  const changed = changedFiles(root, base, head);
  const added = addedLines(root, base, head, changed);
  for (const { status, path: p } of changed) {
    if ((status === "A" || status === "R" || status === "C") && isProd(H, p) && !p.startsWith(`${SIM_DIR}/`)) {
      const name = p.slice(p.lastIndexOf("/") + 1);
      if (/mock|stub|fake/i.test(name)) add("Rule 1", p, 0, "new production file named mock, stub or fake");
    }
    if (status !== "D" && /^(docs|\.agentile)\/.*\.md$/.test(p)) {
      const text = H.read(p) ?? "";
      const fm = /^---\r?\n([\s\S]*?)\r?\n---\s*(\r?\n|$)/.exec(text);
      const keys = new Set(fm ? [...fm[1].matchAll(/^([A-Za-z_][\w-]*)\s*:\s*\S/gm)].map((m) => m[1]) : []);
      const missing = DOC_KEYS.filter((k) => !keys.has(k));
      if (missing.length) add("Rule 5", p, 1, `frontmatter missing ${missing.join(", ")}`);
    }
  }
  for (const [p, lines] of added) {
    if (!isProd(H, p) || !lines.length) continue;
    const lang = p.endsWith(".rs") ? "rs" : "ts";
    const code = codeOnly(H.read(p) ?? "", lang).split("\n");
    const test = lang === "rs" ? rustTestLines(code.join("\n")) : new Set();
    for (const { line, text } of lines) {
      if (test.has(line)) continue;
      const c = code[line - 1] ?? "";
      const marker = /\b(TODO|FIXME|XXX)\b/.exec(text);
      if (marker) add("Rule 1", p, line, `${marker[1]} marker added: ${safe(text.trim())}`);
      const mac = /\b(todo|unimplemented)!\s*\(/.exec(c);
      if (mac) add("Rule 1", p, line, `${mac[1]}!( added: ${safe(text.trim())}`);
      if (!p.startsWith(`${SIM_DIR}/`)) {
        for (const id of declaredIds(c, lang)) {
          if (/mock|stub|fake/i.test(id)) add("Rule 1", p, line, `new identifier ${safe(id)} (mock, stub or fake) in a production path`);
        }
      }
    }
  }

  // Rule 8: no added lint attribute lifts the unwrap deny in any production Rust file of a
  // workspace member (its src/ minus test code) or of the three app roots. Read on the whole file,
  // so an attribute split over lines is found when any of its lines is added.
  const hm = members(H);
  const liftScope = (p) =>
    p.endsWith(".rs") && (RUST_PROD_ROOTS.some((r) => p.startsWith(r)) || hm.some((m) => p.startsWith(`${m}/src/`))) && !isRustTest(H, p);
  for (const [p, lines] of added) {
    if (!lines.length || !liftScope(p)) continue;
    const code = codeOnly(H.read(p) ?? "", "rs");
    const test = rustTestLines(code);
    const addedAt = new Set(lines.map((x) => x.line));
    for (const m of code.matchAll(LIFT_RE)) {
      const first = code.slice(0, m.index).split("\n").length;
      const last = first + (m[0].match(/\n/g) ?? []).length;
      // `cfg_attr(test, allow(...))` applies to test builds only, where the deny is off anyway.
      if (/^#!?\[\s*cfg_attr\s*\(\s*test\s*,/.test(m[0])) continue;
      let hit = 0;
      for (let k = first; k <= last && !hit; k++) if (addedAt.has(k) && !test.has(k)) hit = k;
      if (!hit) continue;
      const shown = (H.read(p) ?? "").split("\n").slice(first - 1, last).join(" ").replace(/\s+/g, " ").trim();
      add("Rule 8", p, first, `a lint attribute that lifts the unwrap deny was added: ${safe(shown)}`);
    }
  }

  // Tree checks (the sim tripwire, the unwrap deny, the data source lines) judge the whole head
  // tree. A finding that the base has too was not made by this change: it is printed as a warning
  // (fix it where it landed), so one bad merge cannot refuse every open PR.
  const atBase = new Set(treeFindings(B, baseline).map(key));
  for (const f of treeFindings(H, baseline)) (atBase.has(key(f)) ? warnings : findings).push(f);

  // Rule 8: the .expect( count per member crate never goes up.
  const bCounts = expectCounts(B, members(B));
  const hCounts = expectCounts(H, hm);
  for (const [m, n] of Object.entries(hCounts)) {
    const was = bCounts[m] ?? 0;
    if (n > was) add("Rule 8", m, 0, `production .expect( count ${was} -> ${n} in ${m} (never up: return the error instead)`);
  }

  // The IPC surface (base vs head).
  const bCmds = registry(B);
  const hCmds = registry(H);
  const acl = aclNames(H);
  const removed = removedNames(H);
  for (const c of [...hCmds].sort()) {
    if (!bCmds.has(c) && !acl.has(c)) add("IPC", "src-tauri/permissions", 0, `command ${c} is registered but not in the ACL (src-tauri/permissions/l*-commands.toml)`);
  }
  for (const c of [...bCmds].sort()) {
    if (!hCmds.has(c) && !removed.has(c)) add("IPC", REMOVED_FILE, 0, `command ${c} was removed but is not named in REMOVED (${REMOVED_FILE}), so it could return silently`);
  }

  return { findings, warnings, summary: { commands: hCmds.size, acl: acl.size, expect_used: hCounts, crate_roots: crateRoots(H, hm).length } };
}

function report({ findings, warnings, summary }) {
  const gh = Boolean(process.env.GITHUB_ACTIONS);
  const esc = (s) => String(s).replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
  const escProp = (s) => esc(s).replace(/:/g, "%3A").replace(/,/g, "%2C");
  for (const f of findings) {
    const where = f.line ? `${f.file}:${f.line}` : f.file;
    console.log(`${f.rule}: ${safe(where)}: ${clean(f.msg)}`);
    if (gh) {
      const loc = f.line ? `file=${escProp(clean(f.file))},line=${f.line},` : `file=${escProp(clean(f.file))},`;
      console.log(`::error ${loc}title=${escProp(`lq / ratchet (${f.rule})`)}::${esc(clean(f.msg))}`);
    }
  }
  for (const f of warnings) {
    const where = f.line ? `${f.file}:${f.line}` : f.file;
    console.log(`warning (already at the base, not this change): ${f.rule}: ${safe(where)}: ${clean(f.msg)}`);
    if (gh) console.log(`::warning title=${escProp(`lq / ratchet (${f.rule}, already at the base)`)}::${esc(clean(`${where}: ${f.msg}`))}`);
  }
  const s = `commands ${summary.commands}, ACL ${summary.acl}, crate roots ${summary.crate_roots}, expect_used ${JSON.stringify(summary.expect_used)}`;
  if (findings.length) {
    console.log(`static ratchets: refused (${findings.length} finding${findings.length === 1 ? "" : "s"}); ${s}`);
    return 1;
  }
  console.log(`static ratchets: pass; ${s}`);
  return 0;
}

// ---- self-test -----------------------------------------------------------------------------------

/** Seeds one violation of each rule into a scratch repository and proves each is found, and that
 *  the clean base passes against itself. */
export function selfTest() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "lq-static-self-"));
  const w = (rel, text) => {
    fs.mkdirSync(path.join(dir, path.dirname(rel)), { recursive: true });
    fs.writeFileSync(path.join(dir, rel), text);
  };
  const g = (...a) => git(dir, a).toString("utf8").trim();
  try {
    g("init", "-q", "-b", "main");
    g("config", "user.email", "self-test@example.invalid");
    g("config", "user.name", "self-test");
    g("config", "commit.gpgsign", "false");
    const deny = "#![cfg_attr(not(test), deny(clippy::unwrap_used))]\n";
    const laneSrc = (cmds) => `macro_rules! v60_commands_l0 {\n    ($($rest:ident)* [$($acc:tt)*]) => {\n        $crate::v60_commands_next!($($rest)* [$($acc)*\n${cmds.map((c) => `            a::${c},\n`).join("")}        ])\n    };\n}\n`;
    const aclSrc = (cmds) => `[[permission]]\ncommands.allow = [${cmds.map((c) => `"${c}"`).join(", ")}]\n`;
    w("Cargo.toml", '[workspace]\nmembers = ["src-tauri", "kit", "components", "templates/renderer"]\n');
    for (const r of REQUIRED_ROOTS) w(r, deny);
    w("src-tauri/src/commands/l0.rs", laneSrc(["one", "two"]));
    w("src-tauri/permissions/l0-commands.toml", aclSrc(["one", "two"]));
    w(REMOVED_FILE, "const REMOVED: [&str; 0] = [];\n");
    w("src-tauri/src/a.rs", "/// Data source: x.\n#[tauri::command]\npub fn one() {}\n\n/// Data source: y.\n#[tauri::command]\npub fn two() {}\n");
    w("src/shell/a.ts", "export const a = 1;\n");
    w("src/bridge/tauri/index.ts", "export const t = 1;\n");
    w(BASELINE_PATH, JSON.stringify({ version: 1, rule7_grandfathered_commands: [], rule8_grandfathered_crate_roots: [] }));
    g("add", "-A");
    g("commit", "-q", "-m", "base");
    const base = g("rev-parse", "HEAD");
    const clean = check({ root: dir, base, head: base });
    if (clean.findings.length) return { ok: false, why: `the clean base is refused: ${JSON.stringify(clean.findings)}` };
    // One commit with a seed per rule.
    w("src/shell/a.ts", "export const a = 1; // TODO wire later\nexport const fakeReply = 2;\n");
    w("src/shell/mockClient.ts", "export const c = 1;\n");
    w("src-tauri/src/b.rs", "pub fn later() {\n    todo!()\n}\npub fn p() -> u8 {\n    \"1\".parse().expect(\"n\")\n}\n");
    w("kit/src/lib.rs", "pub fn k() {}\n");
    w("templates/renderer/src/lib.rs", `${deny}#[allow(clippy::unwrap_used)]\npub fn r() {}\n`);
    w("docs/new.md", "# no frontmatter\n");
    w("src-tauri/src/commands/l0.rs", laneSrc(["one", "three"]));
    w("src-tauri/src/a.rs", "/// Data source: x.\n#[tauri::command]\npub fn one() {}\n\n#[tauri::command]\npub fn three() {}\n");
    w("src/bridge/tauri/index.ts", 'import { s } from "../sim";\nexport const t = s;\n');
    g("add", "-A");
    g("commit", "-q", "-m", "seeds");
    const seeded = check({ root: dir, base, head: "HEAD" });
    const want = [
      ["Rule 1", "src/shell/a.ts", /TODO/],
      ["Rule 1", "src/shell/a.ts", /fakeReply/],
      ["Rule 1", "src/shell/mockClient.ts", /named mock/],
      ["Rule 1", "src-tauri/src/b.rs", /todo!\(/],
      ["Rule 8", "src-tauri", /expect\( count 0 -> 1/],
      ["Rule 8", "kit/src/lib.rs", /unwrap_used/],
      ["Rule 8", "templates/renderer/src/lib.rs", /lifts the unwrap deny/],
      ["Rule 5", "docs/new.md", /created, branch, author, status/],
      ["Rule 7", "src-tauri/src/a.rs", /three/],
      ["IPC", "src-tauri/permissions", /three.*ACL/],
      ["IPC", REMOVED_FILE, /two.*REMOVED/],
      ["sim bridge", "src/bridge/tauri/index.ts", /sim/],
    ];
    for (const [rule, file, re] of want) {
      if (!seeded.findings.some((f) => f.rule === rule && f.file === file && re.test(f.msg))) {
        return { ok: false, why: `seeded ${rule} violation in ${file} (${re}) was not found` };
      }
    }
    return { ok: true, why: `${want.length} seeded violations found; the clean base passes` };
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

// ---- CLI -----------------------------------------------------------------------------------------

function parseArgs(argv) {
  const o = {};
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i];
    if (!["--root", "--base", "--head", "--rev", "--out"].includes(k) || argv[i + 1] === undefined) throw new UsageError(`bad flag: ${k}`);
    o[k.slice(2)] = argv[++i];
  }
  return o;
}

export function main(argv) {
  if (argv[0] === "--self-test") {
    const r = selfTest();
    console.log(`static-ratchets self-test: ${r.ok ? "ok" : "FAILED"} (${r.why})`);
    return r.ok ? 0 : 1;
  }
  const cmd = argv[0];
  const o = parseArgs(argv.slice(1));
  const root = path.resolve(o.root ?? ".");
  if (cmd === "check") {
    if (!o.base) throw new UsageError("check needs --base <ref>");
    const base = resolveRev(root, o.base);
    const head = resolveRev(root, o.head ?? "HEAD");
    return report(check({ root, base, head }));
  }
  if (cmd === "measure" || cmd === "baseline") {
    const rev = resolveRev(root, o.rev ?? "HEAD");
    const m = measure(tree(root, rev));
    if (cmd === "measure") {
      console.log(JSON.stringify(m, null, 2));
      return 0;
    }
    if (!o.out) throw new UsageError("baseline needs --out <file>");
    const b = {
      version: 1,
      rev,
      note: "LQ-WP17 grandfathered names. Lists only shrink (static-ratchets.mjs refuses a PR that grows one). Regenerate with `static-ratchets.mjs baseline --rev <main sha> --out <this file>` and keep only removals.",
      rule7_grandfathered_commands: m.commands_without_data_source,
      rule8_grandfathered_crate_roots: m.crate_roots_without_deny.filter((r) => !REQUIRED_ROOTS.includes(r)),
    };
    fs.writeFileSync(o.out, `${JSON.stringify(b, null, 2)}\n`);
    return 0;
  }
  throw new UsageError("usage: static-ratchets.mjs check --base <ref> [--head <ref>] [--root <dir>] | measure [--rev <ref>] | baseline --out <file> [--rev <ref>] | --self-test");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (e) {
    console.error(`static-ratchets: ${safe(e.message)}`);
    process.exitCode = e instanceof UsageError ? 2 : 1;
  }
}
