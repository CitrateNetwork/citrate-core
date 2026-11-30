#!/usr/bin/env node
// L0-WP12: the shipped strings of the webview source, for scripts/cx-copy-lint.sh.
//
//   node scripts/cx-copy-strings.mjs strings <path>...        every string literal, template part and
//                                                               JSX text as "<file>:<line>: <text>"
//   node scripts/cx-copy-strings.mjs added-emdash --base <rev> [--root <dir>]
//                                                               each em-dash (character, \u2014 escape
//                                                               or HTML entity) in such a string on a
//                                                               line added under src/ (vs the working tree)
//   node scripts/cx-copy-strings.mjs flag <ID> [--root <dir>]   release/flags.json default of <ID>
//
// Only shipped source is read: .ts and .tsx under the given paths, minus tests (*.test.*, *.spec.*,
// __snapshots__) and .d.ts. Comments, identifiers and module specifiers are not copy, so they are
// never reported. A
// multi-line string reports each of its lines at its own line number. The em-dash rule is diff-only:
// about 400 em-dashes in shipped strings predate it (2026-11-29, many lanes' files), so it refuses
// new ones and leaves the old ones to their lanes. Exit 0 ok, 1 hits (added-emdash), 2 usage or
// unreadable input. Uses the repo's own typescript package.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
// An em-dash in any spelling a source line can carry: the character, a JS escape, or an HTML entity
// (JSX text and attributes decode entities, so "&mdash;" ships as the character).
export const EMDASH = /\u2014|\\u2014|\\u\{0*2014\}|&mdash;|&#0*8212;|&#x0*2014;/i;

export const shipped = (f) => /\.tsx?$/.test(f) && !/\.d\.ts$/.test(f) && !/\.(test|spec)\.[cm]?[jt]sx?$/.test(f) && !f.split(/[\\/]/).includes("__snapshots__");

function walk(p, out) {
  const st = fs.statSync(p);
  if (st.isDirectory()) {
    for (const e of fs.readdirSync(p).sort()) if (e !== "node_modules") walk(path.join(p, e), out);
  } else if (shipped(p)) out.push(p);
  return out;
}

/** [{line, text}] for every string literal, template part and JSX text in `source`, one per line. */
export function stringsOf(file, source) {
  const kind = file.endsWith("x") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const sf = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, kind);
  const out = [];
  // Module specifiers (import, export ... from, import()) are paths, not copy.
  const specifier = (node) =>
    (node.parent && (ts.isImportDeclaration(node.parent) || ts.isExportDeclaration(node.parent)) && node.parent.moduleSpecifier === node) ||
    (node.parent && ts.isCallExpression(node.parent) && node.parent.expression.kind === ts.SyntaxKind.ImportKeyword) ||
    (node.parent && ts.isExternalModuleReference(node.parent));
  const visit = (node) => {
    if (ts.isStringLiteral(node) && specifier(node)) return;
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node) || ts.isTemplateLiteralToken(node) || ts.isJsxText(node)) {
      // Raw text keeps the source's line breaks, so each line maps to its own source line.
      const start = node.getStart(sf);
      const first = sf.getLineAndCharacterOfPosition(start).line + 1;
      source
        .slice(start, node.getEnd())
        .split("\n")
        .forEach((text, i) => out.push({ line: first + i, text }));
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return out;
}

/** Map<file, Set<line>> of the lines a change adds under src/, from `git diff -U0 <base>`. */
export function addedLines(base, cwd = REPO) {
  // Against the working tree (in CI, the checked-out PR or merge-group tree; locally, uncommitted
  // edits count as added). Prefixes forced so a local diff.noprefix or mnemonicPrefix cannot shift files.
  const args = ["diff", "-U0", "--no-color", "--no-ext-diff", "--find-renames", "--src-prefix=a/", "--dst-prefix=b/", base, "--", "src"];
  const diff = execFileSync("git", args, { cwd, encoding: "utf8", maxBuffer: 256 << 20 });
  const added = new Map();
  let file = null;
  for (const l of diff.split("\n")) {
    let m;
    if ((m = /^\+\+\+ (?:b\/(.*)|\/dev\/null)$/.exec(l))) file = m[1] ?? null;
    else if (file && (m = /^@@ -\S+ \+(\d+)(?:,(\d+))? @@/.exec(l))) {
      const [from, n] = [Number(m[1]), m[2] === undefined ? 1 : Number(m[2])];
      const set = added.get(file) ?? new Set();
      for (let i = 0; i < n; i++) set.add(from + i);
      added.set(file, set);
    }
  }
  return added;
}

export function addedEmdash(base, cwd = REPO) {
  const hits = [];
  for (const [file, lines] of addedLines(base, cwd)) {
    if (!shipped(file)) continue;
    const abs = path.join(cwd, file);
    if (!fs.existsSync(abs)) continue;
    for (const s of stringsOf(file, fs.readFileSync(abs, "utf8"))) if (lines.has(s.line) && EMDASH.test(s.text)) hits.push(`${file}:${s.line}`);
  }
  return [...new Set(hits)];
}

export function flagDefault(id, root = REPO) {
  const rows = JSON.parse(fs.readFileSync(path.join(root, "release", "flags.json"), "utf8")).flags ?? [];
  const row = rows.find((r) => r.id === id);
  if (!row || typeof row.default !== "boolean") throw new Error(`release/flags.json has no boolean default for ${id}`);
  return row.default;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [cmd, ...rest] = process.argv.slice(2);
  const ri = rest.indexOf("--root");
  const root = ri >= 0 ? path.resolve(rest[ri + 1] ?? "") : REPO;
  const args = ri >= 0 ? rest.filter((_, i) => i !== ri && i !== ri + 1) : rest;
  try {
    if (cmd === "strings" && args.length) {
      for (const p of args) for (const f of walk(p, [])) for (const s of stringsOf(f, fs.readFileSync(f, "utf8"))) console.log(`${f}:${s.line}: ${s.text}`);
    } else if (cmd === "added-emdash" && args[0] === "--base" && args[1]) {
      const hits = addedEmdash(args[1], root);
      for (const h of hits) console.log(`  EM-DASH IN SHIPPED COPY (use a comma, colon or parentheses): ${h}`);
      process.exit(hits.length ? 1 : 0);
    } else if (cmd === "flag" && args[0]) {
      console.log(String(flagDefault(args[0], root)));
    } else {
      console.error("usage: cx-copy-strings.mjs strings <path>... | added-emdash --base <rev> [--root <dir>] | flag <ID> [--root <dir>]");
      process.exit(2);
    }
  } catch (e) {
    console.error(`cx-copy-strings: ${e instanceof Error ? e.message : String(e)}`);
    process.exit(2);
  }
}
