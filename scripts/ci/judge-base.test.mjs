// @vitest-environment node
// created: 2026-11-30 | branch: feat/v60-l0-wp16-unfinished-registry
// author: Larry Klosowski (L0 lane; Claude Opus 5.5)
// status: active
//
// Lead (URGENT, 2026-11-30): the diff-based lints (copy lint, unfinished registry) judged a pushed
// branch against its OLD remote head, so a push that merges main read main's own em-dashes as the
// branch's and the local pre-push gate refused every such push. scripts/ci/judge-base.sh names the
// commit a diff-based lint judges against: a push to any branch but main is judged against its
// merge base with origin/main (only lines the branch itself adds), a pull_request against the merge
// commit's first parent, a merge group against its base, a push to main against event.before.
import { afterEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const dirs = [];
afterEach(() => { for (const d of dirs.splice(0)) fs.rmSync(d, { recursive: true, force: true }); });
const sh = (cwd, cmd, args, env = {}) => spawnSync(cmd, args, { cwd, encoding: "utf8", env: { ...process.env, ...env } });
const git = (cwd, ...a) => {
  const r = sh(cwd, "git", ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...a]);
  if (r.status !== 0) throw new Error(`git ${a.join(" ")}: ${r.stderr}`);
  return r.stdout.trim();
};
const EM = "—";

/** origin (bare) with main; a clone with branch feat forked from main, pushed; then main gains an
 *  em-dash in shipped copy; the branch merges main and adds a clean line of its own. */
function scenario() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "judge-base-"));
  dirs.push(root);
  const origin = path.join(root, "origin.git");
  const w = path.join(root, "w");
  git(root, "init", "-q", "--bare", "-b", "main", origin);
  git(root, "clone", "-q", origin, w);
  fs.mkdirSync(path.join(w, "src"), { recursive: true });
  fs.mkdirSync(path.join(w, "release"), { recursive: true });
  fs.writeFileSync(path.join(w, "release/flags.json"), JSON.stringify({ version: 1, flags: [{ id: "PQC_CLAIMS_ALLOWED", lane: "L9", where: "release/flags.json", default: false, signoff: "required" }] }));
  fs.writeFileSync(path.join(w, "src/keep.ts"), "export const k = 1;\n");
  git(w, "checkout", "-q", "-b", "main");
  git(w, "add", "-A");
  git(w, "commit", "-q", "-m", "base");
  git(w, "push", "-q", "origin", "main");
  git(w, "checkout", "-q", "-b", "feat");
  fs.writeFileSync(path.join(w, "src/feat.ts"), 'export const f = "a feature";\n');
  git(w, "add", "-A");
  git(w, "commit", "-q", "-m", "feat 1");
  git(w, "push", "-q", "origin", "feat");
  const oldHead = git(w, "rev-parse", "HEAD");
  git(w, "checkout", "-q", "main");
  fs.writeFileSync(path.join(w, "src/chip.tsx"), `export const C = () => <p>{"height " + "${EM}"}</p>;\n`);
  git(w, "add", "-A");
  git(w, "commit", "-q", "-m", "main adds an em-dash");
  git(w, "push", "-q", "origin", "main");
  git(w, "checkout", "-q", "feat");
  git(w, "merge", "-q", "--no-edit", "main");
  fs.writeFileSync(path.join(w, "src/feat2.ts"), 'export const g = "another feature";\n');
  git(w, "add", "-A");
  git(w, "commit", "-q", "-m", "feat 2 after the merge");
  return { w, oldHead, mainTip: git(w, "rev-parse", "origin/main") };
}
const judge = (w, ...a) => sh(w, "bash", [path.join(repo, "scripts/ci/judge-base.sh"), ...a]);
const lint = (w, base) => sh(w, "bash", [path.join(repo, "scripts/cx-copy-lint.sh"), "--root", w, "--base", base]);

describe("judge-base.sh: the base a diff-based lint judges against", () => {
  it("RED before the fix: judged against the old head, a branch that merged main fails on main's em-dash", () => {
    const { w, oldHead } = scenario();
    expect(lint(w, oldHead).status).toBe(1);
  });

  it("a push to a branch (not main) is judged against its merge base with origin/main, and passes", () => {
    const { w, oldHead, mainTip } = scenario();
    const r = judge(w, "push", oldHead, "refs/heads/feat");
    expect(r.status, r.stderr).toBe(0);
    expect(r.stdout.trim()).toBe(mainTip);
    expect(lint(w, r.stdout.trim()).status).toBe(0);
  });

  it("a branch's own new em-dash still fails against that base", () => {
    const { w, oldHead } = scenario();
    fs.writeFileSync(path.join(w, "src/feat3.tsx"), `export const D = () => <p>{"x ${EM} y"}</p>;\n`);
    git(w, "add", "-A");
    git(w, "commit", "-q", "-m", "feat adds one");
    const base = judge(w, "push", oldHead, "refs/heads/feat").stdout.trim();
    expect(lint(w, base).status).toBe(1);
  });

  it("pull_request: the merge commit's first parent; merge_group and a push to main: the event base", () => {
    const { w, oldHead } = scenario();
    expect(judge(w, "pull_request", "ignored", "refs/pull/1/merge").stdout.trim()).toBe(git(w, "rev-parse", "HEAD^1"));
    expect(judge(w, "merge_group", oldHead, "refs/heads/gh-readonly-queue/main/pr-1-x").stdout.trim()).toBe(oldHead);
    expect(judge(w, "push", oldHead, "refs/heads/main").stdout.trim()).toBe(oldHead);
    // A new branch (event.before all zeros) is judged against the merge base too, never skipped.
    expect(judge(w, "push", "0".repeat(40), "refs/heads/feat").stdout.trim()).toBe(git(w, "merge-base", "HEAD", "origin/main"));
  });

  it("ci.yml's copy lint and unfinished registry steps take their base from judge-base.sh", () => {
    const ci = fs.readFileSync(path.join(repo, ".github/workflows/ci.yml"), "utf8");
    for (const step of ["copy lint", "unfinished registry"]) {
      const at = ci.indexOf(`- name: ${step}\n`);
      const body = ci.slice(at, ci.indexOf("\n      - name: ", at + 1));
      expect(body, step).toContain('BASE_SHA="$(scripts/ci/judge-base.sh "$EVENT" "$BASE_SHA" "$REF")"');
      expect(body, step).toMatch(/REF: \$\{\{ github\.ref \}\}/);
    }
  });
});
