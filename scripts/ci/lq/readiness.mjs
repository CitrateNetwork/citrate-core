#!/usr/bin/env node
// created: 2026-11-29 | branch: feat/v60-lq-wp20-readiness
// author: Larry Klosowski (LQ lane, LQ-WP20; Claude Opus 5.5)
// status: active
//
// 0.6.0 release readiness gate (LQ-WP20, planset 2026-11-07-v060 lanes/LQ_NON_REGRESSION_GUARD.md).
// The checklist is scripts/ci/lq/readiness-060.json: the twelve spec lines, each with a state and
// evidence links, each link carrying the commit it was measured at. The gate answers READY only
// when every line is green and every evidence link is https and was measured at the RC commit.
// Anything else (red, pending, an unknown state, no evidence, a stale rev, no RC) is NOT READY,
// with the red lines named. The gate does not move for schedule (gates.yaml).
//
// Data source (Rule 7): the checklist file. The lines' evidence (CI runs, committed records, the
// live feed) is linked from it and checked by the WP that owns each line, not re-measured here.
//
// Usage:
//   node scripts/ci/lq/readiness.mjs check --file scripts/ci/lq/readiness-060.json [--rc <sha>]
//     --rc defaults to the file's "rc" field. Exit 0 ready, 1 not ready, 2 usage or unreadable file.
// Zero dependencies: node built-ins only.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const LINE_IDS = [
  "ratchets", "tripwires", "regression-suite", "chain", "tlc", "packaged-acceptance",
  "budgets", "static-ratchets", "review-records", "security-gates", "data-migrations", "canary",
];
const HEX40 = /^[0-9a-f]{40}$/;
const clean = (s) => String(s).replace(/[\u0000-\u001f\u007f]/g, "?");

/** Shape errors (fail closed): version 1, exactly the twelve lines, once each. */
export function validate(d) {
  const errs = [];
  if (!d || typeof d !== "object") return ["checklist is not an object"];
  if (d.version !== 1) errs.push("checklist version must be 1");
  if (!Array.isArray(d.lines)) return [...errs, "lines must be an array"];
  const seen = new Set();
  for (const l of d.lines) {
    const id = l && l.id;
    if (!LINE_IDS.includes(id)) errs.push(`unknown line ${clean(id)}`);
    else if (seen.has(id)) errs.push(`duplicate line ${id}`);
    seen.add(id);
  }
  for (const id of LINE_IDS) if (!seen.has(id)) errs.push(`missing line ${id}`);
  return errs;
}

/** { ready, red: [{ id, why }] } for checklist d at RC commit rc. */
export function evaluate(d, rc) {
  const red = [];
  for (const e of validate(d)) red.push({ id: "checklist", why: e });
  if (!rc || !HEX40.test(rc)) red.push({ id: "rc", why: "no release candidate commit named (40 hex)" });
  for (const l of Array.isArray(d && d.lines) ? d.lines : []) {
    if (!LINE_IDS.includes(l && l.id)) continue;
    const why = [];
    if (l.state !== "green") why.push(`state ${clean(l.state)}${l.note ? `: ${clean(l.note)}` : ""}`);
    const ev = Array.isArray(l.evidence) ? l.evidence : [];
    if (!ev.length) why.push("no evidence link");
    for (const e of ev) {
      if (!e || typeof e.url !== "string" || !/^https:\/\/\S+$/.test(e.url)) why.push(`${clean(e && e.url)} is not an https link`);
      else if (rc && HEX40.test(rc) && e.rev !== rc) why.push(`evidence measured at ${clean(String(e.rev)).slice(0, 12)}, not the RC ${rc.slice(0, 12)}`);
    }
    if (why.length) red.push({ id: l.id, why: why.join("; ") });
  }
  return { ready: red.length === 0, red };
}

function main(argv) {
  if (argv[0] !== "check") return usage();
  const o = {};
  for (let i = 1; i < argv.length; i += 2) {
    if (!["--file", "--rc"].includes(argv[i]) || argv[i + 1] === undefined) return usage();
    o[argv[i].slice(2)] = argv[i + 1];
  }
  if (!o.file) return usage();
  let d;
  try { d = JSON.parse(fs.readFileSync(o.file, "utf8")); } catch (e) { console.error(`readiness: cannot read ${clean(o.file)}: ${clean(e.message)}`); return 2; }
  const rc = o.rc ?? d.rc ?? null;
  if (o.rc !== undefined && !HEX40.test(o.rc)) { console.error("readiness: --rc must be a full 40-hex commit"); return 2; }
  const r = evaluate(d, rc);
  if (r.ready) { console.log(`READY: 0.6.0 at ${rc}`); return 0; }
  console.log(`NOT READY (${r.red.length} red):`);
  for (const x of r.red) console.log(`  - ${x.id}: ${x.why}`);
  return 1;
}

function usage() {
  console.error("usage: readiness.mjs check --file <readiness-060.json> [--rc <40-hex sha>]");
  return 2;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exit(main(process.argv.slice(2)));
