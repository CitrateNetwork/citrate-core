#!/usr/bin/env node
// created: 2026-11-29 | branch: feat/v60-lq-wp17b-cargo-overrides
// author: Larry Klosowski (LQ lane, LQ-WP17b; Claude Opus 5.5)
// status: active
//
// Locked builds (LQ-WP17b): a tree rule of lq / ratchet's static part (static-ratchets.mjs). A
// workflow builds Rust exactly as Cargo.lock and the checked-in cargo config say:
//
//   - every cargo build-type command (build, test, clippy, check, run, install, doc, rustc, bench,
//     package, publish, fetch, vendor) passes --locked or --frozen before any `--`;
//   - every `tauri build` passes --locked (or --frozen) to cargo after its `--`, and never swaps
//     the runner (--runner, -r, or a "runner" key in an inline --config);
//   - no cargo --config or -Z flag;
//   - no assignment (YAML env key, export, inline VAR=, a GITHUB_ENV line, PowerShell $env:) of an
//     env var that changes what cargo or rustc build: RUSTFLAGS, RUSTDOCFLAGS and their ENCODED
//     forms, RUSTC, RUSTC_WRAPPER, RUSTC_WORKSPACE_WRAPPER, RUSTC_LINKER,
//     RUSTC_BOOTSTRAP (nightly features on stable), CARGO_HOME, CARGO_BUILD_*, CARGO_PROFILE_*, CARGO_TARGET_<triple>_{RUSTFLAGS,LINKER,RUNNER,AR},
//     CARGO_SOURCE_*, CARGO_REGISTRIES_*, CARGO_REGISTRY_*, CARGO_UNSTABLE_*, CARGO_ALIAS_*,
//     CARGO_NET_OFFLINE. Allowed: CARGO_NET_GIT_FETCH_WITH_CLI, CARGO_TERM_*, CARGO_TARGET_DIR,
//     CARGO_INCREMENTAL (none changes the crates or flags a build uses), and the toolchain choice
//     (RUSTUP_TOOLCHAIN, cargo +<toolchain>): the repo has no rust-toolchain.toml, so each workflow
//     already picks its toolchain with the pinned toolchain action;
//   - no mention of .cargo/config (a workflow never writes one).
//
// Known edges (documented, not checked): a script a workflow runs (scripts/build-sidecar.sh has its
// own --locked tests), a cargo action step (`uses:` with a `command:` input; none today), an env
// map built from an expression (`env: ${{ fromJSON(...) }}`), and a
// command assembled at run time (`$CMD build`) are not read. Full-line comments are skipped.
//
// Data source (Rule 7): the workflow texts handed in (static-ratchets.mjs reads them from the
// judged commit with git cat-file; nothing here runs or reads the work tree).
//
// Usage: node scripts/ci/lq/cargo-overrides.mjs --self-test. Zero dependencies.

import path from "node:path";
import { fileURLToPath } from "node:url";

export const isWorkflowPath = (p) => /^\.github\/workflows\/[^/]+\.ya?ml$/.test(p);

const BUILD_SUBS = new Set(["build", "test", "clippy", "check", "run", "install", "doc", "rustc", "bench", "package", "publish", "fetch", "vendor", "fix", "nextest", "llvm-cov"]);
const LOCK_FLAGS = new Set(["--locked", "--frozen"]);
// cargo's built-in aliases (review of #1059: `cargo b` slipped through).
const ALIASES = { b: "build", c: "check", t: "test", r: "run", d: "doc" };
// Subcommands that rewrite Cargo.lock or the manifests, after which --locked proves nothing.
const LOCK_WRITERS = new Set(["update", "generate-lockfile", "add", "remove", "upgrade"]);
const ENV_NAMES = String.raw`(?:RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|RUSTDOCFLAGS|CARGO_ENCODED_RUSTDOCFLAGS|RUSTC|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|RUSTC_LINKER|RUSTC_BOOTSTRAP|CARGO_HOME|CARGO_BUILD_\w+|CARGO_PROFILE_\w+|CARGO_TARGET_[A-Z0-9_]+_(?:RUSTFLAGS|LINKER|RUNNER|AR)|CARGO_SOURCE_\w+|CARGO_REGISTRIES_\w+|CARGO_REGISTRY_\w+|CARGO_UNSTABLE_\w+|CARGO_ALIAS_\w+|CARGO_NET_OFFLINE)(?!\w)`;
// An assignment, not a read. YAML env keys (`NAME: v`, `"NAME": v`, in a block or flow map, at a key
// position only) and PowerShell forms ($env:NAME =, SetEnvironmentVariable, Set-Item / New-Item env:)
// ignore case, as Windows env names do. Shell forms (`NAME=`, `NAME+=`, export, a GITHUB_ENV line)
// are case-sensitive. A read ($NAME, ${NAME:-x}, env.NAME) is no assignment.
const ENV_KEY = new RegExp(String.raw`(?:^\s*(?:-\s+)?|[{,]\s*)["']?${ENV_NAMES}["']?\s*:(?:\s|$)`, "i");
const ENV_SH = new RegExp(String.raw`(?<![\w$.:])(?<!\$\{)["']?${ENV_NAMES}\+?=(?!=)`);
const ENV_PS = new RegExp(String.raw`\$env:${ENV_NAMES}\s*\+?=(?!=)|SetEnvironmentVariable\(\s*["']${ENV_NAMES}["']|(?:Set|New)-Item\b[^;\n]*\benv:\\?${ENV_NAMES}\b`, "i");
const CARGO_WORD = /^(?:.*[\/\\])?cargo(?:\.exe)?$/i;
const TAURI_WORD = /^(?:(?:.*\/)?tauri|@tauri-apps\/cli(?:@\S*)?)$/;
// Commands that write a file named on their line (review: rm, cp onto, curl -o, git checkout -- ...).
const WRITERS = new Set(["rm", "mv", "cp", "tee", "truncate", "ln", "dd", "install", "touch", "curl", "wget", "checkout", "restore", "set-content", "out-file", "copy-item", "move-item", "remove-item", "new-item"]);

// Text from an unquoted ` #` to the end of the line is a shell comment (review: `cargo build # --locked`).
function stripComment(s) {
  let q = null;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (q) { if (c === "\\" && q === '"') i++; else if (c === q) q = null; continue; }
    if (c === "'" || c === '"') q = c;
    else if (c === "#" && (i === 0 || /\s/.test(s[i - 1]))) return s.slice(0, i);
  }
  return s;
}
// A YAML scalar that is wholly quoted is the command inside the quotes.
function unquoteScalar(v) {
  const t = v.trim();
  if (/^"(?:[^"\\]|\\.)*"$/.test(t)) return t.slice(1, -1).replace(/\\(.)/g, "$1");
  if (/^'(?:[^']|'')*'$/.test(t)) return t.slice(1, -1).replace(/''/g, "'");
  return v;
}
// Fail closed (review round 2 of #1059): quotes are dropped rather than skipped, so a command inside
// `bash -lc "..."`, `eval "..."`, "$(...)" or `echo "..." | bash` is read like any other, and every
// cargo or tauri word anywhere in a segment is judged, whatever precedes it (if, then, do, !, {,
// timeout N, time -p, &, sudo, ...). A message segment (echo, printf, Write-Host) is skipped unless
// the line pipes into a shell or eval; a $(...) inside it is its own segment and is judged.
const segmentsOf = (s) => s.replace(/["'`]/g, " ").replace(/\$\(|[()]/g, " ; ").split(/;|&&|\|\||\||&|\n/).map((x) => x.trim().split(/\s+/).filter(Boolean));

/** The logical lines of a workflow: full-line comments dropped, backslash (bash) and backtick
 *  (PowerShell) continuations joined, each with its first line number. */
function logicalLines(text) {
  const out = [];
  let cur = null;
  String(text || "").split("\n").forEach((raw, i) => {
    if (cur === null && /^\s*#/.test(raw)) return;
    const cont = /(?:\\|\s`)\s*$/.test(raw);
    const piece = cont ? raw.replace(/(?:\\|`)\s*$/, " ") : raw;
    if (cur === null) cur = { line: i + 1, text: piece };
    else cur.text += ` ${piece.trim()}`;
    if (!cont) { out.push(cur); cur = null; }
  });
  if (cur) out.push(cur);
  return out;
}

function cargoErrors(tokens) {
  const errs = [];
  const dd = tokens.indexOf("--");
  const own = dd < 0 ? tokens : tokens.slice(0, dd);
  if (own.some((t) => t === "--config" || t.startsWith("--config="))) errs.push("cargo --config overrides the checked-in cargo config");
  if (own.some((t) => /^-Z/.test(t))) errs.push("cargo -Z (an unstable flag) changes the build");
  let sub = null;
  for (let i = 1; i < own.length; i++) {
    const t = own[i];
    if (t === "--config" || t === "-Z" || t === "--color" || t === "-C") { i++; continue; }
    if (t.startsWith("-") || t.startsWith("+")) continue;
    sub = t;
    break;
  }
  if (sub && ALIASES[sub]) sub = ALIASES[sub];
  if (sub === "metadata" && !own.includes("--no-deps") && !own.some((t) => LOCK_FLAGS.has(t))) errs.push("cargo metadata without --no-deps or --locked can rewrite a stale Cargo.lock");
  if (sub === "tree" && !own.some((t) => LOCK_FLAGS.has(t) || t === "--offline")) errs.push("cargo tree without --locked can rewrite a stale Cargo.lock");
  if (sub && LOCK_WRITERS.has(sub)) errs.push(`cargo ${sub} rewrites Cargo.lock or the manifests (a build after it is not the committed lock)`);
  if (sub && BUILD_SUBS.has(sub) && !own.some((t) => LOCK_FLAGS.has(t))) errs.push(`cargo ${sub} without --locked or --frozen (the build must use Cargo.lock as committed)`);
  return errs;
}

function tauriErrors(tokens, raw) {
  const errs = [];
  const dd = tokens.indexOf("--");
  const own = dd < 0 ? tokens : tokens.slice(0, dd);
  const cargo = dd < 0 ? [] : tokens.slice(dd + 1);
  if (own.some((t) => t === "-r" || t === "--runner" || t.startsWith("--runner=")) || /"runner"\s*:/.test(raw)) errs.push("tauri build swaps the cargo runner (--runner, -r or a \"runner\" config key)");
  if (!cargo.some((t) => LOCK_FLAGS.has(t))) errs.push("tauri build does not pass --locked (or --frozen) to cargo after `--`");
  if (cargo.some((t) => t === "--config" || t.startsWith("--config="))) errs.push("tauri build passes cargo --config after `--`");
  if (cargo.some((t) => /^-Z/.test(t))) errs.push("tauri build passes cargo -Z after `--`");
  return errs;
}

/** [{ file, line, msg }] for workflow files in `files` ([{ path, text }]). */
export function cargoFindings(files) {
  const out = [];
  for (const { path: file, text } of files) {
    if (!isWorkflowPath(file)) continue;
    for (const { line, text: raw } of logicalLines(text)) {
      const add = (msg) => out.push({ file, line, msg });
      const env = ENV_KEY.exec(raw) || ENV_SH.exec(raw) || ENV_PS.exec(raw);
      if (env) add(`sets ${(new RegExp(ENV_NAMES, "i").exec(env[0]) || [""])[0]}, which changes what cargo or rustc build`);
      if (/\.cargo\/config/.test(raw)) add("names .cargo/config (a workflow never writes cargo config; the repo's own is the only one)");
      // The command text of the line: a run: value (block, quoted or in a flow-map step), or a plain
      // line inside a run block; any other YAML mapping line (a step name, an if:, a with:) is not one.
      let cmd = null;
      const flow = /[{,]\s*["']?run["']?\s*:\s*("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^,}]+)/.exec(raw);
      const key = /^\s*(?:-\s+)?["']?([A-Za-z_][\w-]*)["']?\s*:(?:\s|$)/.exec(raw);
      if (flow) cmd = unquoteScalar(flow[1]);
      else if (key) cmd = key[1] === "run" ? unquoteScalar(raw.slice(raw.indexOf(":", key.index + key[0].indexOf(key[1])) + 1)) : null;
      else cmd = raw;
      if (cmd === null) continue;
      cmd = stripComment(cmd);
      // A message (echo, printf, Write-Host/Output) names commands without running them, unless the
      // line pipes it into a shell or eval (review: `echo "cargo build" | bash`).
      const runsText = /\|\s*(?:sudo\s+)?(?:ba|z|da)?sh\b|\|\s*(?:pwsh|iex|Invoke-Expression)\b|\beval\b/i.test(cmd);
      if (/[^-]>\s*\S*Cargo\.lock\b/.test(cmd)) add("writes or removes Cargo.lock (a build after it is not the committed lock)");
      for (const tokens of segmentsOf(cmd)) {
        // A copy or link writes only its last path argument (copying the lock out is a read).
        const isLock = (x) => /(^|\/)Cargo\.lock$/.test(x);
        const paths = tokens.filter((x) => !x.startsWith("-"));
        const lockWrite = tokens.some(isLock) && tokens.some((x, i) => {
          const w = x.toLowerCase();
          if (["cp", "mv", "install", "ln"].includes(w)) return isLock(paths[paths.length - 1] || "");
          return WRITERS.has(w) || /^-[ioO]$/.test(x);
        });
        if (lockWrite) add("writes or removes Cargo.lock (a build after it is not the committed lock)");
        if (!runsText && /^(?:echo|printf|Write-Host|Write-Output)$/i.test(tokens[0] || "")) continue;
        for (let i = 0; i < tokens.length; i++) {
          if (TAURI_WORD.test(tokens[i]) && (tokens[i + 1] === "build" || (tokens[i + 1] === "--" && tokens[i + 2] === "build"))) {
            for (const m of tauriErrors(tokens.slice(tokens[i + 1] === "build" ? i + 2 : i + 3), raw)) add(m);
            break;
          }
          if (CARGO_WORD.test(tokens[i])) {
            // This command's own words: up to the next cargo or tauri word.
            let end = tokens.length;
            for (let j = i + 1; j < tokens.length; j++) if (CARGO_WORD.test(tokens[j]) || TAURI_WORD.test(tokens[j])) { end = j; break; }
            for (const m of cargoErrors(["cargo", ...tokens.slice(i + 1, end)])) add(m);
          }
        }
      }
    }
  }
  return out;
}

export function selfTest() {
  const failures = [], lines = [];
  const want = (label, cond) => (cond ? lines : failures).push(label);
  const f = (run) => cargoFindings([{ path: ".github/workflows/t.yml", text: `jobs:\n  a:\n    steps:\n      - run: ${run}\n` }]);
  want("an unlocked cargo build is refused", f("cargo build --release").length === 1);
  want("a locked cargo build passes", f("cargo build --release --locked").length === 0);
  want("a tauri build without -- --locked is refused", f("npx tauri build --config a.json").length === 1);
  want("a tauri build with -- --locked passes", f("npx tauri build --config a.json -- --locked").length === 0);
  want("RUSTFLAGS is refused", f("RUSTFLAGS=-Cx cargo build --locked").length === 1);
  want("CARGO_TARGET_DIR is allowed", f("CARGO_TARGET_DIR=t cargo build --locked").length === 0);
  return { failures, lines };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv[2] !== "--self-test") { console.error("usage: cargo-overrides.mjs --self-test"); process.exit(2); }
  const r = selfTest();
  for (const l of r.lines) console.log(`  ok: ${l}`);
  for (const l of r.failures) console.log(`  SELFTEST FAIL: ${l}`);
  console.log(r.failures.length ? "SELFTEST: FAIL" : "SELFTEST: PASS");
  process.exit(r.failures.length ? 1 : 0);
}
