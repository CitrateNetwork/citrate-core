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

const BUILD_SUBS = new Set(["build", "test", "clippy", "check", "run", "install", "doc", "rustc", "bench", "package", "publish", "fetch", "vendor"]);
const LOCK_FLAGS = new Set(["--locked", "--frozen"]);
// cargo's built-in aliases (review of #1059: `cargo b` slipped through).
const ALIASES = { b: "build", c: "check", t: "test", r: "run", d: "doc" };
// Subcommands that rewrite Cargo.lock or the manifests, after which --locked proves nothing.
const LOCK_WRITERS = new Set(["update", "generate-lockfile", "add", "remove", "upgrade"]);
// Words that run the next word as the command.
const WRAPPERS = new Set(["env", "exec", "time", "command", "sudo", "nohup", "nice", "ionice", "stdbuf", "xargs"]);
const ENV_NAMES = String.raw`(?:RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|RUSTDOCFLAGS|CARGO_ENCODED_RUSTDOCFLAGS|RUSTC|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|RUSTC_LINKER|RUSTC_BOOTSTRAP|CARGO_HOME|CARGO_BUILD_\w+|CARGO_PROFILE_\w+|CARGO_TARGET_[A-Z0-9_]+_(?:RUSTFLAGS|LINKER|RUNNER|AR)|CARGO_SOURCE_\w+|CARGO_REGISTRIES_\w+|CARGO_REGISTRY_\w+|CARGO_UNSTABLE_\w+|CARGO_ALIAS_\w+|CARGO_NET_OFFLINE)`;
// An assignment, not a read: `NAME=`, `NAME+=`, `NAME: v` or `"NAME": v` (a YAML key, block or flow
// map), `$env:NAME =`, PowerShell's SetEnvironmentVariable / Set-Item / New-Item on env:. A read
// ($NAME, ${NAME:-x}, env.NAME) is preceded by $, ${ or . and is no assignment. PowerShell and Windows
// env names are case-insensitive, so those forms are matched ignoring case.
const ENV_SET = new RegExp(String.raw`(?<![\w$.:])(?<!\$\{)["']?${ENV_NAMES}["']?(?:\+?=(?!=)|\s*:(?:\s|$))`);
const ENV_SET_PS = new RegExp(String.raw`\$env:${ENV_NAMES}\s*\+?=(?!=)|SetEnvironmentVariable\(\s*["']${ENV_NAMES}["']|(?:Set|New)-Item\b[^;\n]*\benv:\\?${ENV_NAMES}\b`, "i");

// Shell segments end at ; && || | ( ) and newlines; quoted text is blanked so a message that names
// a command is not one (the flag outside the quotes stays visible).
const blankQuotes = (s) => s.replace(/'[^']*'|"(?:[^"\\]|\\.)*"/g, "Q");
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
// The commands inside `bash -c '...'` / `sh -c "..."`, scanned as their own lines.
const shellC = (s) => [...s.matchAll(/\b(?:ba|z|da)?sh\s+-c\s+(['"])(.*?)\1/g)].map((m) => m[2]);
const segments = (s) => s.split(/;|&&|\|\||\||\(|\)|`/);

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
      const env = ENV_SET.exec(raw) || ENV_SET_PS.exec(raw);
      if (env) add(`sets ${env[0].replace(/^\$env:|^\W*|["']/gi, "").replace(/\s*\+?[=:(].*$/, "").replace(/^.*env:\\?/i, "").trim()}, which changes what cargo or rustc build`);
      if (/\.cargo\/config/.test(raw)) add("names .cargo/config (a workflow never writes cargo config; the repo's own is the only one)");
      if (/(?:\b(?:rm|mv|cp|tee|truncate|ln)\b|\bsed\s+-i|>)[^;&|\n]*\bCargo\.lock\b/.test(stripComment(raw))) add("writes or removes Cargo.lock (a build after it is not the committed lock)");
      // The command text of the line: a run: value (block, quoted or in a flow-map step), a plain shell
      // line inside a run block; any other YAML mapping line (a step name, an if:, a with:) is not one.
      let cmd = null;
      const flow = /[{,]\s*["']?run["']?\s*:\s*("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^,}]+)/.exec(raw);
      const key = /^\s*(?:-\s+)?["']?([A-Za-z_][\w-]*)["']?\s*:(?:\s|$)/.exec(raw);
      if (flow) cmd = unquoteScalar(flow[1]);
      else if (key) cmd = key[1] === "run" ? unquoteScalar(raw.slice(raw.indexOf(":", key.index + key[0].indexOf(key[1])) + 1)) : null;
      else cmd = raw;
      if (cmd === null) continue;
      cmd = stripComment(cmd);
      for (const text2 of [cmd, ...shellC(cmd)]) {
        for (const seg of segments(blankQuotes(text2))) {
          const tokens = seg.trim().split(/\s+/).filter(Boolean).map((x) => x.replace(/^\\/, ""));
          // Leading VAR=value words and wrappers (sudo, nice -n N, env, rustup run <tc>) do not hide it.
          for (;;) {
            if (tokens.length && (/^[A-Za-z_]\w*\+?=/.test(tokens[0]) || WRAPPERS.has(tokens[0]))) { tokens.shift(); while (tokens.length && /^-/.test(tokens[0])) { const f = tokens.shift(); if (/^-(n|u|g|p)$/.test(f)) tokens.shift(); } continue; }
            if (tokens[0] === "rustup" && tokens[1] === "run") { tokens.splice(0, 3); continue; }
            break;
          }
          const isTauri = (x) => x === "tauri" || x === "@tauri-apps/cli" || /(^|\/)tauri$/.test(x);
          const t = tokens.findIndex((x, i) => isTauri(x) && (tokens[i + 1] === "build" || (tokens[i + 1] === "--" && tokens[i + 2] === "build")));
          if (t >= 0) { const at = tokens[t + 1] === "build" ? t + 2 : t + 3; for (const m of tauriErrors(tokens.slice(at), raw)) add(m); continue; }
          if (tokens.length && /(^|\/)cargo$/.test(tokens[0])) { tokens[0] = "cargo"; for (const m of cargoErrors(tokens)) add(m); }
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
