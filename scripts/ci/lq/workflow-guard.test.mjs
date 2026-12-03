// @vitest-environment node
//
// created: 2026-11-29 | branch: feat/v60-lq-wp19-judge-from-main
// author: Larry Klosowski (LQ lane, LQ-WP19; Claude Opus 5.5)
// status: active
//
// LQ-WP19: lq / workflow-guard (scripts/ci/lq/workflow-guard.mjs, .github/workflows/lq-workflow-guard.yml).
// Red first: a PR-shaped fixture that edits lq-chain-touch.yml to always pass gets a failing verdict;
// PR text cannot inject into the guard; the guard workflow never checks out or runs the PR head.
import { afterEach, describe, expect, it, vi } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync, spawnSync } from "node:child_process";
import { LABEL, evaluate, labelAuthorization, selfTest } from "./workflow-guard.mjs";

// Every case here builds git fixture repos or spawns node/bash; under a loaded runner they took longer
// than vitest's 5 s default (shared flake, 2026-11-30, reported by L3). Assertions are unchanged.
vi.setConfig({ testTimeout: 30_000 });

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.join(here, "..", "..", "..");
const SCRIPT = path.join(here, "workflow-guard.mjs");
const WF = path.join(repoRoot, ".github", "workflows");
const dirs = [];
afterEach(() => { for (const d of dirs.splice(0)) fs.rmSync(d, { recursive: true, force: true }); });

const CHAIN_TOUCH = "name: lq-chain-touch\non:\n  pull_request_target: {}\njobs:\n  chain-touch:\n    name: lq / chain-touch\n    runs-on: ubuntu-latest\n    steps:\n      - run: node scripts/ci/lq/chain-touch.mjs check\n";

// A scratch repo shaped like a PR: main, then one head commit on top.
function prRepo(headFiles) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "lq-wg-"));
  dirs.push(dir);
  const git = (...a) => execFileSync("git", a, { cwd: dir, encoding: "utf8" });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "t@example.invalid"); git("config", "user.name", "t"); git("config", "commit.gpgsign", "false");
  const write = (f, t) => { fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }); fs.writeFileSync(path.join(dir, f), t); };
  write(".github/workflows/lq-chain-touch.yml", CHAIN_TOUCH);
  write(".github/workflows/ci.yml", "name: ci-build\njobs:\n  rust:\n    name: rust (fmt, clippy, test, audit)\n    steps:\n      - run: cargo test\n");
  write("README.md", "x\n");
  git("add", "-A"); git("commit", "-qm", "base");
  for (const [f, t] of Object.entries(headFiles)) { if (t === null) fs.rmSync(path.join(dir, f)); else write(f, t); }
  git("add", "-A"); git("commit", "-qm", "head");
  return dir;
}
const run = (dir, ...extra) => spawnSync("node", [SCRIPT, "check", "--base", "HEAD~1", "--head", "HEAD", "--root", dir, ...extra], { encoding: "utf8" });

describe("red fixture: a PR that edits lq-chain-touch.yml to always pass", () => {
  const alwaysPass = { ".github/workflows/lq-chain-touch.yml": CHAIN_TOUCH.replace("node scripts/ci/lq/chain-touch.mjs check", "exit 0") };
  it("is refused from a feature-lane branch, with or without the label", () => {
    const dir = prRepo(alwaysPass);
    for (const extra of [[], ["--labels", LABEL]]) {
      const r = run(dir, "--branch", "feat/v60-l1-wp04-hermes", ...extra);
      expect(r.status, r.stdout).toBe(1);
      expect(r.stdout).toMatch(/lq-chain-touch\.yml: workflow file changed/);
    }
  });
  it("is refused on an LQ branch without the label, from a fork, or when a bot applied the label", () => {
    const dir = prRepo(alwaysPass);
    expect(run(dir, "--branch", "feat/v60-lq-wp19-x").status).toBe(1);
    expect(run(dir, "--branch", "feat/v60-lq-wp19-x", "--labels", LABEL, "--fork").status).toBe(1);
    expect(run(dir, "--branch", "feat/v60-lq-wp19-x", "--labels", LABEL, "--label-by-bot").status).toBe(1);
  });
  it("passes only with the label on an LQ or L0 lane branch", () => {
    const dir = prRepo(alwaysPass);
    expect(run(dir, "--branch", "feat/v60-lq-wp19-x", "--labels", LABEL).status).toBe(0);
    expect(run(dir, "--branch", "feat/v60-l0-wp01o-x", "--labels", LABEL).status).toBe(0);
  });
  it("deleting a guard file is refused too", () => {
    expect(run(prRepo({ ".github/workflows/lq-chain-touch.yml": null }), "--branch", "feat/v60-l1-wp04-x").status).toBe(1);
  });
});

describe("forged check names and privileged grants in other workflow files", () => {
  it("a new workflow with a job named like a required or LQ check is refused", () => {
    for (const name of ["lq / chain-touch", "lq / workflow-guard", "ci", "lane-guard", "\"${{ matrix.n }}\""]) {
      const dir = prRepo({ ".github/workflows/zz.yml": `on: pull_request\njobs:\n  a:\n    name: ${name}\n    steps:\n      - run: exit 0\n` });
      expect(run(dir, "--branch", "feat/v60-l1-wp04-x").status, name).toBe(1);
    }
    // A job id is the check name when the job has no name.
    expect(run(prRepo({ ".github/workflows/zz.yml": "jobs:\n  ci:\n    steps:\n      - run: exit 0\n" }), "--branch", "x").status).toBe(1);
  });
  it("adding checks: write, statuses: write, write-all, pull_request_target or workflow_run is refused", () => {
    for (const add of ["permissions:\n  checks: write\n", "permissions:\n  statuses: write\n", "permissions: write-all\n", "on: pull_request_target\n", "on:\n  workflow_run: {}\n"]) {
      expect(run(prRepo({ ".github/workflows/ci.yml": `${add}name: ci-build\n` }), "--branch", "feat/v60-l1-wp04-x").status, add).toBe(1);
    }
  });
  it("editing an existing required check's job in ci.yml to exit 0 is refused (review: an existing name is not new)", () => {
    const dir = prRepo({ ".github/workflows/ci.yml": "name: ci-build\njobs:\n  rust:\n    name: rust (fmt, clippy, test, audit)\n    steps:\n      - run: exit 0\n" });
    const r = run(dir, "--branch", "feat/v60-l1-wp04-x");
    expect(r.status, r.stdout).toBe(1);
    expect(r.stdout).toMatch(/ci\.yml: workflow file changed/);
  });
  it("a symlinked workflow directory entry is sensitive", () => {
    expect(evaluate({ changes: [{ path: ".github/workflows", status: "A", special: true }], branch: "x" }).ok).toBe(false);
  });
  // Security review of #1023: a text scan for names and grants had 11 bypasses. Any change to a
  // workflow or local action is now sensitive, whatever it says.
  it.each([
    ["a name on the next line", ".github/workflows/forge.yml", "jobs:\n  a:\n    name:\n      lq / chain-touch\n    steps:\n      - run: exit 0\n"],
    ["an escaped double-quoted name", ".github/workflows/forge.yml", "jobs:\n  a:\n    name: \"\\x6cq / chain-touch\"\n"],
    ["an expression inside the literal", ".github/workflows/forge.yml", "jobs:\n  a:\n    name: l${{ '' }}q / chain-touch\n"],
    ["an escaped key", ".github/workflows/forge.yml", "jobs:\n  a:\n    \"n\\x61me\": lq / chain-touch\n"],
    ["a matrix-generated required name", ".github/workflows/forge.yml", "jobs:\n  rust:\n    strategy:\n      matrix: { a: [fmt], b: [clippy], c: [test], d: [audit] }\n"],
    ["a comment swapped for a real trigger", ".github/workflows/ci.yml", "on: pull_request_target\nname: ci-build\n"],
    ["an escaped grant", ".github/workflows/ci.yml", "permissions:\n  \"chec\\x6bs\": write\nname: ci-build\n"],
    ["a workflow in a subdirectory", ".github/workflows/sub/x.yml", "on: push\n"],
    ["a .yaml workflow", ".github/workflows/x.yaml", "on: push\n"],
    ["a local composite action", ".github/actions/setup/action.yml", "runs:\n  using: composite\n  steps: []\n"],
  ])("%s is refused without the label", (_, f, text) => {
    const r = run(prRepo({ [f]: text }), "--branch", "feat/v60-l1-wp04-x");
    expect(r.status, r.stdout).toBe(1);
    expect(r.stdout).toMatch(/workflow-sensitive change needs/);
  });
  it("a mode change of a workflow file is refused", () => {
    const dir = prRepo({ "README.md": "y\n" });
    execFileSync("git", ["update-index", "--chmod=+x", ".github/workflows/ci.yml"], { cwd: dir });
    execFileSync("git", ["commit", "-qm", "mode"], { cwd: dir });
    expect(run(dir, "--branch", "feat/v60-l1-wp04-x").status).toBe(1);
  });
  it("changes outside .github/workflows and .github/actions still pass", () => {
    expect(run(prRepo({ ".github/CODEOWNERS": "* @x\n", "docs/a.md": "y\n" }), "--branch", "feat/v60-l1-wp04-x").status).toBe(0);
  });
  it("--self-test passes", () => {
    expect(selfTest().failures).toEqual([]);
  });
});

// Security review of #1023 (finding 5): a label applied on one head must not authorize a later push.
// The label counts only when GitHub applied it after the head commit's first check suite (server time).
describe("the label authorizes only the head it was applied on", () => {
  const ev = (at, extra = {}) => ({ event: "labeled", label: { name: LABEL }, created_at: at, actor: { login: "SaulBuilds", type: "User" }, ...extra });
  const suites = (...ats) => ats.map((created_at) => ({ created_at }));
  it("a label applied after the head's first check suite is fresh", () => {
    expect(labelAuthorization([ev("2026-11-29T10:05:00Z")], suites("2026-11-29T10:00:00Z", "2026-11-29T10:01:00Z"))).toEqual({ byBot: false, stale: false });
  });
  it("a label applied before the head was pushed is stale", () => {
    expect(labelAuthorization([ev("2026-11-29T09:00:00Z")], suites("2026-11-29T10:00:00Z")).stale).toBe(true);
    // The earliest suite decides, so a later re-run cannot freshen it.
    expect(labelAuthorization([ev("2026-11-29T10:30:00Z")], suites("2026-11-29T11:00:00Z", "2026-11-29T10:00:00Z")).stale).toBe(false);
    expect(labelAuthorization([ev("2026-11-29T10:30:00Z")], suites("2026-11-29T11:00:00Z")).stale).toBe(true);
  });
  it("only the last labeled event counts, and a bot or app label is refused", () => {
    expect(labelAuthorization([ev("2026-11-29T11:00:00Z"), ev("2026-11-29T09:00:00Z")], suites("2026-11-29T10:00:00Z")).stale).toBe(true);
    expect(labelAuthorization([ev("2026-11-29T11:00:00Z", { actor: { login: "x[bot]", type: "Bot" } })], suites("2026-11-29T10:00:00Z")).byBot).toBe(true);
    expect(labelAuthorization([ev("2026-11-29T11:00:00Z", { performed_via_github_app: { slug: "a" } })], suites("2026-11-29T10:00:00Z")).byBot).toBe(true);
  });
  it("no check suite or no labeled event fails closed", () => {
    expect(() => labelAuthorization([ev("2026-11-29T11:00:00Z")], [])).toThrow(/no check suite/);
    expect(labelAuthorization([], suites("2026-11-29T10:00:00Z")).byBot).toBe(true);
  });
  it("the CLI refuses a stale label (--label-stale), naming the fix", () => {
    const dir = prRepo({ ".github/workflows/lq-chain-touch.yml": "on: push\n" });
    const r = run(dir, "--branch", "feat/v60-lq-wp19-x", "--labels", LABEL, "--label-stale");
    expect(r.status).toBe(1);
    expect(r.stdout).toMatch(/applied after the head commit was pushed/);
  });
});

describe("script injection through PR text", () => {
  it("a hostile branch name is data: nothing executes and no workflow command is printed", () => {
    const dir = prRepo({ ".github/workflows/lq-chain-touch.yml": "on: push\n" });
    const marker = path.join(dir, "pwned");
    const r = run(dir, "--branch", `feat/x$(touch ${marker})\n::error::forged\`touch ${marker}\``);
    expect(r.status).toBe(1);
    expect(fs.existsSync(marker)).toBe(false);
    expect(r.stdout.split("\n").some((l) => l.startsWith("::"))).toBe(false);
  });

  // Every guard workflow passes event values through env; a run: block never holds ${{ }}.
  const guardFiles = fs.readdirSync(WF).filter((f) => /^(lq-.*|merge-gate|lane-guard)\.ya?ml$/.test(f));
  it.each(guardFiles)("%s: no ${{ }} expression inside a step's run: block", (f) => {
    const lines = fs.readFileSync(path.join(WF, f), "utf8").split("\n");
    const bad = [];
    let steps = -1, inRun = -1;
    lines.forEach((l, i) => {
      const ind = l.match(/^\s*/)[0].length;
      if (l.trim() && steps >= 0 && ind <= steps && !/^\s*-/.test(l.slice(steps))) steps = -1;
      if (/^\s*steps:\s*$/.test(l)) { steps = ind; return; }
      if (inRun >= 0 && l.trim() && ind <= inRun) inRun = -1;
      if (inRun >= 0 && l.includes("${{")) bad.push(`${i + 1}: ${l.trim()}`);
      const m = steps >= 0 && /^(\s*)(?:-\s+)?run:\s*(.*)$/.exec(l);
      if (m) { inRun = ind; if (m[2].includes("${{")) bad.push(`${i + 1}: ${l.trim()}`); }
    });
    expect(bad).toEqual([]);
  });
});

describe("lq-workflow-guard.yml: judged from the default branch, never runs the PR head", () => {
  const wf = fs.readFileSync(path.join(WF, "lq-workflow-guard.yml"), "utf8");
  const body = wf.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
  it("runs on pull_request_target and merge_group only, with the read-only token", () => {
    expect(body).toMatch(/^\s{2}pull_request_target:/m);
    expect(body).toMatch(/^\s{2}merge_group:/m);
    expect(body).not.toMatch(/^\s{2}pull_request:/m);
    expect(body).toMatch(/^permissions: \{\}$/m);
    expect(body).not.toMatch(/:\s*write\b|write-all|secrets\./);
    expect(body).toMatch(/name: lq \/ workflow-guard\n/);
  });
  it("checks out the trusted tip, never the PR head, and keeps no credential", () => {
    const ref = /\n\s+ref: (.+)\n/.exec(body)?.[1] ?? "";
    expect(ref).toMatch(/merge_group\.base_sha/);
    expect(ref).toMatch(/repository\.default_branch/);
    expect(ref).not.toMatch(/head|pull_request\.|github\.sha/);
    expect(body).toMatch(/persist-credentials: false/);
    expect(body).not.toMatch(/cache|upload-artifact|download-artifact|npm |npx |setup-node/);
  });
  it("every action is pinned to a full commit sha", () => {
    const uses = [...body.matchAll(/uses:\s*(\S+)/g)].map((m) => m[1]);
    expect(uses.length).toBeGreaterThan(0);
    for (const u of uses) expect(u).toMatch(/@[0-9a-f]{40}$/);
  });
  it("fetches the judged commit by its sha (review: refs/pull/N/head can lag a push), and may read check suites", () => {
    expect(body).toMatch(/"\+\$want:refs\/lq\/judged"/);
    expect(body).not.toMatch(/refs\/pull\//);
    expect(body).toMatch(/^\s+checks: read$/m);
  });
  it("PR text (title, body, head ref) never reaches the workflow at all", () => {
    expect(body).not.toMatch(/pull_request\.(title|body|head\.ref|head\.label)|github\.head_ref|merge_group\.head_ref/);
  });
});
