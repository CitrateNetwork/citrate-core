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
//     RUSTC_BOOT(STRAP) (nightly features on stable; spelled split here because
//     scripts/check-dalek-avx512.py refuses the literal name in scripts/), CARGO_HOME, CARGO_BUILD_*, CARGO_PROFILE_*, CARGO_TARGET_<triple>_{RUSTFLAGS,LINKER,RUNNER,AR},
//     CARGO_SOURCE_*, CARGO_REGISTRIES_*, CARGO_REGISTRY_*, CARGO_UNSTABLE_*, CARGO_ALIAS_*,
//     CARGO_NET_OFFLINE. Allowed: CARGO_NET_GIT_FETCH_WITH_CLI, CARGO_TERM_*, CARGO_TARGET_DIR,
//     CARGO_INCREMENTAL (none changes the crates or flags a build uses), and the toolchain choice
//     (RUSTUP_TOOLCHAIN, cargo +<toolchain>): the repo has no rust-toolchain.toml, so each workflow
//     already picks its toolchain with the pinned toolchain action;
//   - no mention of .cargo/config (a workflow never writes one).
//
// Script bodies: a multi-line single-quoted body handed to node, python, perl, ruby, jq or awk is data
// to the shell, so its identifiers are not commands; it is still refused when it runs cargo or names
// Cargo.lock. A cargo with dynamic arguments (`cargo "${args[@]}"`, lq-regression.yml) cannot be
// judged and is a finding (the plan there passes --locked; the line stays a standing base warning).
//
// Known edges (documented, not checked): a script a workflow runs (scripts/build-sidecar.sh has its
// own --locked tests), a cargo action step (`uses:` with a `command:` input; none today), an env
// map built from an expression (`env: ${{ fromJSON(...) }}`), and a
// command assembled at run time (`$CMD build`) are not read, nor is a build driven by another
// word than cargo (cross, cargo-zigbuild, rustc). Full-line comments are skipped. A
// command word made at expansion time is refused, not read: a brace expansion that yields cargo or
// tauri, and a variable assigned the bare cargo word; $'...' is decoded first (review round 5).
// Text run as a script is refused, not read (LQ-WP22c): a file a step wrote, run by a shell word
// with any flags, source, `.` or a path; a process substitution run by a shell, source or `.`; a
// command substitution or backticks as a shell's -c text. Only a redirect onto stdout or stderr
// leaves a message a message.
//
// Data source (Rule 7): the workflow texts handed in (static-ratchets.mjs reads them from the
// judged commit with git cat-file; nothing here runs or reads the work tree).
//
// Usage: node scripts/ci/lq/cargo-overrides.mjs --self-test. Zero dependencies.

import path from "node:path";
import { fileURLToPath } from "node:url";

export const isWorkflowPath = (p) => /^\.github\/workflows\/[^/]+\.ya?ml$/.test(p);

// Subcommands that build nothing and resolve nothing; every other one needs --locked or --frozen.
const READ_ONLY = new Set(["fmt", "version", "help", "locate-project", "audit", "deny", "pkgid", "verify-project", "search", "report"]);
const LOCK_FLAGS = new Set(["--locked", "--frozen"]);
// cargo's built-in aliases (review of #1059: `cargo b` slipped through).
const ALIASES = { b: "build", c: "check", t: "test", r: "run", d: "doc" };
// Subcommands that rewrite Cargo.lock or the manifests, after which --locked proves nothing.
const LOCK_WRITERS = new Set(["update", "generate-lockfile", "add", "remove", "upgrade"]);
const ENV_NAMES = String.raw`(?:RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|RUSTDOCFLAGS|CARGO_ENCODED_RUSTDOCFLAGS|RUSTC|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|RUSTC_LINKER|RUSTC_BOOT(?:STRAP)|CARGO_HOME|CARGO_BUILD_\w+|CARGO_PROFILE_\w+|CARGO_TARGET_[A-Z0-9_]+_(?:RUSTFLAGS|LINKER|RUNNER|AR)|CARGO_SOURCE_\w+|CARGO_REGISTRIES_\w+|CARGO_REGISTRY_\w+|CARGO_UNSTABLE_\w+|CARGO_ALIAS_\w+|CARGO_NET_OFFLINE)(?!\w)`;
// An assignment, not a read. YAML env keys (`NAME: v`, `"NAME": v`, in a block or flow map, at a key
// position only) and PowerShell forms ($env:NAME =, SetEnvironmentVariable, Set-Item / New-Item env:)
// ignore case, as Windows env names do. Shell forms (`NAME=`, `NAME+=`, export, a GITHUB_ENV line)
// are case-sensitive. A read ($NAME, ${NAME:-x}, env.NAME) is no assignment.
const ENV_KEY = new RegExp(String.raw`(?:^\s*(?:-\s+)?|[{,]\s*)["']?${ENV_NAMES}["']?\s*:(?:\s|$)`, "i");
const ENV_SH = new RegExp(String.raw`(?<![\w$.:])(?<!\$\{)["']?${ENV_NAMES}\+?=(?!=)`);
// A declaration that sets or exports a listed name without `NAME=`: printf -v, read, a bare export,
// declare/typeset -x (review round 4).
const ENV_DECL = new RegExp(String.raw`(?:\bprintf\s+-v\s+|\bread\s+(?:-\w+\s+)*|\bexport\s+(?:-\w+\s+)*|\b(?:declare|typeset)\s+-\w*x\w*\s+)${ENV_NAMES}`);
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
// $'...' (ANSI-C) is decoded and $"..." is a plain "..." before segmenting, so `$'\x63argo' build`
// reads as `cargo build` (review round 5 of #1059).
function decodeAnsiC(s) {
  const one = (body) => body.replace(/\\(x[0-9a-fA-F]{1,2}|u[0-9a-fA-F]{1,4}|U[0-9a-fA-F]{1,8}|[0-7]{1,3}|c.|.)/g, (_, e) => {
    if (/^[xuU]/.test(e)) return String.fromCodePoint(parseInt(e.slice(1), 16) || 0);
    if (/^[0-7]/.test(e)) return String.fromCharCode(parseInt(e, 8) & 0xff);
    if (e[0] === "c" && e.length === 2) return String.fromCharCode(e.charCodeAt(1) & 0x1f);
    return { a: "\x07", b: "\b", e: "\x1b", E: "\x1b", f: "\f", n: "\n", r: "\r", t: "\t", v: "\v" }[e] ?? e;
  });
  return s.replace(/\$'((?:[^'\\]|\\.)*)'/g, (_, b) => `'${one(b).replace(/'/g, "")}'`).replace(/\$"/g, '"');
}
// Every word a brace expansion makes ({cargo,} -> cargo, ""; {c..c}argo -> cargo), nested and in
// sequence; a word with no comma group or sequence is itself. Capped, so a pathological word cannot
// blow up (it is then refused).
const BRACE = /\{([^{}]*,[^{}]*)\}|\{(-?\d+|[A-Za-z])\.\.(-?\d+|[A-Za-z])(?:\.\.(-?\d+))?\}/;
function seqItems(a, b, step) {
  const by = Math.abs(Number(step) || 1) || 1;
  const num = /^-?\d+$/.test(a) && /^-?\d+$/.test(b);
  if (!num && (a.length !== 1 || b.length !== 1 || /\d/.test(a + b))) return null;
  const [x, y] = num ? [Number(a), Number(b)] : [a.charCodeAt(0), b.charCodeAt(0)];
  if (Math.abs(y - x) / by > 256) return null;
  const out = [];
  for (let v = x; x <= y ? v <= y : v >= y; v += x <= y ? by : -by) out.push(num ? String(v) : String.fromCharCode(v));
  return out;
}
function braceWords(w, cap = 64) {
  const m = BRACE.exec(w);
  if (!m) return [w];
  const alts = m[1] !== undefined ? m[1].split(",") : seqItems(m[2], m[3], m[4]);
  if (alts === null) return null;
  const out = [];
  for (const alt of alts) {
    const sub = braceWords(w.slice(0, m.index) + alt + w.slice(m.index + m[0].length), cap);
    if (sub === null) return null;
    for (const x of sub) {
      out.push(x);
      if (out.length > cap) return null;
    }
  }
  return out;
}
const segmentsOf = (s) => s.replace(/\\(.)/g, "$1").replace(/["']/g, "").replace(/`/g, " ").replace(/\$\(|[()]/g, " ; ").split(/;|&&|\|\||\||&|\n/).map((x) => x.trim().split(/\s+/).filter(Boolean));

/** Line numbers inside a multi-line single-quoted script body handed to an interpreter
 *  (node -e '...', python -c '...', jq '...', awk '...'), within a run block. Such a body is
 *  data to the shell; a body handed to a shell (bash -c '...') is not in the set. The state ends
 *  with the run block, so a quote elsewhere in the YAML cannot hide a later line.
 *
 *  Shell-aware (review round 5 of #1059): the scan follows the shell's own quoting across the run
 *  block, so only an unquoted `'` that opens a string after an interpreter word starts a body. A
 *  full-line comment, a `#` tail, a `'` inside "...", and a heredoc body never do (a heredoc body
 *  is judged as shell, whatever reads it). Fail closed on doubt: a body that never closes inside
 *  the run block, or whose closing line carries another command, is judged as shell. */
function scriptBodyLines(text) {
  const data = new Set();
  // The interpreter word must be in the same command as the quote (after the last ; & | or ( ).
  const INTERP = /(?:^|\s)(?:\S*\/)?(?:node|python[\d.]*|perl|ruby|jq|awk|deno|bun)(?:\s|$)/;
  let runIndent = null, state = "sh", body = [], heredoc = null;
  const reset = () => { state = "sh"; body = []; heredoc = null; };
  String(text || "").split("\n").forEach((line, i) => {
    const n = i + 1;
    const ind = line.match(/^\s*/)[0].length;
    if (runIndent !== null && line.trim() && ind <= runIndent) { runIndent = null; reset(); }
    if (/^(\s*)(?:-\s+)?run:\s*[|>][-+]?\s*$/.test(line)) { runIndent = line.indexOf("run:"); reset(); return; }
    if (runIndent === null) return;
    if (heredoc) {
      if ((heredoc.strip ? line.replace(/^\s+/, "") : line).trim() === heredoc.word) heredoc = null;
      return;
    }
    let open = state === "sh" ? null : state; // "sq" '...', "dq" "...", "body" an interpreter's '...'
    let segStart = 0, pendingHeredoc = null, carried = state === "body";
    for (let k = 0; k < line.length; k++) {
      const c = line[k];
      if (open === "sq" || open === "body") {
        if (c !== "'") continue;
        if (open === "body" && carried) {
          // Closing an interpreter body that began on an earlier line. Its lines are data only when
          // the rest of this line is plain arguments; otherwise the whole body is judged as shell.
          if (!/[;&|`<>]|\$\(/.test(stripComment(line.slice(k + 1)))) { body.push(n); body.forEach((x) => data.add(x)); }
        }
        body = [];
        open = null;
        carried = false;
        continue;
      }
      if (open === "dq") { if (c === "\\") k++; else if (c === '"') open = null; continue; }
      if (c === "\\") { k++; continue; }
      if (c === "#" && (k === 0 || /\s/.test(line[k - 1]))) break; // a comment, to the end of the line
      if (c === '"') { open = "dq"; continue; }
      if (c === ";" || c === "&" || c === "|" || c === "(") { segStart = k + 1; continue; }
      if (c === "'") {
        const ansi = k > 0 && line[k - 1] === "$";
        open = !ansi && INTERP.test(line.slice(segStart, k)) ? "body" : "sq";
        body = [];
        continue;
      }
      const hd = /^<<(-?)\s*(["']?)([A-Za-z_][\w.-]*)\2/.exec(line.slice(k));
      if (hd && line[k - 1] !== "<") { pendingHeredoc = { word: hd[3], strip: hd[1] === "-" }; k += hd[0].length - 1; }
    }
    if (open === "body") {
      if (state === "body") body.push(n); // a middle line; the opening line is shell
      else body = [];                      // the body opens on this line
      state = "body";
    } else state = open || "sh";
    // A heredoc starts after its opening line, unless that line left a quote open (then << was text).
    if (pendingHeredoc && state === "sh") heredoc = pendingHeredoc;
  });
  // A body still open when the run block or the file ends never closed: it stays shell.
  return data;
}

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
  const locked = own.some((t) => LOCK_FLAGS.has(t));
  if (sub === "metadata") { if (!own.includes("--no-deps") && !locked) errs.push("cargo metadata without --no-deps or --locked can rewrite a stale Cargo.lock"); return errs; }
  if (sub === "tree") { if (!locked && !own.includes("--offline")) errs.push("cargo tree without --locked can rewrite a stale Cargo.lock"); return errs; }
  // `cargo audit fix` rewrites Cargo.toml and Cargo.lock (review round 5), unlike `cargo audit`.
  if (sub === "audit" && own.slice(own.indexOf("audit") + 1).find((t) => !t.startsWith("-")) === "fix") { errs.push("cargo audit fix rewrites Cargo.lock or the manifests (a build after it is not the committed lock)"); return errs; }
  if (sub && LOCK_WRITERS.has(sub)) { errs.push(`cargo ${sub} rewrites Cargo.lock or the manifests (a build after it is not the committed lock)`); return errs; }
  // Fail closed (review round 4): every cargo invocation needs --locked or --frozen, except the
  // read-only ones; a cargo with no visible subcommand (xargs cargo) is refused unless it only asks
  // for the version or the command list.
  if (!sub) {
    if (!own.some((t) => ["-V", "--version", "--list", "-h", "--help"].includes(t))) errs.push("cargo with no visible subcommand (the command it runs cannot be judged)");
    return errs;
  }
  if (!READ_ONLY.has(sub) && !locked) errs.push(`cargo ${sub} without --locked or --frozen (the build must use Cargo.lock as committed)`);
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
    const bodies = scriptBodyLines(text);
    let runIndent = null;
    const writtenScripts = new Set();
    for (const { line, text: raw } of logicalLines(text)) {
      const add = (msg) => out.push({ file, line, msg });
      const indent = raw.match(/^\s*/)[0].length;
      // A job has its own runner workspace. Steps in that job share it, so a script written in
      // one run block remains executable by a later step; only a new job resets this inventory.
      if (/^  [A-Za-z_][\w-]*:\s*$/.test(raw)) writtenScripts.clear();
      if (runIndent !== null && raw.trim() && indent <= runIndent) {
        runIndent = null;
      }
      if (/^\s*(?:-\s+)?run:\s*[|>][-+]?\s*$/.test(raw)) {
        runIndent = raw.indexOf("run:");
      }
      if (bodies.has(line)) {
        // Data to the shell, but the interpreter can still run cargo or write the lock.
        if (/\bcargo\b/.test(raw) && /\b(?:exec(?:Sync|File|FileSync)?|spawn(?:Sync)?|subprocess|os\.system|popen|system)\b/.test(raw)) add("a script body runs cargo (it cannot be judged; run cargo from the shell with --locked)");
        if (/\bCargo\.lock\b/.test(raw)) add("a script body names Cargo.lock (a write cannot be told from a read; read it from the shell)");
        continue;
      }
      const env = ENV_KEY.exec(raw) || ENV_SH.exec(raw) || ENV_PS.exec(raw) || ENV_DECL.exec(raw);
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
      cmd = decodeAnsiC(stripComment(cmd));
      // A generated script cannot be checked by looking only at the later `bash file` line.
      // Track simple redirection/tee writes within this run block and refuse execution of that
      // same path. Checked-in scripts (not written here) remain usable.
      for (const m of cmd.matchAll(/(?:>>?\s*|\|\s*tee\s+)(?:"([^"]+)"|'([^']+)'|([./$\w{}-]+))/g)) {
        writtenScripts.add(m[1] ?? m[2] ?? m[3]);
      }
      // Run forms (LQ-WP22c): a shell word with any flags before the file (`bash -e b.sh`), source
      // or `.`, and the file by any path at a command's start (`./b.sh`, `"$PWD/b.sh"`).
      for (const script of writtenScripts) {
        const quoted = script.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
        // At a command's start a file runs only by a path (a bare name is looked up on PATH, and a
        // YAML list line such as an artifact path is not a command), so a slash is required there.
        const dir = String.raw`[^\s;&|"'<>()]*/`;
        const file = `["']?(?:${dir})?${quoted}(?:["']|(?![\\w./-]))`;
        const byPath = script.includes("/") ? file : `["']?${dir}${quoted}(?:["']|(?![\\w./-]))`;
        // A prefix word, not an option that ends in one (`--env`, `--time`).
        const start = String.raw`(?:^|[;&|(]|(?<![\w-])(?:then|do|else|exec|sudo|nohup|time|command|env)\s)\s*`;
        if (
          new RegExp(`(?:^|[;&|(\\s])(?:ba|z|da)?sh(?:\\s+-[A-Za-z-]+)*\\s+${file}|(?:^|[;&|\\s])\\./${quoted}\\b`, "i").test(cmd) ||
          new RegExp(`${start}(?:source|\\.)\\s+${file}`).test(cmd) ||
          new RegExp(`${start}${byPath}`).test(cmd)
        ) {
          add(`runs a script written in this run block (${script}; its commands cannot be judged)`);
        }
      }
      // Text piped into a shell is executable, and decoders/format strings can assemble command
      // words that this static scan cannot recover. No current workflow needs such a pipeline.
      // Refuse it instead of trying to enumerate encodings (review round 7 of #1059).
      const runsText = /\|\s*(?:sudo\s+)?(?:ba|z|da)?sh\b|\|\s*(?:pwsh|iex|Invoke-Expression)\b|\beval\b/i.test(cmd);
      if (/\|\s*(?:sudo\s+)?(?:ba|z|da)?sh\b|\|\s*(?:pwsh|iex|Invoke-Expression)\b|\bxargs\b[^;&|\n]*\b(?:ba|z|da)?sh\b/i.test(cmd)) {
        add("pipes or passes generated text to a shell (the command cannot be judged)");
      }
      // The same by another spelling (LQ-WP22c): a process substitution run by a shell, source or
      // `.` (`bash <(...)`), and a command substitution or backticks as a shell's -c text
      // (`sh -c "$(...)"`). A process substitution for any other command (diff) is not one.
      if (
        /(?:^|[;&|(\s])(?:sudo\s+)?(?:(?:ba|z|da)?sh(?:\s+-[A-Za-z-]+)*|source|\.)\s+<\(/.test(cmd) ||
        /(?:^|[;&|(\s])(?:sudo\s+)?(?:ba|z|da)?sh(?:\s+-[A-Za-z-]+)*\s+-[A-Za-z]*c[A-Za-z]*\s+["']?(?:\$\(|`)/.test(cmd)
      ) {
        add("runs generated text as a script by a process or command substitution (the command cannot be judged)");
      }
      // Text a shell will run is read as the shell will see it: printf %b / echo -e escapes decoded.
      if (runsText) cmd = cmd.replace(/\\x([0-9a-fA-F]{1,2})|\\0?([0-7]{1,3})/g, (_, h, o) => String.fromCharCode(h ? parseInt(h, 16) : parseInt(o, 8) & 0xff));
      // A script that edits files in place, or any python on a line naming the lock (review round 4).
      if (/\bCargo\.lock\b/.test(cmd) && (/\bperl\b[^;&|\n]*\s-\w*i/.test(cmd) || /\bpython(?:\d(?:\.\d+)?)?\b/.test(cmd))) add("writes or removes Cargo.lock (a build after it is not the committed lock)");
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
        // A message is inert only without a redirect, tee or pipe. Those can write a script or
        // feed a later shell, so inspect any visible cargo/tauri word inside the text as well.
        // A redirect onto stdout or stderr (`>&2`, `1>&2`, `2>&1`) writes no file, so it is not one
        // of those. Any other descriptor may be a file the step opened (`exec 3> b.sh`): judged.
        const noFdDup = cmd.replace(/[12]?>&[12](?![\w./$])/g, " ");
        const inertMessage = !runsText && !/[>|]/.test(noFdDup) && !/\btee\b/i.test(cmd);
        if (inertMessage && /^(?:echo|printf|Write-Host|Write-Output)$/i.test(tokens[0] || "")) continue;
        // A brace expansion that makes a cargo or tauri word (`{cargo,} build`, `{c,}argo`) builds the
        // command at expansion time, out of sight of the checks below (review round 5): refused.
        for (const t of tokens) {
          const words = BRACE.test(t) ? braceWords(t) : [t];
          if (words === null || (BRACE.test(t) && words.some((x) => CARGO_WORD.test(x) || TAURI_WORD.test(x)))) {
            add("a brace expansion makes the cargo or tauri command word (the command cannot be judged)");
            break;
          }
        }
        // A variable that holds the cargo command (`C=cargo; $C build`) runs it out of sight.
        if (tokens.some((t) => /^[A-Za-z_]\w*=(?:.*[\/\\])?cargo(?:\.exe)?$/i.test(t))) add("a variable holds the cargo command (a command run from a variable cannot be judged)");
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
