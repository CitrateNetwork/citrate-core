#!/usr/bin/env node
// created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
// status: active
//
// sync-docs.mjs: copy the captured screenshots into a citrate-docs checkout under their stable
// names (public/core/<docs name>, served at /core/<docs name>), and check the image references.
//
//   node e2e/screenshots/sync-docs.mjs --docs ../citrate-docs [--from e2e/screenshots/out]
//                                      [--rewrite-refs] [--dry-run]
//
// Only screens the manifest marks "captured" are copied, and only after the file's sha256 matches
// the manifest (the manifest is written by capture.py, which scanned the page for secrets before
// the shot). A docs name that already exists is replaced in place, so the pages that show it need
// no edit. --rewrite-refs also rewrites references to a screen's `replaces` name (screens.json) in
// content/**/*.md; without it no content file is touched. The run ends with a report: what was
// copied, what was skipped and why, and any /core/*.png a page references that does not exist.
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const opt = (name, dflt) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : dflt;
};
const flag = (name) => args.includes(name);
const docs = opt("--docs");
const from = resolve(opt("--from", join(HERE, "out")));
const dry = flag("--dry-run");
if (!docs) {
  console.error("usage: sync-docs.mjs --docs <citrate-docs checkout> [--from DIR] [--rewrite-refs] [--dry-run]");
  process.exit(2);
}
const docsRoot = resolve(docs);
const imgDir = join(docsRoot, "public", "core");
if (!existsSync(imgDir)) {
  console.error(`${imgDir} does not exist: is ${docsRoot} a citrate-docs checkout?`);
  process.exit(2);
}
const spec = JSON.parse(readFileSync(join(HERE, "screens.json"), "utf8"));
const manifest = JSON.parse(readFileSync(join(from, "manifest.json"), "utf8"));

const copied = [];
const skipped = [];
for (const sc of spec.screens) {
  const m = manifest.screens?.[sc.id];
  if (!m || m.status !== "captured") {
    skipped.push(`${sc.id}: ${m ? `${m.status}, ${m.reason}` : "not in this run"}`);
    continue;
  }
  const src = join(from, m.file);
  const sha = createHash("sha256").update(readFileSync(src)).digest("hex");
  if (sha !== m.sha256) {
    console.error(`${sc.id}: ${m.file} does not match the manifest (sha256), refusing to copy`);
    process.exit(1);
  }
  if (!/^[a-z0-9][a-z0-9-]*\.png$/.test(sc.docs)) {
    console.error(`${sc.id}: docs name '${sc.docs}' is not a plain lowercase .png name`);
    process.exit(1);
  }
  const dst = join(imgDir, sc.docs);
  const existed = existsSync(dst);
  if (!dry) copyFileSync(src, dst);
  copied.push(`${sc.id} -> public/core/${sc.docs}${existed ? " (replaced)" : " (new)"}`);
}

// Content references: /core/<name>.png in content/**/*.md (the generated content.ts is rebuilt from
// these by the docs build; it is never edited here).
const mdFiles = [];
const walk = (d) => {
  for (const e of readdirSync(d)) {
    const p = join(d, e);
    if (e === "_generated" || e === "node_modules") continue;
    if (statSync(p).isDirectory()) walk(p);
    else if (p.endsWith(".md") || p.endsWith(".mdx")) mdFiles.push(p);
  }
};
walk(join(docsRoot, "content"));

const rewritten = [];
if (flag("--rewrite-refs")) {
  const map = Object.fromEntries(
    spec.screens
      .filter((sc) => sc.replaces && manifest.screens?.[sc.id]?.status === "captured")
      .map((sc) => [sc.replaces, sc.docs]),
  );
  for (const f of mdFiles) {
    const before = readFileSync(f, "utf8");
    let after = before;
    for (const [old, now] of Object.entries(map)) after = after.split(`(/core/${old})`).join(`(/core/${now})`);
    if (after !== before) {
      if (!dry) writeFileSync(f, after);
      rewritten.push(relative(docsRoot, f));
    }
  }
}

const missing = [];
for (const f of mdFiles) {
  for (const m of readFileSync(f, "utf8").matchAll(/\]\(\/core\/([A-Za-z0-9._-]+\.png)\)/g)) {
    if (!existsSync(join(imgDir, m[1])) && !copied.some((c) => c.includes(`public/core/${m[1]}`))) {
      missing.push(`${relative(docsRoot, f)} -> /core/${m[1]}`);
    }
  }
}

console.log(`${dry ? "[dry run] " : ""}copied ${copied.length}:`);
for (const c of copied) console.log(`  ${c}`);
console.log(`skipped ${skipped.length}:`);
for (const s of skipped) console.log(`  ${s}`);
if (rewritten.length) console.log(`references rewritten in: ${rewritten.join(", ")}`);
if (missing.length) {
  console.log(`references to images that do not exist (${missing.length}):`);
  for (const m of missing) console.log(`  ${m}`);
  process.exit(1);
}
