// @vitest-environment node
//
// merge-gate.yml's `ci` job judges every other check run on the commit. These cases run the
// workflow's own `summary`, `failed` and `pending` lines (read from the file, run by bash and jq as
// on the runner) over check-run lists shaped like the GitHub API's. The case that motivated them:
// on 2026-11-28 the merge-queue commit of #917 carried a `lane-guard resolve` run with conclusion
// success and completed_at set whose status never left "in_progress", and the gate waited on it
// for its full 120 minutes. And on 2026-11-29 a label on #1029 restarted lq-regression: the
// cancelled first run was the only `lq / regression-suite` run while the replacement's cargo and
// vitest jobs ran (a `needs:` job registers its check run late), and the gate failed at once.
import { describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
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
const CANCELLED = piece(/^ *cancelled=\$\(jq .*$/m, "cancelled line");
/** The wait step's whole run block, as the runner executes it. */
const STEP = (() => {
  const lines = wf.split("\n");
  const at = lines.findIndex((l) => l.includes("name: Wait for every other check on this commit"));
  const start = lines.findIndex((l, i) => i > at && /^\s+run: \|$/.test(l)) + 1;
  const body = [];
  for (let j = start; j < lines.length && (!lines[j].trim() || lines[j].startsWith("          ")); j++) body.push(lines[j].slice(10));
  return body.join("\n");
})();

/** One poll's reading of `runs` (the check_runs array): which checks failed, how many wait, and
 * which have only cancelled runs. */
function judge(runs) {
  const script = `set -euo pipefail\njson=$(cat)\n${SUMMARY}\n${FAILED}\n${CANCELLED}\n${PENDING}\nprintf '%s\\n%s\\n%s\\n' "$failed" "$pending" "$cancelled"\n`;
  const out = execFileSync("bash", ["-c", script], { input: JSON.stringify({ check_runs: runs }), encoding: "utf8" });
  const [failed, pending, cancelled] = out.split("\n");
  return { failed, pending: Number(pending), cancelled };
}

/** Runs the whole wait step over successive polls (`polls[i]` is what the API returns on poll i;
 * the last one repeats), with `gh` and `sleep` stubbed. Returns the exit code, output and polls made. */
function gate(polls) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "merge-gate-"));
  try {
    polls.forEach((runs, i) => fs.writeFileSync(path.join(dir, `${i}.jsonl`), runs.map((r) => JSON.stringify(r)).join("\n") + "\n"));
    const stubs = [
      `sleep() { :; }`,
      `gh() { local n; n=$(cat "$POLLS/n" 2>/dev/null || echo 0); echo $((n + 1)) > "$POLLS/n"; [ "$n" -lt ${polls.length} ] || n=${polls.length - 1}; cat "$POLLS/$n.jsonl"; }`,
    ].join("\n");
    const env = { PATH: process.env.PATH, POLLS: dir, GH_TOKEN: "x", REPO: "o/r", EVENT: "pull_request", SHA: "e78e677f" };
    let code = 0;
    let out;
    try {
      out = execFileSync("bash", ["-c", `${stubs}\n${STEP}`], { env, encoding: "utf8", stdio: "pipe" });
    } catch (e) {
      code = e.status;
      out = `${e.stdout}${e.stderr}`;
    }
    return { code, out, polls: Number(fs.readFileSync(path.join(dir, "n"), "utf8")) };
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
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
    expect(r).toEqual({ failed: "", pending: 0, cancelled: "" });
  });

  it("a queued or running run (no conclusion yet) is still waited on", () => {
    expect(judge([run("rust (fmt, clippy, test, audit)", "queued", null), run("node (typecheck, build)", "completed", "success")])).toEqual({ failed: "", pending: 1, cancelled: "" });
    expect(judge([run("rust (fmt, clippy, test, audit)", "in_progress", null)])).toEqual({ failed: "", pending: 1, cancelled: "" });
  });

  it("a stuck run's failure still fails the gate", () => {
    expect(judge([run("lane-guard", "in_progress", "failure")])).toEqual({ failed: "lane-guard", pending: 0, cancelled: "" });
  });

  it("the latest finished run decides; a run cancelled by a duplicate is ignored; all-cancelled fails", () => {
    expect(judge([run("node (typecheck, build)", "completed", "failure", "2026-11-28T20:00:00Z"), run("node (typecheck, build)", "completed", "success", "2026-11-28T21:00:00Z")])).toEqual({ failed: "", pending: 0, cancelled: "" });
    expect(judge([run("node (typecheck, build)", "completed", "success", "2026-11-28T20:00:00Z"), run("node (typecheck, build)", "completed", "cancelled", "2026-11-28T21:00:00Z")])).toEqual({ failed: "", pending: 0, cancelled: "" });
    // One poll holds an all-cancelled check back (a replacement may still register)...
    expect(judge([run("node (typecheck, build)", "completed", "cancelled")])).toEqual({ failed: "", pending: 0, cancelled: "node (typecheck, build)" });
    // ...and the gate fails on it once nothing else is pending.
    const g = gate([[run("node (typecheck, build)", "completed", "cancelled")]]);
    expect(g.code).toBe(1);
    expect(g.out).toContain("every run of these checks on e78e677f was cancelled: node (typecheck, build)");
  });

  it("a rerun still in progress keeps the check pending, whatever the earlier attempt said", () => {
    expect(judge([run("lane-guard", "completed", "failure", "2026-11-28T20:00:00Z"), run("lane-guard", "in_progress", null)])).toEqual({ failed: "", pending: 1, cancelled: "" });
  });

  it("the gate's own checks are never judged", () => {
    expect(judge([run("ci", "in_progress", null), run("secret-scan", "in_progress", null)])).toEqual({ failed: "", pending: 0, cancelled: "" });
  });
});

describe("merge-gate ci: the whole wait step over successive polls", () => {
  const cancelledAt = "2026-11-29T11:56:24Z";
  const suite = (conclusion, at) => run("lq / regression-suite", "completed", conclusion, at);
  const cargo = (conclusion) => run("lq / regression-suite (cargo)", conclusion ? "completed" : "in_progress", conclusion, conclusion ? "2026-11-29T12:20:00Z" : null);
  const rust = run("rust (fmt, clippy, test, audit)", "completed", "success");

  it("waits for the replacement of a superseded run whose needs-job registers late (#1029)", () => {
    // Poll 0: a label restarted lq-regression; the first run's checks are cancelled and the
    // replacement's cargo job runs (its `lq / regression-suite` job does not exist yet).
    const g = gate([
      [rust, suite("cancelled", cancelledAt), run("lq / regression-suite (cargo)", "completed", "cancelled", cancelledAt), cargo(null)],
      [rust, suite("cancelled", cancelledAt), cargo("success")],
      [rust, suite("cancelled", cancelledAt), cargo("success"), suite("success", "2026-11-29T12:21:00Z")],
    ]);
    expect(g.out).toContain("All other checks on e78e677f completed without failure.");
    expect(g.code).toBe(0);
  });

  it("the replacement's own failure still fails the gate", () => {
    const g = gate([
      [rust, suite("cancelled", cancelledAt), cargo(null)],
      [rust, suite("cancelled", cancelledAt), cargo("failure"), suite("failure", "2026-11-29T12:21:00Z")],
    ]);
    expect(g.code).toBe(1);
    expect(g.out).toContain("failing checks on e78e677f: lq / regression-suite, lq / regression-suite (cargo)");
  });

  it("a check whose every run was cancelled fails once nothing else is pending", () => {
    const g = gate([[rust, suite("cancelled", cancelledAt)]]);
    expect(g.code).toBe(1);
    expect(g.out).toContain("every run of these checks on e78e677f was cancelled: lq / regression-suite");
    // Judged after the two quiet polls, never on the first one.
    expect(g.polls).toBe(2);
  });

  it("an all-cancelled check is not judged while another check runs", () => {
    const g = gate([
      [rust, suite("cancelled", cancelledAt), cargo(null)],
      [rust, suite("cancelled", cancelledAt), cargo(null)],
      [rust, suite("cancelled", cancelledAt), cargo("success")],
    ]);
    expect(g.code).toBe(1);
    expect(g.out).toContain("waiting on 1 check(s)...");
    expect(g.out).toContain("every run of these checks on e78e677f was cancelled: lq / regression-suite");
    expect(g.polls).toBe(4);
  });
});
