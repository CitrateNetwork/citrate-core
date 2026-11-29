// @vitest-environment node
//
// merge-gate.yml's `ci` job judges every other check run on the commit. These cases run the
// workflow's own `summary`, `failed` and `pending` lines (read from the file, run by bash and jq as
// on the runner) over check-run lists shaped like the GitHub API's. The case that motivated them:
// on 2026-11-28 the merge-queue commit of #917 carried a `lane-guard resolve` run with conclusion
// success and completed_at set whose status never left "in_progress", and the gate waited on it
// for its full 120 minutes.
import { describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "merge-gate.yml"), "utf8");

/** One line or block of the wait step, verbatim (indentation stripped by bash, not by us). */
function piece(re, what) {
  const m = re.exec(wf);
  if (!m) throw new Error(`merge-gate.yml: no ${what}`);
  return m[0];
}
const SUMMARY = piece(/^ *summary='[\s\S]*?'$/m, "summary filter");
const FAILED = piece(/^ *failed=\$\(jq .*$/m, "failed line");
const PENDING = piece(/^ *pending=\$\(jq .*$/m, "pending line");

/** The gate's verdict on `runs` (the check_runs array): which checks failed, how many wait. */
function judge(runs) {
  const script = `set -euo pipefail\njson=$(cat)\n${SUMMARY}\n${FAILED}\n${PENDING}\nprintf '%s\\n%s\\n' "$failed" "$pending"\n`;
  const out = execFileSync("bash", ["-c", script], { input: JSON.stringify({ check_runs: runs }), encoding: "utf8" });
  const [failed, pending] = out.split("\n");
  return { failed, pending: Number(pending) };
}

const run = (name, status, conclusion, completed_at = conclusion ? "2026-11-28T20:27:12Z" : null) => ({ name, status, conclusion, completed_at });

describe("merge-gate ci: which checks are still pending", () => {
  it("a run with a conclusion is finished even when its status still reads in_progress (#917)", () => {
    // The two attempts of lane-guard resolve on #917's queue commit, as the API returned them.
    const r = judge([
      run("lane-guard resolve", "in_progress", "success", "2026-11-28T20:27:12Z"),
      run("lane-guard resolve", "completed", "success", "2026-11-28T21:22:17Z"),
      run("rust (fmt, clippy, test, audit)", "completed", "success"),
    ]);
    expect(r).toEqual({ failed: "", pending: 0 });
  });

  it("a queued or running run (no conclusion yet) is still waited on", () => {
    expect(judge([run("rust (fmt, clippy, test, audit)", "queued", null), run("node (typecheck, build)", "completed", "success")])).toEqual({ failed: "", pending: 1 });
    expect(judge([run("rust (fmt, clippy, test, audit)", "in_progress", null)])).toEqual({ failed: "", pending: 1 });
  });

  it("a stuck run's failure still fails the gate", () => {
    expect(judge([run("lane-guard", "in_progress", "failure")])).toEqual({ failed: "lane-guard", pending: 0 });
  });

  it("the latest finished run decides; a run cancelled by a duplicate is ignored; all-cancelled fails", () => {
    expect(judge([run("node (typecheck, build)", "completed", "failure", "2026-11-28T20:00:00Z"), run("node (typecheck, build)", "completed", "success", "2026-11-28T21:00:00Z")])).toEqual({ failed: "", pending: 0 });
    expect(judge([run("node (typecheck, build)", "completed", "success", "2026-11-28T20:00:00Z"), run("node (typecheck, build)", "completed", "cancelled", "2026-11-28T21:00:00Z")])).toEqual({ failed: "", pending: 0 });
    expect(judge([run("node (typecheck, build)", "completed", "cancelled")])).toEqual({ failed: "node (typecheck, build)", pending: 0 });
  });

  it("a rerun still in progress keeps the check pending, whatever the earlier attempt said", () => {
    expect(judge([run("lane-guard", "completed", "failure", "2026-11-28T20:00:00Z"), run("lane-guard", "in_progress", null)])).toEqual({ failed: "", pending: 1 });
  });

  it("the gate's own checks are never judged", () => {
    expect(judge([run("ci", "in_progress", null), run("secret-scan", "in_progress", null)])).toEqual({ failed: "", pending: 0 });
  });
});
