#!/usr/bin/env node
// created: 2026-11-30 | branch: feat/v60-lq-wp16b-perf-budgets | author: Larry Klosowski | status: active
// =====================================================================
// LQ-WP16 (0.6.0): performance budgets, release/perf-budgets.json.
//
//   node scripts/ci/lq/perf-budget.mjs check --budgets release/perf-budgets.json [--strict] run1.json run2.json run3.json ...
//   node scripts/ci/lq/perf-budget.mjs baseline [--expect-version 0.5.9] run1.json run2.json run3.json ...   (prints medians as JSON)
//
// A run file is one measured run on a GitHub-hosted runner:
//   {"version", "runner", "url", "launch_to_sidecars_s", "first_token_ms_t0", "idle_rss_mb_app",
//    "rss_mb_by_process": {"citrate-core": MB, "citrate": MB, ...}}
// idle_rss_mb_total is the sum of rss_mb_by_process (app + every sidecar, 120 s after launch).
//
// A budget is {factor, baseline}: the limit is baseline.median * factor, where baseline is the
// 0.5.9 median of at least 3 runs on ONE runner type, with each run's link. Budgets are relative to
// that runner type (first token on hosted runners is CPU only), so a run on another runner type is
// refused. Runs must be distinct (distinct, non-empty links) and a baseline's runs one version. A null baseline means "not measured yet": reported as unmeasured, a failure under
// --strict. Nothing is guessed. At least 3 runs are required, and the median decides.
// When idle_rss_mb_total is over, the report names the process that grew the most against the
// baseline's per-process medians.
//
// Exit 0 within every limit; 1 a budget is over (or, with --strict, unmeasured); 2 usage error,
// unreadable input, fewer than 3 runs, a run missing a measure, or a runner mismatch.
// No dependencies beyond Node's standard library.
// =====================================================================
import fs from "node:fs";
import { fileURLToPath } from "node:url";

export const MEASURES = ["launch_to_sidecars_s", "first_token_ms_t0", "idle_rss_mb_app", "idle_rss_mb_total"];
export const MIN_RUNS = 3;

export function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

const isNum = (x) => typeof x === "number" && Number.isFinite(x) && x >= 0;
const isStr = (x) => typeof x === "string" && x.length > 0;

/** true when there are at least MIN_RUNS links, every one non-empty, no two equal. */
export function distinctLinks(links) {
  return Array.isArray(links) && links.length >= MIN_RUNS && links.every(isStr) && new Set(links).size === links.length;
}
const DISTINCT = `at least ${MIN_RUNS} distinct, non-empty run links (one run counted twice is not two runs)`;

/** The value of one measure in one run (idle_rss_mb_total is derived), or undefined. */
export function measureOf(r, id) {
  if (id === "idle_rss_mb_total") {
    const p = r.rss_mb_by_process;
    if (!p || typeof p !== "object" || Object.keys(p).length === 0) return undefined;
    const v = Object.values(p);
    return v.every(isNum) ? v.reduce((a, b) => a + b, 0) : undefined;
  }
  return isNum(r[id]) ? r[id] : undefined;
}

export function validateBudgets(b) {
  if (!b || b.version !== 1 || !b.budgets || typeof b.budgets !== "object") throw new Error("perf budgets: version 1 with a budgets object is required");
  for (const [id, x] of Object.entries(b.budgets)) {
    if (!MEASURES.includes(id)) throw new Error(`perf budgets: unknown measure ${id}`);
    if (!isNum(x.factor) || x.factor < 1) throw new Error(`perf budgets: ${id} factor must be a number >= 1`);
    if (x.baseline === null) continue;
    const bl = x.baseline;
    if (!bl || !isNum(bl.median) || typeof bl.runner !== "string" || !bl.runner) throw new Error(`perf budgets: ${id} baseline needs median and runner (or null)`);
    if (!Array.isArray(bl.runs) || bl.runs.length < MIN_RUNS) throw new Error(`perf budgets: ${id} baseline needs at least ${MIN_RUNS} run links`);
    if (!distinctLinks(bl.runs)) throw new Error(`perf budgets: ${id} baseline needs ${DISTINCT}`);
    if (!isStr(bl.version)) throw new Error(`perf budgets: ${id} baseline needs the version its runs measured`);
  }
  return b;
}

function sameRunner(runs) {
  const set = new Set(runs.map((r) => r.runner));
  return set.size === 1 && typeof runs[0].runner === "string" && runs[0].runner ? runs[0].runner : null;
}

/**
 * Medians of >= 3 distinct runs of ONE version, in the baseline shape perf-budgets.json stores.
 * opts.expectVersion: every run must be of that version (the 0.5.9 step passes "0.5.9").
 * opts.warn: told about each measure left out because a run lacks it (default: stderr).
 */
export function baseline(runs, opts = {}) {
  const warn = opts.warn ?? ((m) => console.error(m));
  if (runs.length < MIN_RUNS) throw new Error(`baseline needs at least ${MIN_RUNS} runs (got ${runs.length})`);
  if (!distinctLinks(runs.map((r) => r.url))) throw new Error(`baseline needs ${DISTINCT}`);
  const runner = sameRunner(runs);
  if (!runner) throw new Error("baseline: every run must name the same runner type");
  const versions = [...new Set(runs.map((r) => r.version))];
  if (versions.length !== 1 || !isStr(versions[0])) throw new Error(`baseline: every run must carry one version (got ${versions.map(String).join(", ")})`);
  const version = versions[0];
  if (opts.expectVersion !== undefined && version !== opts.expectVersion) throw new Error(`baseline: runs are of version ${version}, expected ${opts.expectVersion}`);
  const out = {};
  for (const id of MEASURES) {
    const v = runs.map((r) => measureOf(r, id));
    const lacking = runs.filter((_, i) => v[i] === undefined).map((r) => r.url);
    if (lacking.length) { warn(`baseline: ${id} left out, missing in ${lacking.join(", ")}`); continue; }
    out[id] = { runner, median: median(v), runs: runs.map((r) => r.url), version };
    if (id === "idle_rss_mb_total") {
      const names = [...new Set(runs.flatMap((r) => Object.keys(r.rss_mb_by_process)))].sort();
      out[id].by_process = Object.fromEntries(names.map((n) => [n, median(runs.map((r) => r.rss_mb_by_process[n] ?? 0))]));
    }
  }
  return out;
}

/** The process whose median RSS grew the most against the baseline's per-process medians. */
function grewMost(runs, byProcess) {
  if (!byProcess) return null;
  const names = [...new Set([...Object.keys(byProcess), ...runs.flatMap((r) => Object.keys(r.rss_mb_by_process || {}))])];
  let best = null;
  for (const n of names) {
    const to = median(runs.map((r) => (r.rss_mb_by_process || {})[n] ?? 0));
    const from = byProcess[n] ?? 0;
    if (!best || to - from > best.to - best.from) best = { process: n, from, to };
  }
  return best && best.to > best.from ? best : null;
}

export function check(budgetsIn, runs, opts = {}) {
  const b = validateBudgets(budgetsIn);
  const errors = [];
  const rows = [];
  if (runs.length < MIN_RUNS) errors.push(`needs at least ${MIN_RUNS} runs, got ${runs.length} (the median of 3 decides)`);
  const runner = runs.length ? sameRunner(runs) : null;
  if (runs.length && !runner) errors.push("every run must name the same runner type");
  if (runs.length >= MIN_RUNS && !distinctLinks(runs.map((r) => r.url))) errors.push(`needs ${DISTINCT}`);
  for (const [id, x] of Object.entries(b.budgets)) {
    if (x.baseline && runner && x.baseline.runner !== runner) errors.push(`${id}: runs are on runner ${runner}, the baseline on ${x.baseline.runner}; a budget is relative to one runner type`);
    const v = runs.map((r) => measureOf(r, id));
    const missing = v.map((y, i) => (y === undefined ? runs[i].url || `run ${i + 1}` : null)).filter(Boolean);
    if (missing.length) { errors.push(`${id}: missing in ${missing.join(", ")}`); continue; }
    if (runs.length === 0) continue;
    const m = median(v);
    if (x.baseline === null) { rows.push({ id, status: "unmeasured", median: m, limit: null }); continue; }
    const limit = Math.round(x.baseline.median * x.factor * 1000) / 1000;
    const row = { id, status: m > limit ? "over" : "ok", median: m, limit, baseline: x.baseline.median, factor: x.factor };
    if (row.status === "over" && id === "idle_rss_mb_total") row.grew = grewMost(runs, x.baseline.by_process);
    rows.push(row);
  }
  const over = rows.filter((r) => r.status === "over");
  const unmeasured = rows.filter((r) => r.status === "unmeasured");
  const ok = errors.length === 0 && over.length === 0 && !(opts.strict && unmeasured.length);
  return { ok, errors, rows, runner, strict: !!opts.strict };
}

export function renderText(r) {
  const out = [];
  for (const e of r.errors) out.push(`REFUSED ${e}`);
  for (const x of r.rows) {
    const use = x.limit !== null && x.limit !== undefined ? ` ${((x.median / x.limit) * 100).toFixed(1)}% of limit ${x.limit} (${x.baseline} x ${x.factor})` : " (no 0.5.9 baseline yet)";
    const grew = x.grew ? `; grew most: ${x.grew.process} ${x.grew.from} -> ${x.grew.to} MB` : "";
    out.push(`${x.id} median ${x.median}${use} ${x.status.toUpperCase()}${grew}`);
  }
  out.push(r.ok ? "PASS" : "FAIL");
  return out.join("\n");
}

function readJson(p) {
  try { return JSON.parse(fs.readFileSync(p, "utf8")); } catch (e) { throw new Error(`cannot read ${p}: ${e.message}`); }
}

export function main(argv) {
  const [cmd, ...rest] = argv;
  try {
    if (cmd === "baseline") {
      let expectVersion;
      const files = [];
      for (let i = 0; i < rest.length; i++) {
        if (rest[i] === "--expect-version") expectVersion = rest[++i] ?? "";
        else if (rest[i].startsWith("--")) { console.error(`unknown flag ${rest[i]}`); return 2; }
        else files.push(rest[i]);
      }
      console.log(JSON.stringify(baseline(files.map(readJson), { expectVersion }), null, 2));
      return 0;
    }
    if (cmd !== "check") { console.error("usage: perf-budget.mjs check --budgets <file> [--strict] <run.json>... | baseline [--expect-version <v>] <run.json>..."); return 2; }
    let file = "", strict = false;
    const files = [];
    for (let i = 0; i < rest.length; i++) {
      if (rest[i] === "--budgets") file = rest[++i] ?? "";
      else if (rest[i] === "--strict") strict = true;
      else if (rest[i].startsWith("--")) { console.error(`unknown flag ${rest[i]}`); return 2; }
      else files.push(rest[i]);
    }
    if (!file) { console.error("--budgets <file> is required"); return 2; }
    const r = check(readJson(file), files.map(readJson), { strict });
    console.log(renderText(r));
    if (r.errors.length) return 2;
    return r.ok ? 0 : 1;
  } catch (e) {
    console.error(String(e.message || e));
    return 2;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) process.exit(main(process.argv.slice(2)));
