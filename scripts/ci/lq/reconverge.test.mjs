// @vitest-environment node
//
// LQ-WP21 (0.6.0): Windows-only rev re-convergence (input to L0's E14.1). 0.6.0 ships one rev of
// each component on every OS: a `source.target_revs` entry left in release/components.json fails
// for 0.6.0, and the node rev's evidence dir must hold the records the lane spec's Gherkin names.
// RED cases from the lane spec: "target_revs present fails for 0.6.0".
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as R from "./reconverge.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..", "..", "..");
const CLI = path.join(here, "reconverge.mjs");

const BASE = "68434069de707e8454a1313a1f2e20ba449300f5";
const HEAD = "72c8e029b958b284b6300256f4dfb2e06761276e";
const WIN = "x86_64-pc-windows-msvc";

const pins = (over = {}) => ({
  version: 1,
  components: [
    { id: "citrate-node", source: { repo: "CitrateNetwork/citrate-chain", rev: BASE, target_revs: { [WIN]: { rev: "98c513ec47d8055a4a36ae48a507f62f9b736af0", base: BASE, why: "t" } } } },
    { id: "mem-mcp", source: { repo: "CitrateNetwork/citrate-memories", rev: "5aeda31723693edf577f0bad238f691586ccde39", target_revs: { [WIN]: { rev: "451857e035dd624ffe322f71192e96cbe4630e14", why: "t" } } } },
    { id: "kubo", source: { kind: "upstream" } },
  ],
  ...over,
});
const converged = () => {
  const p = pins();
  p.components[0].source = { repo: "CitrateNetwork/citrate-chain", rev: HEAD };
  p.components[1].source = { repo: "CitrateNetwork/citrate-memories", rev: "451857e035dd624ffe322f71192e96cbe4630e14" };
  return p;
};

describe("target revs", () => {
  it("lists every per-target rev with its component, target and base", () => {
    const t = R.targetRevs(pins());
    expect(t).toEqual([
      { id: "citrate-node", target: WIN, rev: "98c513ec47d8055a4a36ae48a507f62f9b736af0", base: BASE, mainRev: BASE },
      { id: "mem-mcp", target: WIN, rev: "451857e035dd624ffe322f71192e96cbe4630e14", base: null, mainRev: "5aeda31723693edf577f0bad238f691586ccde39" },
    ]);
  });

  it("target_revs present fails for 0.6.0", () => {
    const r = R.checkPins(pins(), "0.6.0");
    expect(r.ok).toBe(false);
    expect(r.errors.join("\n")).toMatch(/citrate-node .*x86_64-pc-windows-msvc.*98c513ec47d8/);
    expect(r.errors.join("\n")).toMatch(/mem-mcp/);
  });

  it("fails for a 0.6.0 pre-release too, and for any later version", () => {
    for (const v of ["0.6.0-rc.1", "0.6.1", "0.7.0", "1.0.0"]) expect(R.checkPins(pins(), v).ok, v).toBe(false);
  });

  it("is tracked, not failed, before 0.6.0 (0.5.9 shipped the Windows-only revs)", () => {
    const r = R.checkPins(pins(), "0.5.9");
    expect(r.ok).toBe(true);
    expect(r.tracked).toHaveLength(2);
  });

  it("passes 0.6.0 once every component has one rev", () => {
    expect(R.checkPins(converged(), "0.6.0")).toMatchObject({ ok: true, errors: [], tracked: [] });
  });

  it("refuses a version it cannot read (fail closed)", () => {
    expect(R.checkPins(pins(), "").ok).toBe(false);
    expect(R.checkPins(pins(), "six").ok).toBe(false);
  });
});

// An evidence dir as release/evidence/chain/<rev12>/ holds it (records written by LQ-WP06/07/08).
function evidenceDir(over = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "lq-reconv-"));
  const d = path.join(root, HEAD.slice(0, 12));
  fs.mkdirSync(d);
  const files = {
    "source-fingerprint.json": { rev: HEAD, rules_fp: "0xaa", node_fp: "0xbb", base: { rev: BASE, rules_fp: "0xaa", node_fp: "0xcc", rules_equal: true, node_equal: false } },
    "agreement-x86_64.json": { tool: "lq chain-agreement", arch: "x86_64", rev: HEAD, chainId: 40204, height: 5000, sampled: [{}, {}, {}] },
    "agreement-aarch64.json": { tool: "lq chain-agreement", arch: "aarch64", rev: HEAD, chainId: 40204, height: 5000, sampled: [{}, {}, {}] },
    "agreement-macos-aarch64.json": { tool: "lq chain-agreement", arch: "macos-aarch64", rev: HEAD, chainId: 40204, height: 5000, sampled: [{}, {}, {}] },
    "windows-smoke.json": { rev: HEAD, genesisHash: R.R1007_GENESIS, run: "https://github.com/CitrateNetwork/citrate-core/actions/runs/1" },
    "bench.json": { base: { rev: BASE }, head: { rev: HEAD }, verdict: { kind: "compare", pass: true, failures: [] } },
    ...over,
  };
  for (const [name, body] of Object.entries(files)) if (body !== undefined) fs.writeFileSync(path.join(d, name), JSON.stringify(body));
  return root;
}

describe("evidence for one node rev on every OS", () => {
  it("passes with the rules fingerprint equal, agreement on three platforms, the Windows smoke and Rule 6", () => {
    const r = R.checkEvidence(evidenceDir(), HEAD, BASE);
    expect(r.errors).toEqual([]);
    expect(r.ok).toBe(true);
  });

  it("a rules fingerprint that differs from the base's fails", () => {
    const r = R.checkEvidence(evidenceDir({ "source-fingerprint.json": { rev: HEAD, rules_fp: "0xdd", base: { rev: BASE, rules_fp: "0xaa", rules_equal: false } } }), HEAD, BASE);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/rules fingerprint/);
  });

  it("a source fingerprint taken against another base fails", () => {
    const r = R.checkEvidence(evidenceDir({ "source-fingerprint.json": { rev: HEAD, rules_fp: "0xaa", base: { rev: "f".repeat(40), rules_fp: "0xaa", rules_equal: true } } }), HEAD, BASE);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/base/);
  });

  it("each missing record is named (fail closed)", () => {
    const r = R.checkEvidence(evidenceDir({ "agreement-macos-aarch64.json": undefined, "windows-smoke.json": undefined, "bench.json": undefined }), HEAD, BASE);
    expect(r.ok).toBe(false);
    const e = r.errors.join("\n");
    expect(e).toMatch(/agreement-macos-aarch64\.json missing/);
    expect(e).toMatch(/windows-smoke\.json missing/);
    expect(e).toMatch(/bench\.json missing/);
  });

  it("an agreement record of another rev, chain or with too few samples fails", () => {
    for (const bad of [{ rev: BASE }, { chainId: 1 }, { sampled: [{}] }, { height: 0 }]) {
      const body = { tool: "lq chain-agreement", arch: "x86_64", rev: HEAD, chainId: 40204, height: 5000, sampled: [{}, {}, {}], ...bad };
      expect(R.checkEvidence(evidenceDir({ "agreement-x86_64.json": body }), HEAD, BASE).ok, JSON.stringify(bad)).toBe(false);
    }
  });

  it("an agreement record of another platform, copied under this platform's name, fails (R2 @c0d56bbb)", () => {
    const x86 = { tool: "lq chain-agreement", arch: "x86_64", rev: HEAD, chainId: 40204, height: 5000, sampled: [{}, {}, {}] };
    const r = R.checkEvidence(evidenceDir({ "agreement-macos-aarch64.json": x86 }), HEAD, BASE);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/agreement-macos-aarch64\.json is for platform x86_64/);
  });

  it("an agreement below chain-agreement's own MIN_HEIGHT fails (one floor, R2 @c0d56bbb)", () => {
    const low = { tool: "lq chain-agreement", arch: "x86_64", rev: HEAD, chainId: 40204, height: 4999, sampled: [{}, {}, {}] };
    const r = R.checkEvidence(evidenceDir({ "agreement-x86_64.json": low }), HEAD, BASE);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/below 5000/);
  });

  it("a Windows smoke that saw another genesis fails", () => {
    const r = R.checkEvidence(evidenceDir({ "windows-smoke.json": { rev: HEAD, genesisHash: "0x00", run: "https://github.com/x/y/actions/runs/2" } }), HEAD, BASE);
    expect(r.ok).toBe(false);
    expect(r.errors.join()).toMatch(/genesis/);
  });

  it("a bench that failed, or compared other revs, fails", () => {
    const failed = { base: { rev: BASE }, head: { rev: HEAD }, verdict: { kind: "compare", pass: false, failures: ["included_tps"] } };
    expect(R.checkEvidence(evidenceDir({ "bench.json": failed }), HEAD, BASE).ok).toBe(false);
    const other = { base: { rev: HEAD }, head: { rev: HEAD }, verdict: { kind: "compare", pass: true, failures: [] } };
    expect(R.checkEvidence(evidenceDir({ "bench.json": other }), HEAD, BASE).ok).toBe(false);
  });
});

describe("committed evidence for chain 72c8e029 (re-convergence of Windows 98c513ec)", () => {
  const ev = path.join(repo, "release", "evidence", "chain");
  it("records the same rules fingerprint as the cut 68434069 for 98c513ec and 72c8e029 (identical trees)", () => {
    for (const r of ["98c513ec47d8", "72c8e029b958"]) {
      const f = JSON.parse(fs.readFileSync(path.join(ev, r, "source-fingerprint.json"), "utf8"));
      expect(f.base.rev, r).toBe(BASE);
      expect(f.rules_fp, r).toBe(f.base.rules_fp);
    }
  });
});

describe("committed release/components.json at the committed package.json version", () => {
  it("has no per-target rev once the version is 0.6.0 (this test turns red on the bump if one is left)", () => {
    const pinsFile = JSON.parse(fs.readFileSync(path.join(repo, "release", "components.json"), "utf8"));
    const version = JSON.parse(fs.readFileSync(path.join(repo, "package.json"), "utf8")).version;
    const r = R.checkPins(pinsFile, version);
    expect(r.errors, `release ${version}`).toEqual([]);
    expect(r.ok).toBe(true);
  });
});

describe("CLI", () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "lq-reconv-cli-"));
  const write = (name, obj) => { const p = path.join(tmp, name); fs.writeFileSync(p, JSON.stringify(obj)); return p; };
  it("pins: exit 1 for 0.6.0 with a target rev, 0 for 0.5.9 (tracked) and for one rev; 2 on usage errors", () => {
    const p = write("p.json", pins());
    const c = write("c.json", converged());
    const v60 = write("pkg60.json", { version: "0.6.0" });
    const v59 = write("pkg59.json", { version: "0.5.9" });
    const r = spawnSync(process.execPath, [CLI, "pins", "--components", p, "--package", v60], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout).toMatch(/FAIL/);
    const t = spawnSync(process.execPath, [CLI, "pins", "--components", p, "--package", v59], { encoding: "utf8" });
    expect(t.status).toBe(0);
    expect(t.stdout).toMatch(/TRACKED citrate-node/);
    expect(spawnSync(process.execPath, [CLI, "pins", "--components", c, "--package", v60]).status).toBe(0);
    expect(spawnSync(process.execPath, [CLI, "pins", "--components", p]).status).toBe(2);
    expect(spawnSync(process.execPath, [CLI, "nope"]).status).toBe(2);
  });
  it("evidence: exit 0 complete, 1 incomplete", () => {
    expect(spawnSync(process.execPath, [CLI, "evidence", "--dir", evidenceDir(), "--head", HEAD, "--base", BASE]).status).toBe(0);
    const r = spawnSync(process.execPath, [CLI, "evidence", "--dir", evidenceDir({ "bench.json": undefined }), "--head", HEAD, "--base", BASE], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout).toMatch(/bench\.json missing/);
  });
});
