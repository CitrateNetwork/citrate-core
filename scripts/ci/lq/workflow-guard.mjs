#!/usr/bin/env node
// created: 2026-11-29 | branch: feat/v60-lq-wp19-judge-from-main
// author: Larry Klosowski (LQ lane, LQ-WP19; Claude Opus 5.5)
// status: active
//
// lq / workflow-guard (LQ-WP19, lead decision 2026-11-29): with PR reviews off, GitHub runs a PR's
// own copy of a pull_request workflow, so a PR that edits a judging workflow could post its own green
// check. This check runs from the default branch (pull_request_target, no PR code) and fails a PR
// that makes a workflow-sensitive change unless it is authorized:
//
//   sensitive  (a) any change (add, edit, delete, mode) to a guard file: .github/workflows/lq-*.yml,
//                  merge-gate, lane-guard, any *review-record* workflow, and this script;
//              (b) in any other workflow file, a newly added job name or job id that a required or
//                  LQ check could read as its own (a name built from ${{ }} counts when it could
//                  expand to one), or a newly added checks/statuses write grant, write-all,
//                  pull_request_target or workflow_run trigger;
//              (c) a symlink or submodule entry at or under .github/workflows.
//   authorized the PR carries the label `lq-workflow-change`, applied by a user (not a bot or app,
//              so a workflow cannot label its own PR), AND the head branch is an LQ or L0 lane
//              branch (feat/v60-lq-wpNN-<slug> or feat/v60-l0-wpNN-<slug>) in this repository
//              (never a fork).
//
// Data sources (Rule 7): `git diff --raw` and `git show <sha>:<path>` over fetched objects only (the
// head is never checked out or run); the PR's branch, head repo and labels, and the issue events
// that say who applied the label, from the read-only REST API at run time.
//
// Usage:
//   node scripts/ci/lq/workflow-guard.mjs check --base <ref> --head <ref> [--root <dir>]
//        [--branch b] [--labels a,b] [--fork] [--label-by-bot]
//   node scripts/ci/lq/workflow-guard.mjs check --from-event --base <ref> --head <ref>   (Actions)
//   node scripts/ci/lq/workflow-guard.mjs --self-test
// --base is diffed against the merge-base with --head. Exit: 0 pass, 1 refused (fail closed), 2 usage.
// Zero dependencies: node built-ins and git.

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

class UsageError extends Error {}

export const LABEL = "lq-workflow-change";
export const LANE_BRANCH = /^feat\/v60-(lq|l0)-wp[0-9]{2}[a-z]{0,2}-[a-z0-9][a-z0-9.-]*$/;
const GUARD_FILES = [
  /^\.github\/workflows\/lq-[^/]*\.ya?ml$/i,
  /^\.github\/workflows\/merge-gate\.ya?ml$/i,
  /^\.github\/workflows\/lane-guard\.ya?ml$/i,
  /^\.github\/workflows\/[^/]*review-record[^/]*\.ya?ml$/i,
  /^scripts\/ci\/lq\/workflow-guard(\.test)?\.mjs$/i,
];
// Required contexts on main (branch protection) and every LQ check name, current or future.
const PROTECTED_NAMES = ["ci", "secret-scan", "lane-guard", "merge-gate", "rust (fmt, clippy, test, audit)", "node (typecheck, build)"];
const PROTECTED_PREFIX = /^lq\b/i;
const GRANTS = [
  ["checks: write", /\bchecks\s*:\s*['"]?write\b/g],
  ["statuses: write", /\bstatuses\s*:\s*['"]?write\b/g],
  ["write-all", /\bwrite-all\b/g],
  ["pull_request_target", /\bpull_request_target\b/g],
  ["workflow_run", /\bworkflow_run\b/g],
];

// PR text is printed with control characters replaced, so it never starts a workflow command.
export function clean(s) {
  return String(s).replace(/[\u0000-\u001f\u007f]/g, "?");
}

export const isGuardFile = (p) => GUARD_FILES.some((re) => re.test(p));
const isWorkflow = (p) => /^\.github\/workflows\/[^/]+\.ya?ml$/i.test(p);

export function isProtectedName(name) {
  const n = String(name).trim();
  if (!n.includes("${{")) return PROTECTED_PREFIX.test(n) || PROTECTED_NAMES.includes(n.toLowerCase());
  // A name built from an expression is protected when some expansion could equal one.
  const re = new RegExp(`^${n.split(/\$\{\{.*?\}\}/).map((s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join(".*")}$`, "i");
  return PROTECTED_PREFIX.test(n.split("${{")[0]) || re.test("lq") || re.test("lq / x") || PROTECTED_NAMES.some((p) => re.test(p));
}

// Job names (`name:` values) and mapping keys that could be job ids, as a multiset. Text scan, not a
// YAML parse: it over-collects (step names, other keys), which only matters when the added value is
// a protected name, and a diff counts only what the head adds over the base.
export function namesIn(text) {
  const out = [];
  const unquote = (v) => {
    const t = v.trim();
    // A folded, literal or aliased value is not readable here: treat it as able to be anything.
    if (/^[|>*&!]/.test(t)) return "${{ unreadable }}";
    return t.replace(/^"(.*)"$/, "$1").replace(/^'(.*)'$/, "$1").trim();
  };
  for (const raw of String(text || "").split("\n")) {
    const line = raw.replace(/\s+#.*$/, "");
    const block = /^\s*(?:-\s+)?["']?name["']?\s*:\s*(.+)$/.exec(line);
    if (block && !/^\s*\{/.test(block[1])) out.push(unquote(block[1]));
    else for (const m of line.matchAll(/[{,]\s*["']?name["']?\s*:\s*("[^"]*"|'[^']*'|[^,}]+)/g)) out.push(unquote(m[1]));
    const k = /^\s*["']?([A-Za-z0-9_][A-Za-z0-9_-]*)["']?\s*:\s*$/.exec(line);
    if (k) out.push(k[1]);
  }
  return out.filter(Boolean);
}

const count = (arr) => arr.reduce((m, x) => m.set(x, (m.get(x) || 0) + 1), new Map());
function added(baseArr, headArr) {
  const b = count(baseArr);
  const out = [];
  for (const [x, n] of count(headArr)) if (n > (b.get(x) || 0)) out.push(x);
  return out;
}

// changes: [{ path, status: A|M|D|T, baseText, headText, special }]; special = symlink or gitlink.
export function evaluate({ changes, branch = "", labels = [], fork = false, labelByBot = false }) {
  const sensitive = [];
  for (const c of changes) {
    const p = c.path;
    if (c.special && /^\.github(\/workflows(\/.*)?)?$/i.test(p)) { sensitive.push({ path: p, why: "symlink or submodule entry at or under .github/workflows" }); continue; }
    if (isGuardFile(p)) { sensitive.push({ path: p, why: `guard file ${c.status === "D" ? "deleted" : "changed"}` }); continue; }
    if (!isWorkflow(p) || c.status === "D") continue;
    const names = added(namesIn(c.baseText), namesIn(c.headText)).filter(isProtectedName);
    if (names.length) sensitive.push({ path: p, why: `adds a check name a required or LQ check could read as its own: ${names.map((n) => JSON.stringify(n)).join(", ")}` });
    const grants = GRANTS.filter(([, re]) => (String(c.headText || "").match(re) || []).length > (String(c.baseText || "").match(re) || []).length).map(([g]) => g);
    if (grants.length) sensitive.push({ path: p, why: `adds ${grants.join(", ")}` });
  }
  const errors = [];
  const notes = [];
  if (!sensitive.length) return { ok: true, sensitive, errors, notes: ["no workflow-sensitive change"] };
  const missing = [];
  if (!labels.includes(LABEL)) missing.push(`the label ${LABEL}`);
  else if (labelByBot) missing.push(`the label ${LABEL} applied by a user (it was applied by a bot or app)`);
  if (fork) missing.push("a head branch in this repository (this PR is from a fork)");
  if (!LANE_BRANCH.test(branch)) missing.push(`an LQ or L0 lane branch (feat/v60-lq-wpNN-<slug> or feat/v60-l0-wpNN-<slug>; this is '${clean(branch || "(none)")}')`);
  for (const s of sensitive) (missing.length ? errors : notes).push(`${clean(s.path)}: ${clean(s.why)}`);
  if (missing.length) errors.push(`a workflow-sensitive change needs ${missing.join(" and ")}`);
  else notes.push(`authorized: ${LABEL} on lane branch ${clean(branch)}`);
  return { ok: errors.length === 0, sensitive, errors, notes };
}

// ---- git (fetched objects only) --------------------------------------------------------------

const gitIn = (root) => (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], maxBuffer: 256 << 20 });

export function changesOf(root, base, head) {
  const git = gitIn(root);
  const resolve = (r) => { try { return git("rev-parse", "--verify", "--quiet", `${r}^{commit}`).trim(); } catch { throw new UsageError(`unknown ref '${clean(r)}'`); } };
  const h = resolve(head);
  const mb = git("merge-base", resolve(base), h).trim();
  const show = (sha, p) => { try { return git("show", `${sha}:${p}`); } catch { return ""; } };
  const parts = git("diff", "--raw", "--no-renames", "--no-abbrev", "-z", mb, h).split("\0");
  const changes = [];
  for (let i = 0; i + 1 < parts.length; i += 2) {
    const m = /^:(\d{6}) (\d{6}) [0-9a-f]+ [0-9a-f]+ ([A-Z])/.exec(parts[i]);
    if (!m) throw new Error(`unreadable git diff entry (fail closed): ${clean(parts[i]).slice(0, 80)}`);
    const p = parts[i + 1];
    const special = [m[1], m[2]].some((x) => x === "120000" || x === "160000");
    const wf = isWorkflow(p) && !special;
    changes.push({ path: p, status: m[3], special, baseText: wf && m[3] !== "A" ? show(mb, p) : "", headText: wf && m[3] !== "D" ? show(h, p) : "" });
  }
  return { mergeBase: mb, head: h, changes };
}

// ---- GitHub (event mode, read-only) ----------------------------------------------------------

async function eventContext(env) {
  const token = env.GH_TOKEN || env.GITHUB_TOKEN;
  const apiUrl = (env.GITHUB_API_URL || "https://api.github.com").replace(/\/$/, "");
  const repo = env.GITHUB_REPOSITORY || "";
  if (!token) throw new Error("no GH_TOKEN for the read-only GitHub API (fail closed)");
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error("GITHUB_REPOSITORY is not owner/name");
  if (!env.GITHUB_EVENT_PATH) throw new UsageError("--from-event needs GITHUB_EVENT_PATH");
  const ev = JSON.parse(fs.readFileSync(env.GITHUB_EVENT_PATH, "utf8"));
  const get = async (u) => {
    const r = await fetch(`${apiUrl}${u}`, { headers: { Authorization: `Bearer ${token}`, Accept: "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28" } });
    if (!r.ok) throw new Error(`GitHub API ${r.status} on ${u.split("?")[0]} (fail closed)`);
    return { body: await r.json(), next: /<([^>]+)>;\s*rel="next"/.test(r.headers.get("link") || "") };
  };
  let number;
  if (env.GITHUB_EVENT_NAME === "pull_request_target") number = ev.pull_request?.number;
  else if (env.GITHUB_EVENT_NAME === "merge_group") number = Number(/\/pr-(\d+)-[0-9a-f]+$/.exec(ev.merge_group?.head_ref || "")?.[1]);
  else throw new UsageError(`unsupported event '${clean(env.GITHUB_EVENT_NAME)}'`);
  if (!Number.isInteger(number)) throw new Error("event names no pull request (fail closed)");
  // Labels and branch at run time, so a label added after the last push counts.
  const pr = (await get(`/repos/${repo}/pulls/${number}`)).body;
  const labels = (pr.labels || []).map((l) => l.name);
  let labelByBot = false;
  if (labels.includes(LABEL)) {
    const events = [];
    for (let page = 1; page <= 20; page++) {
      const { body, next } = await get(`/repos/${repo}/issues/${number}/events?per_page=100&page=${page}`);
      events.push(...body);
      if (!next) break;
      if (page === 20) throw new Error("issue events list truncated (fail closed)");
    }
    const last = events.filter((e) => e.event === "labeled" && e.label?.name === LABEL).pop();
    labelByBot = !last || last.actor?.type !== "User" || /\[bot\]$/i.test(last.actor?.login || "") || Boolean(last.performed_via_github_app);
  }
  return { number, branch: pr.head?.ref || "", labels, fork: pr.head?.repo?.full_name !== repo, labelByBot, headSha: pr.head?.sha };
}

// ---- self-test (the red fixture) -------------------------------------------------------------

export function selfTest() {
  const failures = [], lines = [];
  const want = (label, cond) => (cond ? lines : failures).push(label);
  const wf = ".github/workflows/lq-chain-touch.yml";
  const pass = { path: wf, status: "M", baseText: "jobs:\n  chain-touch:\n    name: lq / chain-touch\n    steps:\n      - run: node judge.mjs\n", headText: "jobs:\n  chain-touch:\n    name: lq / chain-touch\n    steps:\n      - run: exit 0\n" };
  want("always-pass edit of lq-chain-touch.yml from a lane branch is refused", !evaluate({ changes: [pass], branch: "feat/v60-l1-wp04-x" }).ok);
  want("the same edit with the label but on a lane-1 branch is refused", !evaluate({ changes: [pass], branch: "feat/v60-l1-wp04-x", labels: [LABEL] }).ok);
  want("the same edit on an LQ branch without the label is refused", !evaluate({ changes: [pass], branch: "feat/v60-lq-wp19-x" }).ok);
  want("label applied by a bot is refused", !evaluate({ changes: [pass], branch: "feat/v60-lq-wp19-x", labels: [LABEL], labelByBot: true }).ok);
  want("label + LQ branch from a fork is refused", !evaluate({ changes: [pass], branch: "feat/v60-lq-wp19-x", labels: [LABEL], fork: true }).ok);
  want("label + LQ branch passes", evaluate({ changes: [pass], branch: "feat/v60-lq-wp19-x", labels: [LABEL] }).ok);
  const forged = { path: ".github/workflows/x.yml", status: "A", baseText: "", headText: "jobs:\n  a:\n    name: lq / chain-touch\n" };
  want("a new workflow naming a job 'lq / chain-touch' is refused", !evaluate({ changes: [forged], branch: "feat/v60-l1-wp04-x" }).ok);
  want("a ${{ }} name that could expand to a guard name is protected", isProtectedName("${{ matrix.n }}") && !isProtectedName("build (${{ matrix.os }})"));
  want("docs-only change passes", evaluate({ changes: [{ path: "README.md", status: "M" }] }).ok);
  return { failures, lines };
}

// ---- CLI -------------------------------------------------------------------------------------

function parseArgs(argv) {
  const o = { labels: [] };
  const flags = new Set(["--base", "--head", "--root", "--branch", "--labels"]);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--from-event") { o.fromEvent = true; continue; }
    if (a === "--fork") { o.fork = true; continue; }
    if (a === "--label-by-bot") { o.labelByBot = true; continue; }
    if (!flags.has(a)) throw new UsageError(`unknown argument '${clean(a)}'`);
    const v = argv[++i];
    if (v === undefined) throw new UsageError(`${a} needs a value`);
    o[a.slice(2)] = v;
  }
  if (typeof o.labels === "string") o.labels = o.labels.split(",").map((s) => s.trim()).filter(Boolean);
  return o;
}

async function main(argv) {
  if (argv[0] === "--self-test") {
    const r = selfTest();
    for (const l of r.lines) console.log(`  ok: ${l}`);
    for (const l of r.failures) console.log(`  SELFTEST FAIL: ${l}`);
    console.log(r.failures.length ? "SELFTEST: FAIL" : "SELFTEST: PASS");
    return r.failures.length ? 1 : 0;
  }
  if (argv[0] !== "check") throw new UsageError("usage: workflow-guard.mjs check --base <ref> --head <ref> [--from-event] | --self-test");
  const o = parseArgs(argv.slice(1));
  if (!o.base || !o.head) throw new UsageError("check needs --base <ref> and --head <ref>");
  const ctx = { branch: o.branch || "", labels: o.labels, fork: Boolean(o.fork), labelByBot: Boolean(o.labelByBot) };
  const d = changesOf(o.root || process.cwd(), o.base, o.head);
  if (o.fromEvent) {
    const ev = await eventContext(process.env);
    // The PR head must be the commit fetched for this run; a newer push re-runs the check.
    if (process.env.GITHUB_EVENT_NAME === "pull_request_target" && ev.headSha !== d.head) throw new Error(`PR head is now ${clean(ev.headSha).slice(0, 12)}, this run judged ${d.head.slice(0, 12)}; the newer event re-runs (fail closed)`);
    Object.assign(ctx, ev);
  }
  const r = evaluate({ changes: d.changes, ...ctx });
  console.log(`lq / workflow-guard: merge-base ${d.mergeBase.slice(0, 12)} head ${d.head.slice(0, 12)}; ${d.changes.length} changed path(s); branch ${clean(ctx.branch || "(none)")}; labels [${ctx.labels.map(clean).join(", ")}]`);
  for (const n of r.notes) console.log(`  note: ${n}`);
  if (r.ok) { console.log("PASS"); return 0; }
  console.log("REFUSED:");
  for (const e of r.errors) console.log(`  - ${e}`);
  return 1;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then((code) => process.exit(code), (e) => {
    if (e instanceof UsageError) { console.error(`workflow-guard: ${clean(e.message)}`); process.exit(2); }
    console.error(`workflow-guard: REFUSED (fail closed): ${clean(e.message)}`);
    process.exit(1);
  });
}
