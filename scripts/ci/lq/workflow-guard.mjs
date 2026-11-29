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
//   sensitive  any change (add, edit, delete, mode) to a file under .github/workflows/ or
//              .github/actions/, to this script or its test, or a symlink or submodule entry at
//              .github, .github/workflows or .github/actions. (Security review of #1023: a text scan
//              for forged check names and new grants had eleven bypasses, and an existing required
//              job could be edited to exit 0. Workflow edits are rare; every one is now judged.)
//   authorized the PR carries the label `lq-workflow-change`, last applied by a user (not a bot or
//              app, so a workflow cannot label its own PR) AFTER the head commit's first check suite
//              (GitHub server time, so a label applied on one push does not authorize a later one),
//              AND the head branch is an LQ or L0 lane branch (feat/v60-lq-wpNN-<slug> or
//              feat/v60-l0-wpNN-<slug>) in this repository (never a fork).
//   not closed here (owner items): every agent acts as one user account, so the label is not an
//              independent approval; and a run from another base branch, or a Checks API post from
//              a push workflow, can still put a same-named check on the head (needs a ruleset
//              "required workflow" pinned to main, or a GitHub App check).
//
// Data sources (Rule 7): `git diff --raw` and `git show <sha>:<path>` over fetched objects only (the
// head is never checked out or run); the PR's branch, head repo and labels, and the issue events
// that say who applied the label and when, and the head commit's check suites (when it was
// first pushed), from the read-only REST API at run time.
//
// Usage:
//   node scripts/ci/lq/workflow-guard.mjs check --base <ref> --head <ref> [--root <dir>]
//        [--branch b] [--labels a,b] [--fork] [--label-by-bot] [--label-stale]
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
const SENSITIVE = [
  /^\.github\/workflows\//i,
  /^\.github\/actions\//i,
  /^scripts\/ci\/lq\/workflow-guard(\.test)?\.mjs$/i,
];
const SPECIAL_AT = /^\.github(\/(workflows|actions)(\/.*)?)?$/i;

// PR text is printed with control characters replaced, so it never starts a workflow command.
export function clean(s) {
  return String(s).replace(/[\u0000-\u001f\u007f]/g, "?");
}

export const isSensitivePath = (p) => SENSITIVE.some((re) => re.test(p));

// Whether the last `labeled` event for LABEL authorizes the head: applied by a user, and after the
// head commit's first check suite was created. events: the issue events; suites: the head's check
// suites. Both come from GitHub (server time); no check suite at all fails closed.
export function labelAuthorization(events, suites) {
  const last = (events || []).filter((e) => e.event === "labeled" && e.label?.name === LABEL).pop();
  if (!last) return { byBot: true, stale: true };
  const byBot = last.actor?.type !== "User" || /\[bot\]$/i.test(last.actor?.login || "") || Boolean(last.performed_via_github_app);
  const times = (suites || []).map((x) => Date.parse(x.created_at)).filter(Number.isFinite);
  if (!times.length) throw new Error("the head commit has no check suite, so when it was pushed is unknown (fail closed)");
  const at = Date.parse(last.created_at);
  return { byBot, stale: !Number.isFinite(at) || at <= Math.min(...times) };
}

// changes: [{ path, status: A|M|D|T, baseText, headText, special }]; special = symlink or gitlink.
export function evaluate({ changes, branch = "", labels = [], fork = false, labelByBot = false, labelStale = false }) {
  const sensitive = [];
  for (const c of changes) {
    const p = c.path;
    if (c.special && SPECIAL_AT.test(p)) sensitive.push({ path: p, why: "symlink or submodule entry at .github, .github/workflows or .github/actions" });
    else if (isSensitivePath(p)) sensitive.push({ path: p, why: `workflow file ${({ A: "added", D: "deleted", T: "type changed" })[c.status] || "changed"}` });
  }
  const errors = [];
  const notes = [];
  if (!sensitive.length) return { ok: true, sensitive, errors, notes: ["no workflow-sensitive change"] };
  const missing = [];
  if (!labels.includes(LABEL)) missing.push(`the label ${LABEL}`);
  else if (labelByBot) missing.push(`the label ${LABEL} applied by a user (it was applied by a bot or app)`);
  else if (labelStale) missing.push(`the label ${LABEL} applied after the head commit was pushed (remove it and apply it again on this head)`);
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
  const parts = git("diff", "--raw", "--no-renames", "--no-abbrev", "-z", mb, h).split("\0");
  const changes = [];
  for (let i = 0; i + 1 < parts.length; i += 2) {
    const m = /^:(\d{6}) (\d{6}) [0-9a-f]+ [0-9a-f]+ ([A-Z])/.exec(parts[i]);
    if (!m) throw new Error(`unreadable git diff entry (fail closed): ${clean(parts[i]).slice(0, 80)}`);
    const p = parts[i + 1];
    const special = [m[1], m[2]].some((x) => x === "120000" || x === "160000");
    // A mode-only change shows as M with different modes; it is a change like any other.
    changes.push({ path: p, status: m[3], special });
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
  let labelByBot = false, labelStale = false;
  if (labels.includes(LABEL)) {
    const events = [];
    for (let page = 1; page <= 20; page++) {
      const { body, next } = await get(`/repos/${repo}/issues/${number}/events?per_page=100&page=${page}`);
      events.push(...body);
      if (!next) break;
      if (page === 20) throw new Error("issue events list truncated (fail closed)");
    }
    const sha = String(pr.head?.sha || "");
    if (!/^[0-9a-f]{40}$/.test(sha)) throw new Error("the PR names no head sha (fail closed)");
    const suites = [];
    for (let page = 1; page <= 20; page++) {
      const { body, next } = await get(`/repos/${repo}/commits/${sha}/check-suites?per_page=100&page=${page}`);
      suites.push(...(body.check_suites || []));
      if (!next) break;
      if (page === 20) throw new Error("check suite list truncated (fail closed)");
    }
    ({ byBot: labelByBot, stale: labelStale } = labelAuthorization(events, suites));
  }
  return { number, branch: pr.head?.ref || "", labels, fork: pr.head?.repo?.full_name !== repo, labelByBot, labelStale, headSha: pr.head?.sha };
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
  want("an exit 0 edit of an existing required job in ci.yml is refused", !evaluate({ changes: [{ path: ".github/workflows/ci.yml", status: "M" }], branch: "feat/v60-l1-wp04-x" }).ok);
  want("a local composite action change is refused", !evaluate({ changes: [{ path: ".github/actions/a/action.yml", status: "A" }], branch: "feat/v60-l1-wp04-x" }).ok);
  want("a stale label is refused", !evaluate({ changes: [pass], branch: "feat/v60-lq-wp19-x", labels: [LABEL], labelStale: true }).ok);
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
    if (a === "--label-stale") { o.labelStale = true; continue; }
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
  const ctx = { branch: o.branch || "", labels: o.labels, fork: Boolean(o.fork), labelByBot: Boolean(o.labelByBot), labelStale: Boolean(o.labelStale) };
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
