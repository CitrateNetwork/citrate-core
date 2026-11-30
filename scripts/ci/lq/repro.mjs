#!/usr/bin/env node
// created: 2026-11-30 | branch: feat/v60-lq-wp08f-repro-builds | author: Larry Klosowski | status: active
//
// LQ reproducible builds (owner priority 2026-11-30: "the same hashes across builds").
//
//   repro.mjs compare <targetA> <targetB>
//       Two kept cargo target dirs of the same build: print every artifact that differs (rlibs,
//       build-script outputs, the final binaries), oldest first, so the first line is the earliest
//       nondeterministic input. Exit 0 when nothing differs, 1 otherwise.
//   repro.mjs judge --expect <file> --target <triple> --results <file> [--base-expect <file>] [--strict]
//       <results>: one line per component, "<id> same|differs <sha256 A> <sha256 B>". Each result
//       must equal the expectation in <file> for <triple> ("same" or "differs"). A component that
//       became reproducible fails too, until its expectation says "same". --base-expect is the
//       default branch's copy (a pull_request run): every (target, component) that is "same"
//       there must still be "same" in <file>, so a PR can never loosen the ratchet it is judged
//       by. --strict ignores the per-target lines and requires "same" for every component (nightly,
//       dispatch), except a component under a dated, tracked `exceptions` entry until its `until`
//       date (printed as EXCEPTION, never silent). An exception that is no longer needed fails, so
//       it is removed; a PR can neither add nor extend one (--base-expect).
//   repro.mjs cross-host <PROVENANCE file>...
//       Records in the sidecar-pins PROVENANCE format ("<target>  <id>  <repo>@<rev>  ...
//       sha256=<hex> ... runner=<where>"), from any number of hosts and runners. Fails when one
//       (id, target, rev) has more than one sha256 and prints each digest with where it was built.
//
// Exit codes: 0 ok, 1 a difference (or an expectation mismatch), 2 a usage or input error.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export class UsageError extends Error {}

const KEEP = /^(deps|build)\//;
const SKIP = /(\.d|\/output|\/stderr|\/root-output|\/invoked\.timestamp)$/;

function walk(root, rel = "", out = []) {
  for (const e of fs.readdirSync(path.join(root, rel), { withFileTypes: true })) {
    const r = rel ? `${rel}/${e.name}` : e.name;
    if (e.isDirectory()) walk(root, r, out);
    else if (e.isFile()) out.push(r);
  }
  return out;
}

/** Profile dirs inside a target dir: <target>/release and <target>/<triple>/release. */
function profileDirs(t) {
  const dirs = [];
  if (fs.existsSync(path.join(t, "release"))) dirs.push("release");
  for (const e of fs.readdirSync(t, { withFileTypes: true })) {
    if (e.isDirectory() && fs.existsSync(path.join(t, e.name, "release", "deps"))) dirs.push(`${e.name}/release`);
  }
  return dirs;
}

export function compare(a, b) {
  for (const d of [a, b]) if (!fs.existsSync(d) || !fs.statSync(d).isDirectory()) throw new UsageError(`not a target dir: ${d}`);
  const diffs = [];
  for (const prof of profileDirs(a)) {
    const pa = path.join(a, prof), pb = path.join(b, prof);
    for (const rel of walk(pa)) {
      const top = !rel.includes("/");
      if ((!top && !KEEP.test(rel)) || SKIP.test(rel)) continue;
      if (top && !(fs.statSync(path.join(pa, rel)).mode & 0o111)) continue; // only the binaries at the top
      const fa = path.join(pa, rel), fb = path.join(pb, rel);
      const mtime = fs.statSync(fa).mtimeMs;
      if (!fs.existsSync(fb)) { diffs.push({ file: `${prof}/${rel}`, mtime, kind: "only-in-A" }); continue; }
      const x = fs.readFileSync(fa), y = fs.readFileSync(fb);
      if (!x.equals(y)) diffs.push({ file: `${prof}/${rel}`, mtime, kind: "differs", sizes: [x.length, y.length] });
    }
  }
  return diffs.sort((p, q) => p.mtime - q.mtime);
}

export function readResults(text) {
  const res = {};
  for (const [i, raw] of text.split("\n").entries()) {
    const line = raw.trim();
    if (!line) continue;
    const m = /^([a-z0-9][a-z0-9.-]*) (same|differs) ([0-9a-f]{64}) ([0-9a-f]{64})$/.exec(line);
    if (!m) throw new UsageError(`results line ${i + 1} is not "<id> same|differs <sha256> <sha256>": ${JSON.stringify(line.slice(0, 80))}`);
    if ((m[2] === "same") !== (m[3] === m[4])) throw new UsageError(`results line ${i + 1}: verdict ${m[2]} contradicts its digests`);
    if (m[1] in res) throw new UsageError(`results: ${m[1]} appears twice`);
    res[m[1]] = m[2];
  }
  if (!Object.keys(res).length) throw new UsageError("results: no component was built");
  return res;
}

/** Dated, tracked exceptions (strict runs only): {id: {since, until, tracking, interim}}. */
export function exceptionsOf(doc, today) {
  const out = {};
  for (const [id, e] of Object.entries(doc?.exceptions ?? {})) {
    const date = /^\d{4}-\d{2}-\d{2}$/;
    if (!e || !date.test(e.since ?? "") || !date.test(e.until ?? "") || typeof e.tracking !== "string" || !e.tracking || typeof e.interim !== "string" || !e.interim) {
      throw new UsageError(`exception ${id}: needs since and until (YYYY-MM-DD), tracking and interim`);
    }
    out[id] = { ...e, expired: e.until < today };
  }
  return out;
}

export function judge(expectDoc, target, results, strict = false, today = new Date().toISOString().slice(0, 10)) {
  const want = strict ? null : expectDoc?.targets?.[target];
  if (!strict && (!want || typeof want !== "object")) throw new UsageError(`expectations: no entry for ${target}`);
  const exc = strict ? exceptionsOf(expectDoc, today) : {};
  const problems = [], notes = [];
  for (const [id, got] of Object.entries(results)) {
    const exp = strict ? "same" : want[id];
    if (exp !== "same" && exp !== "differs") { problems.push(`${id}: no expectation for ${target} (add "same" or "differs")`); continue; }
    const e = exc[id];
    if (e && got === "same") { problems.push(`${id}: reproducible now; remove its exception (${e.tracking})`); continue; }
    if (got === exp) continue;
    if (e && !e.expired) { notes.push(`EXCEPTION ${id}: not reproducible on ${target}, accepted ${e.since} until ${e.until} (${e.tracking}); interim: ${e.interim}`); continue; }
    problems.push(got === "differs"
      ? `${id}: NOT reproducible on ${target} (two clean builds gave different bytes; expected same)${e ? `; its exception expired ${e.until}` : ""}`
      : `${id}: now reproducible on ${target}; set its expectation to "same" (it can never go back)`);
  }
  if (!strict) for (const id of Object.keys(want)) if (!(id in results)) problems.push(`${id}: expected on ${target} but not built`);
  // The notes ride along without changing what the problem list compares equal to.
  return Object.defineProperty(problems, "notes", { value: notes, enumerable: false });
}

/** Base -> head: an expectation only moves from "differs" to "same"; a "same" never goes away. */
export function loosened(baseDoc, headDoc) {
  const out = [];
  for (const [t, rows] of Object.entries(baseDoc?.targets ?? {})) {
    for (const [id, v] of Object.entries(rows ?? {})) {
      if (v !== "same") continue;
      const now = headDoc?.targets?.[t]?.[id];
      if (now !== "same") out.push(`${id}: expectation on ${t} moved from "same" to ${now === undefined ? "missing" : JSON.stringify(now)} (the ratchet never goes back)`);
    }
  }
  const be = baseDoc?.exceptions ?? {};
  for (const [id, e] of Object.entries(headDoc?.exceptions ?? {})) {
    if (!be[id]) out.push(`${id}: exception added by this PR (only an LQ-reviewed change on the default branch may add one)`);
    else if ((e?.until ?? "") > (be[id].until ?? "")) out.push(`${id}: exception extended from ${be[id].until} to ${e?.until}`);
  }
  return out;
}

export function crossHost(texts) {
  const groups = new Map();
  for (const { name, text } of texts) {
    for (const raw of text.split("\n")) {
      const line = raw.trim();
      if (!line) continue;
      const f = line.split(/\s+/);
      const sha = /(?:^|\s)sha256=([0-9a-f]{64})(?:\s|$)/.exec(line)?.[1];
      const at = /^([A-Za-z0-9._-]+\/[A-Za-z0-9._-]+)@([0-9a-f]{40})$/.exec(f[2] ?? "");
      if (f.length < 4 || !sha || !at || !/^[a-z0-9_.-]+$/.test(f[0]) || !/^[a-z0-9-]+$/.test(f[1])) {
        throw new UsageError(`${name}: not a PROVENANCE record: ${JSON.stringify(line.slice(0, 80))}`);
      }
      const where = /(?:^|\s)runner=(\S+)/.exec(line)?.[1] ?? name;
      const key = `${f[1]} ${f[0]} ${at[2].slice(0, 12)}`;
      if (!groups.has(key)) groups.set(key, new Map());
      const g = groups.get(key);
      if (!g.has(sha)) g.set(sha, []);
      g.get(sha).push(where);
    }
  }
  if (!groups.size) throw new UsageError("cross-host: no records");
  const problems = [];
  for (const [key, g] of groups) {
    if (g.size > 1) problems.push(`${key}: ${g.size} different sha256: ` + [...g].map(([s, w]) => `${s.slice(0, 16)} (${w.join(", ")})`).join(" vs "));
  }
  return { groups: groups.size, problems };
}

function main(argv) {
  const [cmd, ...rest] = argv;
  if (cmd === "compare") {
    if (rest.length !== 2) throw new UsageError("compare <targetA> <targetB>");
    const d = compare(rest[0], rest[1]);
    for (const x of d) console.log(`${x.kind} ${x.file}${x.sizes ? ` (${x.sizes[0]} vs ${x.sizes[1]} bytes)` : ""}`);
    console.log(d.length ? `${d.length} artifact(s) differ; the first line is the earliest` : "no artifact differs");
    return d.length ? 1 : 0;
  }
  if (cmd === "judge") {
    const o = {}; const flags = ["--expect", "--target", "--results", "--base-expect"];
    for (let i = 0; i < rest.length; i++) {
      if (rest[i] === "--strict") { o.strict = true; continue; }
      if (!flags.includes(rest[i]) || i + 1 >= rest.length) throw new UsageError(`unknown or incomplete option ${rest[i]}`);
      o[{ "--base-expect": "baseExpect" }[rest[i]] ?? rest[i].slice(2)] = rest[++i];
    }
    if (!o.target || !o.results || !o.expect) throw new UsageError("judge --expect <file> --target <triple> --results <file> [--base-expect <file>] [--strict]");
    const results = readResults(fs.readFileSync(o.results, "utf8"));
    const doc = o.expect ? JSON.parse(fs.readFileSync(o.expect, "utf8")) : null;
    const problems = judge(doc, o.target, results, o.strict);
    for (const n of problems.notes) console.log(n);
    if (o.baseExpect) problems.push(...loosened(JSON.parse(fs.readFileSync(o.baseExpect, "utf8")), JSON.parse(fs.readFileSync(o.expect, "utf8"))));
    for (const p of problems) console.log(`FAIL ${p}`);
    console.log(problems.length ? `${problems.length} problem(s)` : `ok: ${Object.keys(results).length} component(s) as expected on ${o.target}`);
    return problems.length ? 1 : 0;
  }
  if (cmd === "cross-host") {
    if (!rest.length) throw new UsageError("cross-host <PROVENANCE file>...");
    const { groups, problems } = crossHost(rest.map((f) => ({ name: f, text: fs.readFileSync(f, "utf8") })));
    for (const p of problems) console.log(`FAIL ${p}`);
    console.log(problems.length ? `${problems.length} of ${groups} build(s) disagree across hosts` : `ok: ${groups} build(s), one sha256 each`);
    return problems.length ? 1 : 0;
  }
  throw new UsageError("usage: repro.mjs compare|judge|cross-host (see the header)");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { process.exitCode = main(process.argv.slice(2)); }
  catch (e) { console.error(`repro: ${e.message}`); process.exitCode = e instanceof UsageError || e instanceof SyntaxError ? 2 : 1; }
}
