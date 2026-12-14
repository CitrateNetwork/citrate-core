// @vitest-environment node
//
// LQ-WP16 (0.6.0): performance budgets (release/perf-budgets.json) and their checker
// (scripts/ci/lq/perf-budget.mjs). A budget is the 0.5.9 median on the same GitHub-hosted runner
// type times a factor; nothing is guessed: an unmeasured baseline is reported, and fails --strict.
// RED cases from the lane spec: "fails over limit", "refuses fewer than 3 runs", and the Gherkin
// "an RC's idle total RSS at 1.3x the 0.5.9 median fails and names the process that grew".
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as P from "./perf-budget.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..", "..", "..");
const CLI = path.join(here, "perf-budget.mjs");

let runNo = 0; // each fixture run gets its own link (runs must be distinct)
const run = (o = {}) => ({
  version: "0.6.0-rc.1", runner: "ubuntu-24.04-arm", url: `https://example.invalid/run/${++runNo}`,
  launch_to_sidecars_s: 20, first_token_ms_t0: 900, idle_rss_mb_app: 300,
  rss_mb_by_process: { "citrate-core": 300, citrate: 400, ipfs: 100, "mem-mcp": 50 }, ...o,
});
const measured = (b = {}) => ({
  runner: "ubuntu-24.04-arm", median: 20, version: "0.5.9", runs: ["https://example.invalid/run/a", "https://example.invalid/run/b", "https://example.invalid/run/c"], ...b,
});
const budgets = (over = {}) => ({
  version: 1,
  budgets: {
    launch_to_sidecars_s: { factor: 1.25, baseline: measured({ median: 20 }) },
    first_token_ms_t0: { factor: 1.2, baseline: measured({ median: 900 }) },
    idle_rss_mb_app: { factor: 1.2, baseline: measured({ median: 300 }) },
    idle_rss_mb_total: { factor: 1.2, baseline: measured({ median: 850, by_process: { "citrate-core": 300, citrate: 400, ipfs: 100, "mem-mcp": 50 } }) },
    ...over,
  },
});

describe("median and measures", () => {
  it("takes the median of an odd and an even count", () => {
    expect(P.median([3, 1, 2])).toBe(2);
    expect(P.median([4, 1, 3, 2])).toBe(2.5);
  });
  it("derives idle_rss_mb_total from the per-process RSS of a run", () => {
    expect(P.measureOf(run(), "idle_rss_mb_total")).toBe(850);
    expect(P.measureOf(run(), "launch_to_sidecars_s")).toBe(20);
  });
});

describe("check", () => {
  it("refuses fewer than 3 runs", () => {
    const r = P.check(budgets(), [run(), run()]);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/at least 3 runs/);
  });

  it("refuses runs from another runner type than the baseline's (the budget is relative)", () => {
    const r = P.check(budgets(), [run(), run(), run({ runner: "macos-15" })]);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/runner/);
  });

  it("passes within every limit and reports median, limit and use", () => {
    const r = P.check(budgets(), [run(), run({ launch_to_sidecars_s: 22 }), run({ launch_to_sidecars_s: 24 })]);
    expect(r.ok).toBe(true);
    const row = r.rows.find((x) => x.id === "launch_to_sidecars_s");
    expect(row).toMatchObject({ status: "ok", median: 22, limit: 25 });
  });

  it("fails over limit", () => {
    const r = P.check(budgets(), [run({ first_token_ms_t0: 1200 }), run({ first_token_ms_t0: 1100 }), run({ first_token_ms_t0: 1090 })]);
    expect(r.ok).toBe(false);
    expect(r.rows.find((x) => x.id === "first_token_ms_t0")).toMatchObject({ status: "over", median: 1100, limit: 1080 });
  });

  it("an RC's idle total RSS at 1.3x the 0.5.9 median fails and names the process that grew", () => {
    // 850 * 1.3 = 1105: citrate grew 400 -> 655 MB, the others stayed put.
    const grown = () => run({ rss_mb_by_process: { "citrate-core": 300, citrate: 655, ipfs: 100, "mem-mcp": 50 } });
    const r = P.check(budgets(), [grown(), grown(), grown()]);
    const row = r.rows.find((x) => x.id === "idle_rss_mb_total");
    expect(row.status).toBe("over");
    expect(row.median).toBe(1105);
    expect(row.grew).toEqual({ process: "citrate", from: 400, to: 655 });
    expect(P.renderText(r)).toMatch(/idle_rss_mb_total .*OVER.*citrate 400 -> 655 MB/);
  });

  it("reports an unmeasured baseline and fails it only under --strict (nothing is guessed)", () => {
    const b = budgets({ first_token_ms_t0: { factor: 1.2, baseline: null } });
    const r = P.check(b, [run(), run(), run()]);
    expect(r.ok).toBe(true);
    expect(r.rows.find((x) => x.id === "first_token_ms_t0").status).toBe("unmeasured");
    expect(P.check(b, [run(), run(), run()], { strict: true }).ok).toBe(false);
  });

  it("fails a run that lacks a measure its budget needs", () => {
    const r = P.check(budgets(), [run(), run(), run({ first_token_ms_t0: undefined })]);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/first_token_ms_t0/);
  });
});

describe("baseline", () => {
  it("computes the medians of at least 3 runs, with per-process RSS and the run links", () => {
    const b = P.baseline([run({ launch_to_sidecars_s: 18 }), run(), run({ launch_to_sidecars_s: 30 })]);
    expect(b.launch_to_sidecars_s).toMatchObject({ runner: "ubuntu-24.04-arm", median: 20 });
    expect(b.launch_to_sidecars_s.runs).toHaveLength(3);
    expect(b.idle_rss_mb_total.by_process.citrate).toBe(400);
    expect(() => P.baseline([run(), run()])).toThrow(/at least 3 runs/);
  });
});

describe("distinct runs and one version (R2 review @d5ca92f7)", () => {
  const u = (i) => `https://github.com/CitrateNetwork/citrate-core/actions/runs/${i}`;
  it("baseline refuses three copies of one run, and runs with no link", () => {
    expect(() => P.baseline([run({ url: u(1) }), run({ url: u(1) }), run({ url: u(1) })])).toThrow(/distinct/);
    expect(() => P.baseline([run({ url: "" }), run({ url: u(2) }), run({ url: u(3) })])).toThrow(/distinct/);
    expect(() => P.baseline([run({ url: u(1) }), run({ url: u(2) }), run({ url: u(3) })])).not.toThrow();
  });
  it("check refuses the same run object three times", () => {
    const r1 = run({ url: u(1) });
    const r = P.check(budgets(), [r1, r1, r1]);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/distinct/);
  });
  it("validateBudgets refuses repeated or empty run links", () => {
    expect(() => P.validateBudgets(budgets({ launch_to_sidecars_s: { factor: 1.25, baseline: measured({ runs: [u(1), u(1), u(1)] }) } }))).toThrow(/distinct/);
    expect(() => P.validateBudgets(budgets({ launch_to_sidecars_s: { factor: 1.25, baseline: measured({ runs: ["", "", ""] }) } }))).toThrow(/distinct/);
  });
  it("baseline refuses runs of mixed versions, and records the one version", () => {
    const mixed = [run({ url: u(1), version: "0.6.0" }), run({ url: u(2), version: "0.5.9" }), run({ url: u(3), version: "0.5.9" })];
    expect(() => P.baseline(mixed)).toThrow(/version/);
    expect(() => P.baseline([...mixed].reverse())).toThrow(/version/);
    const b = P.baseline([1, 2, 3].map((i) => run({ url: u(i), version: "0.5.9" })));
    expect(b.launch_to_sidecars_s.version).toBe("0.5.9");
  });
  it("baseline with expectVersion refuses runs of another version (a 0.6.0 run is never the 0.5.9 baseline)", () => {
    const six = [1, 2, 3].map((i) => run({ url: u(i), version: "0.6.0" }));
    expect(() => P.baseline(six, { expectVersion: "0.5.9" })).toThrow(/0\.5\.9/);
    expect(() => P.baseline(six.map((r) => ({ ...r, version: "0.5.9" })), { expectVersion: "0.5.9" })).not.toThrow();
  });
  it("validateBudgets requires a non-empty baseline version", () => {
    expect(() => P.validateBudgets(budgets({ launch_to_sidecars_s: { factor: 1.25, baseline: measured({ version: "" }) } }))).toThrow(/version/);
    const { version, ...noVersion } = measured();
    expect(() => P.validateBudgets(budgets({ launch_to_sidecars_s: { factor: 1.25, baseline: noVersion } }))).toThrow(/version/);
  });
  it("baseline names a measure it leaves out, and the run that lacks it", () => {
    const warnings = [];
    const b = P.baseline([run({ url: u(1) }), run({ url: u(2), first_token_ms_t0: undefined }), run({ url: u(3) })], { warn: (m) => warnings.push(m) });
    expect(b.first_token_ms_t0).toBeUndefined();
    expect(warnings.join()).toMatch(/first_token_ms_t0.*runs\/2/);
  });
  it("renders a measured limit of 0 as a limit, not as 'no baseline'", () => {
    const text = P.renderText({ ok: false, errors: [], rows: [{ id: "idle_rss_mb_app", status: "over", median: 1, limit: 0, baseline: 0, factor: 1.2 }] });
    expect(text).not.toMatch(/no 0\.5\.9 baseline/);
    expect(text).toMatch(/limit 0/);
  });
});

describe("validate", () => {
  it("refuses a factor below 1, a baseline with fewer than 3 run links, or an unknown measure", () => {
    expect(() => P.validateBudgets(budgets({ launch_to_sidecars_s: { factor: 0.9, baseline: null } }))).toThrow(/factor/);
    expect(() => P.validateBudgets(budgets({ launch_to_sidecars_s: { factor: 1.25, baseline: measured({ runs: ["x"] }) } }))).toThrow(/3 run/);
    expect(() => P.validateBudgets(budgets({ boot_time: { factor: 1.2, baseline: null } }))).toThrow(/unknown measure/);
  });
});

describe("committed release/perf-budgets.json", () => {
  const file = path.join(repo, "release", "perf-budgets.json");
  it("is valid, names the four budgets of the lane spec with their factors", () => {
    const b = P.validateBudgets(JSON.parse(fs.readFileSync(file, "utf8")));
    expect(Object.keys(b.budgets).sort()).toEqual(["first_token_ms_t0", "idle_rss_mb_app", "idle_rss_mb_total", "launch_to_sidecars_s"]);
    expect(b.budgets.launch_to_sidecars_s.factor).toBe(1.25);
    for (const id of ["first_token_ms_t0", "idle_rss_mb_app", "idle_rss_mb_total"]) expect(b.budgets[id].factor).toBe(1.2);
  });
  it("carries no invented baseline: each is null or a median of at least 3 linked runs", () => {
    const b = P.validateBudgets(JSON.parse(fs.readFileSync(file, "utf8")));
    for (const [id, x] of Object.entries(b.budgets)) {
      if (x.baseline === null) continue;
      expect(x.baseline.runs.length, id).toBeGreaterThanOrEqual(3);
      for (const u of x.baseline.runs) expect(u, id).toMatch(/^https:\/\/github\.com\/CitrateNetwork\/citrate-core\/actions\/runs\/\d+/);
      expect(new Set(x.baseline.runs).size, `${id}: run links must be distinct`).toBe(x.baseline.runs.length);
      expect(x.baseline.version, id).toBe("0.5.9");
    }
  });
});

describe("CLI", () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "lq-perf-"));
  const write = (name, obj) => { const p = path.join(tmp, name); fs.writeFileSync(p, JSON.stringify(obj)); return p; };
  it("exit 0 within budget, 1 over budget, 2 on usage errors or fewer than 3 runs", () => {
    const b = write("b.json", budgets());
    const ok = [1, 2, 3].map((i) => write(`ok${i}.json`, run()));
    const over = [1, 2, 3].map((i) => write(`over${i}.json`, run({ idle_rss_mb_app: 400 })));
    expect(spawnSync(process.execPath, [CLI, "check", "--budgets", b, ...ok]).status).toBe(0);
    const r = spawnSync(process.execPath, [CLI, "check", "--budgets", b, ...over], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout).toMatch(/idle_rss_mb_app .*OVER/);
    expect(spawnSync(process.execPath, [CLI, "check", "--budgets", b, ok[0], ok[1]]).status).toBe(2);
    expect(spawnSync(process.execPath, [CLI, "nope"]).status).toBe(2);
    expect(spawnSync(process.execPath, [CLI, "baseline", "--expect-version", "0.5.9", ...ok]).status).toBe(2);
    expect(spawnSync(process.execPath, [CLI, "baseline", "--expect-version", "0.6.0-rc.1", ...ok]).status).toBe(0);
  });
});
