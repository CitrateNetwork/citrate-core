// created: 2026-11-30 | branch: feat/v60-l0-wp15b-acp-fuzz
// author: Larry Klosowski (L0 lane, seam R2 for L1-WP23; Claude Opus 5.5)
// status: active
//
// L1-WP23 (lanes/L1_AGENT_RUNTIME.md): the ACP host's cargo-fuzz targets (crates/citrate-acp-host/
// fuzz, #1298) run in CI: on a pull request that changes the crate (10 minutes per target) and
// nightly (2 hours per target), on a nightly toolchain pinned by date, with pinned actions, a
// read-only token and no secret. Not a required check until 7 green nights (WP23 acceptance).
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const wf = () => fs.readFileSync(path.join(repo, ".github/workflows/acp-fuzz.yml"), "utf8");

describe("acp-fuzz workflow (L0 seam R2 for L1-WP23)", () => {
  it("runs on PRs that touch the ACP host crate, nightly, and by hand", () => {
    const w = wf();
    expect(w).toMatch(/pull_request:\n {4}paths:\n {6}- "crates\/citrate-acp-host\/\*\*"\n {6}- "\.github\/workflows\/acp-fuzz\.yml"/);
    expect(w).toMatch(/schedule:\n {4}- cron: "[0-9]+ [0-9]+ \* \* \*"/);
    expect(w).toMatch(/workflow_dispatch:/);
  });
  it("fuzzes the three targets over their seed corpus, 600 s on a PR and 7200 s nightly", () => {
    const w = wf();
    expect(w).toMatch(/target: \[permission_request, session_update, jsonrpc_frame\]/);
    expect(w).toContain('fuzz run "$TARGET" "corpus/$TARGET" -- -max_total_time="$SECS" -rss_limit_mb=2048');
    expect(w).toMatch(/SECS=600/);
    expect(w).toMatch(/SECS=7200/);
    expect(w).toContain("cargo-fuzz --version 0.12.0 --locked");
    // cargo-fuzz 0.12.0's locked rustix 0.36.5 does not build on a recent nightly (its rustc_attrs
    // probe), so the tool is built with the pinned stable that ci.yml uses; only the fuzz run is nightly.
    expect(w).toContain('cargo "+$STABLE" install cargo-fuzz --version 0.12.0 --locked');
    expect(w).toMatch(/STABLE: "1\.[0-9]+\.[0-9]+"/);
    expect(w).not.toMatch(/cargo "\+\$NIGHTLY" install/);
    // review R2 (#1349): the stable is installed last, so it is the job's default toolchain and
    // only an explicit cargo "+$NIGHTLY" reaches the nightly.
    const inputs = [...w.matchAll(/^\s*toolchain: (.+)$/gm)].map((m) => m[1]);
    expect(inputs[0]).toBe("${{ env.NIGHTLY }}");
    expect(inputs.at(-1)).toMatch(/^"1\.[0-9]+\.[0-9]+"/);
    // review nb (#1349): the fuzz build uses exactly the committed fuzz Cargo.lock
    expect(w.indexOf('fetch --locked')).toBeGreaterThan(0);
    expect(w.indexOf('fetch --locked')).toBeLessThan(w.indexOf('fuzz run "$TARGET"'));
  });
  it("pins the nightly by date and every action by full sha; read-only token; no secret", () => {
    const w = wf();
    expect(w).toMatch(/NIGHTLY: nightly-20[0-9]{2}-[0-9]{2}-[0-9]{2}/);
    for (const m of w.matchAll(/uses: ([^\s]+)/g)) expect(m[1], m[1]).toMatch(/@[0-9a-f]{40}$/);
    expect(w).toMatch(/permissions:\n {2}contents: read\n/);
    expect(w).not.toMatch(/secrets\./);
    expect(w).toMatch(/if: failure\(\)/);
  });
});
