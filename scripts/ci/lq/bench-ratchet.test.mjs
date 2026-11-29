// @vitest-environment node
//
// LQ-WP08: the Rule 6 benchmark ratchet. bench-ratchet.py --self-test covers the planset's RED
// cases (parses the citrate-bench summary, median of 3, fails at -5.1%, passes at -4.9%, latency
// +10.1% fails, nonce mismatch fails, refuses fewer than 3 runs per arm) and the record/check round
// trip. This file is also the CI check of the committed records: every
// release/evidence/chain/<rev12>/bench.json must recompute (medians, verdict, bench.md byte for
// byte) and pass its thresholds.
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.join(here, "..", "..", "..");
const EVIDENCE = path.join(REPO, "release", "evidence", "chain");
const python = ["python3", "python"].find((p) => spawnSync(p, ["--version"]).status === 0);
const ratchet = (args) => spawnSync(python, ["-I", path.join(here, "bench-ratchet.py"), ...args], { encoding: "utf8" });
const records = fs.existsSync(EVIDENCE)
  ? fs.readdirSync(EVIDENCE).filter((d) => fs.existsSync(path.join(EVIDENCE, d, "bench.json"))).map((d) => path.join(EVIDENCE, d))
  : [];

describe("bench-ratchet.py", () => {
  it("passes its self-test", () => {
    const r = ratchet(["--self-test"]);
    expect(r.stderr).toBe("");
    expect(r.stdout).toContain("self-test: ok (0 failures)");
    expect(r.status).toBe(0);
  });

  it("exits 2 with no command", () => {
    expect(ratchet([]).status).toBe(2);
  });

  it("the operator scripts parse, and bench-host.sh refuses without --chain/--base or with fewer than 3 rounds", () => {
    for (const s of ["bench-host.sh", "bench-host-run.sh"]) expect(spawnSync("bash", ["-n", path.join(here, s)]).status).toBe(0);
    expect(spawnSync("bash", [path.join(here, "bench-host.sh")]).status).toBe(2);
    const r = spawnSync("bash", [path.join(here, "bench-host.sh"), "--chain", REPO, "--base", "HEAD", "--rounds", "2"], { encoding: "utf8" });
    expect(r.status).toBe(2);
    expect(r.stderr).toContain("--rounds must be >= 3");
  });
});

describe("committed Rule 6 records (release/evidence/chain/<rev12>/bench.json)", () => {
  it("there is at least one record", () => {
    expect(records.length).toBeGreaterThan(0);
  });

  // Independent review (P1): a bench.md with frontmatter alone was accepted as Rule 6 evidence. Every
  // evidence dir with a bench.md has the bench.json it renders, with the raw runs check re-parses.
  it("every bench.md is the rendering of a bench.json with its raw runs", () => {
    const mds = fs.readdirSync(EVIDENCE).filter((d) => fs.existsSync(path.join(EVIDENCE, d, "bench.md")));
    expect(mds.length).toBeGreaterThan(0);
    for (const d of mds) {
      expect(fs.existsSync(path.join(EVIDENCE, d, "bench.json")), d).toBe(true);
      expect(fs.existsSync(path.join(EVIDENCE, d, "runs")), d).toBe(true);
    }
  });

  // Review round 1 of #992 (P1): one raw run (or one bench-host.sh session) can back only one record.
  it("all records checked together: no raw run file or session is in two records", () => {
    const r = ratchet(["check", ...records]);
    expect(r.stderr).toBe("");
    expect(r.status).toBe(0);
  });

  for (const d of records) {
    it(`${path.basename(d)}: recomputes, renders bench.md byte for byte and passes`, () => {
      const r = ratchet(["check", d]);
      expect(r.stderr).toBe("");
      expect(r.status).toBe(0);
    });
  }
});
