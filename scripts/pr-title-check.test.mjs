// created: 2026-11-30 | branch: feat/v60-l0-wp14-pr-title-warning
// author: Larry Klosowski (L0 lane, L0-WP14; Claude Opus 5.5)
// status: active
//
// L0-WP14 (lanes/L0_INTEGRATION_SEAMS.md): a lane PR's title carries its WP id, AR-L<N>-WPNN, with
// the lane of its branch (the board item key). Lead ruling 2026-11-30: a WARNING (annotation, the
// check stays green) until the open feat/v60-* titles are fixed; then --enforce.
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { titleVerdict } from "./pr-title-check.mjs";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const cli = (env, args = []) =>
  spawnSync(process.execPath, [path.join(repo, "scripts/pr-title-check.mjs"), ...args], { env: { PATH: process.env.PATH, ...env }, encoding: "utf8" });

describe("L0-WP14 PR title", () => {
  it("pr_title_must_carry_wp_id", () => {
    expect(titleVerdict({ branch: "feat/v60-l6-wp10-mcp-install", title: "AR-L6-WP10: install a remote MCP server" })).toMatchObject({ applies: true, ok: true });
    const v = titleVerdict({ branch: "feat/v60-l6-wp10-mcp-install", title: "L6-WP10: install a remote MCP server" });
    expect(v).toMatchObject({ applies: true, ok: false });
    expect(v.why).toMatch(/AR-L6-WPNN/);
    expect(titleVerdict({ branch: "feat/v60-l2-wp14-tools", title: "feat(l2): contract_compile as an agent tool" }).ok).toBe(false);
    expect(titleVerdict({ branch: "feat/v60-lq-wp17b-cargo-overrides", title: "AR-LQ-WP17b: static ratchets" }).ok).toBe(true);
  });

  it("branch_and_title_lane_must_agree", () => {
    const v = titleVerdict({ branch: "feat/v60-l0-wp21b-lq-wp15-branch-build", title: "AR-LQ-WP15 (1/2): packaged acceptance" });
    expect(v).toMatchObject({ applies: true, ok: false });
    expect(v.why).toMatch(/lane L0/);
    // An L0 seam carrying another lane's work names its own L0 WP first, then the lane's.
    expect(titleVerdict({ branch: "feat/v60-l0-wp10j-cluster-daemon-pin", title: "AR-L0-WP10j: L7-WP22 cluster-daemon pin" }).ok).toBe(true);
  });

  it("other branches are not judged (no lane, chain, dependabot)", () => {
    for (const branch of ["fix/691-steer", "feat/v60-chain-x", "dependabot/npm/x", "test/l0-wp18-win-smoke"]) {
      expect(titleVerdict({ branch, title: "anything" }).applies).toBe(false);
    }
  });

  it("warning mode: a bad title is an annotation and exit 0; --enforce exits 1; title and branch only from env", () => {
    const bad = { PR_BRANCH: "feat/v60-l6-wp10-mcp-install", PR_TITLE: "L6-WP10: install $(touch /tmp/x) `id`" };
    const w = cli(bad);
    expect(w.status).toBe(0);
    expect(w.stdout).toMatch(/^::warning title=pr-title::/m);
    expect(cli(bad, ["--enforce"]).status).toBe(1);
    expect(cli({ PR_BRANCH: "feat/v60-l6-wp10-mcp-install", PR_TITLE: "AR-L6-WP10: install" }).stdout).toMatch(/pr-title: ok/);
    // A workflow command smuggled in the title is not echoed raw (no '::' line injection).
    expect(cli({ PR_BRANCH: "feat/v60-l6-wp10-x", PR_TITLE: "x\n::error::forged" }).stdout).not.toMatch(/^::error::forged/m);
  });

  it("the workflow passes the title through env, runs the base's script, and only warns", () => {
    const wf = fs.readFileSync(path.join(repo, ".github/workflows/pr-title.yml"), "utf8");
    expect(wf).toMatch(/types: \[opened, edited, reopened, synchronize\]/);
    expect(wf).toMatch(/PR_TITLE: \$\{\{ github\.event\.pull_request\.title \}\}/);
    expect(wf).toMatch(/ref: \$\{\{ github\.event\.pull_request\.base\.sha \}\}/);
    // No expression inside a run: block (attacker text never becomes shell).
    for (const run of wf.split(/\n\s+run: /).slice(1)) expect(run.split(/\n\s{6}- /)[0]).not.toMatch(/\$\{\{/);
    expect(wf.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n")).not.toMatch(/--enforce/);
    expect(wf).toMatch(/permissions:\n {2}contents: read\n/);
  });
});
