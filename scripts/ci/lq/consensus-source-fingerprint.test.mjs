// @vitest-environment node
//
// LQ-WP06: scripts/ci/lq/consensus-source-fingerprint.py. Its --self-test builds a scratch chain
// repo and checks every case (identical trees equal; a class B change moves only node_fp; a class A
// file, glob, mode, toolchain or node-closure Cargo.lock change moves rules_fp; a lock change outside
// the closure, a docs change and a bench-tool change move nothing; a missing rev exits 3; ordering
// and encoding are pinned by a golden pre-image; a linked crate outside A and B is promoted to A). Here: the self-test passes, the usage contract,
// and the committed evidence agrees with itself and with the planset's Gherkin.
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.join(here, "..", "..", "..");
const SCRIPT = path.join(here, "consensus-source-fingerprint.py");
const python = ["python3", "python"].find((p) => spawnSync(p, ["--version"]).status === 0);
const py = (args) => spawnSync(python, ["-I", SCRIPT, ...args], { encoding: "utf8" });
const evidence = (rev12) => JSON.parse(fs.readFileSync(path.join(REPO, "release/evidence/chain", rev12, "source-fingerprint.json"), "utf8"));
const FP = /^0x[0-9a-f]{64}$/;

describe("consensus-source-fingerprint.py", () => {
  it("passes its self-test", () => {
    const r = py(["--self-test"]);
    expect(r.stderr).toBe("");
    expect(r.stdout).toContain("self-test: ok (0 failures)");
    expect(r.status).toBe(0);
  }, 120_000);

  it("exits 2 without --chain and --rev, and for --require without --base", () => {
    expect(py([]).status).toBe(2);
    expect(py(["--chain", REPO, "--rev", "HEAD", "--require", "rules"]).status).toBe(2);
  });

  it("exits 3 (not the usage code 2) for a rev the checkout does not have", () => {
    const r = py(["--chain", REPO, "--rev", "f".repeat(40)]);
    expect(r.status).toBe(3);
    expect(r.stderr).toMatch(/does not have the rev f{40}/);
  });
});

describe("committed source fingerprints (release/evidence/chain/<rev12>/)", () => {
  const base = evidence("68434069de70");
  const main = evidence("72c8e029b958");
  const win = evidence("98c513ec47d8");

  it("names its rev, tree and well-formed fingerprints", () => {
    for (const [rev12, e] of [["68434069de70", base], ["72c8e029b958", main], ["98c513ec47d8", win]]) {
      expect(e.rev.slice(0, 12)).toBe(rev12);
      for (const k of ["rules_fp", "node_fp", "lock_fp"]) expect(e[k]).toMatch(FP);
      expect(e.toolchain).toBe("1.96.0");
      expect(e.$comment).toContain(`--rev ${e.rev}`);
    }
  });

  it("the Windows rev is the same source as main (both trees dd550759)", () => {
    expect(win.tree).toBe(main.tree);
    expect(win.rules_fp).toBe(main.rules_fp);
    expect(win.node_fp).toBe(main.node_fp);
  });

  it("the fd-limit fix is node integrity, not rules: rules_fp equal, node_fp differs, naming the two files", () => {
    for (const e of [main, win]) {
      expect(e.base.rev).toBe(base.rev);
      expect(e.base.rules_fp).toBe(base.rules_fp);
      expect(e.base.node_fp).toBe(base.node_fp);
      expect(e.rules_fp).toBe(base.rules_fp);
      expect(e.base.rules_equal).toBe(true);
      expect(e.base.node_equal).toBe(false);
      expect(e.base.changed.A).toEqual([]);
      expect(e.base.changed.B).toEqual(["core/storage/src/db/rocks_db.rs", "core/storage/src/fd_limit.rs"]);
    }
  });

  it("promotes the linked crates outside A and B (execution's commd verifier, wallet-core's security crate) to rules", () => {
    for (const e of [base, main, win]) expect(e.promoted).toEqual(["core/security/", "crates/citrate-commd-fold/", "crates/citrate-commd-verify/"]);
  });

  // The TOK1B cut's chain rev (db6981ac) has no source fingerprint yet: the tool refuses it (the
  // vendored Plonky3 crates depend on paste), owner exception 2026-12-11.
  // Skipped until the tool can fingerprint the cut rev: https://github.com/CitrateNetwork/citrate-core/issues/1695
  it.skip("the cut's chain rev is the base the evidence compares with (skipped: no source fingerprint for the TOK1B cut rev yet, https://github.com/CitrateNetwork/citrate-core/issues/1695)", () => {
    const cut = JSON.parse(fs.readFileSync(path.join(REPO, "release/network-cut.json"), "utf8"));
    expect(base.rev.startsWith(cut.chainRev)).toBe(true);
  });
});
