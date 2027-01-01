// @vitest-environment node
//
// LQ reproducible builds: repro.mjs compare (two kept target dirs), judge (results against the
// committed expectations, a ratchet) and cross-host (PROVENANCE records from several hosts).
// Nothing here runs cargo: the target dirs are small fixtures written by the test.
import { afterEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { compare, crossHost, exceptionsOf, judge, loosened, readResults } from "./repro.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const CLI = path.join(here, "repro.mjs");
const tmps = [];
afterEach(() => { while (tmps.length) fs.rmSync(tmps.pop(), { recursive: true, force: true }); });

function tmp() { const d = fs.mkdtempSync(path.join(os.tmpdir(), "lq-repro-")); tmps.push(d); return d; }
function put(root, rel, body, mtime, mode = 0o644) {
  const f = path.join(root, rel);
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, body, { mode });
  if (mtime) fs.utimesSync(f, mtime, mtime);
}
// One build's target dir: two rlibs, a build-script output, a dep-info file and the final binary.
function target(root, { h2c = "h2c", crypto = "built on: 02:05", bin = "bin-1", dinfo = "a.d" } = {}) {
  put(root, "release/deps/libserde-1.rlib", "serde", 1000);
  put(root, "release/deps/libhalo2curves-2.rlib", h2c, 2000);
  put(root, "release/build/openssl-sys-3/out/install/lib/libcrypto.a", crypto, 1500);
  put(root, "release/build/openssl-sys-3/output", `cargo:rustc-link-search=${root}`, 1500);
  put(root, "release/deps/citrate-4.d", dinfo, 3000);
  put(root, "release/citrate", bin, 3000, 0o755);
  put(root, "release/citrate.d", dinfo, 3000);
  return root;
}
const SHA = (c) => c.repeat(64);

describe("compare: the differing artifacts of two kept target dirs, earliest first", () => {
  it("names nothing when both builds are byte-identical (dep-info and build-script stdout ignored)", () => {
    const a = target(tmp()), b = target(tmp(), { dinfo: "other path.d" });
    expect(compare(a, b)).toEqual([]);
  });

  it("lists the nondeterministic inputs before the binary they reach", () => {
    const a = target(tmp()), b = target(tmp(), { h2c: "h2c'", crypto: "built on: 02:40", bin: "bin-2" });
    expect(compare(a, b).map((d) => d.file)).toEqual([
      "release/build/openssl-sys-3/out/install/lib/libcrypto.a",
      "release/deps/libhalo2curves-2.rlib",
      "release/citrate",
    ]);
  });

  it("reads a --target build's <triple>/release dir as well", () => {
    const a = tmp(), b = tmp();
    put(a, "x86_64-unknown-linux-gnu/release/deps/libx-1.rlib", "1");
    put(b, "x86_64-unknown-linux-gnu/release/deps/libx-1.rlib", "2");
    expect(compare(a, b).map((d) => d.file)).toEqual(["x86_64-unknown-linux-gnu/release/deps/libx-1.rlib"]);
  });

  it("CLI exits 1 and prints the count when something differs, 2 on a missing dir", () => {
    const a = target(tmp()), b = target(tmp(), { bin: "bin-2" });
    const r = spawnSync(process.execPath, [CLI, "compare", a, b], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout).toMatch(/differs release\/citrate/);
    expect(spawnSync(process.execPath, [CLI, "compare", a, path.join(a, "nope")], { encoding: "utf8" }).status).toBe(2);
  });
});

describe("judge: results against the committed expectations (a ratchet)", () => {
  const doc = { version: 1, targets: { "x86_64-unknown-linux-gnu": { "citrate-node": "differs", "hermes-sidecar": "same" } } };
  const T = "x86_64-unknown-linux-gnu";

  it("passes when every result is what main gives today", () => {
    expect(judge(doc, T, { "citrate-node": "differs", "hermes-sidecar": "same" })).toEqual([]);
  });

  it("fails when a reproducible component stops reproducing", () => {
    expect(judge(doc, T, { "citrate-node": "differs", "hermes-sidecar": "differs" })).toEqual([
      expect.stringMatching(/^hermes-sidecar: NOT reproducible/),
    ]);
  });

  it("fails when a component becomes reproducible until its expectation says same", () => {
    expect(judge(doc, T, { "citrate-node": "same", "hermes-sidecar": "same" })).toEqual([
      expect.stringMatching(/^citrate-node: now reproducible .*can never go back/),
    ]);
  });

  it("fails on a component with no expectation and on an expected component that was not built", () => {
    const p = judge(doc, T, { "citrate-node": "differs", "mem-mcp": "same" });
    expect(p).toContainEqual(expect.stringMatching(/^mem-mcp: no expectation/));
    expect(p).toContainEqual(expect.stringMatching(/^hermes-sidecar: expected .* but not built/));
  });

  it("--strict requires same for every component, whatever the file says (red on today's node)", () => {
    expect(judge(null, T, { "citrate-node": "differs", "hermes-sidecar": "same" }, true)).toEqual([
      expect.stringMatching(/^citrate-node: NOT reproducible/),
    ]);
  });

  it("refuses a target the file does not list", () => {
    expect(() => judge(doc, "aarch64-unknown-linux-gnu", { "citrate-node": "same" })).toThrow(/no entry/);
  });

  it("reads results strictly: a verdict must agree with its two digests", () => {
    expect(readResults(`citrate-node differs ${SHA("a")} ${SHA("b")}\n`)).toEqual({ "citrate-node": "differs" });
    expect(() => readResults(`citrate-node same ${SHA("a")} ${SHA("b")}`)).toThrow(/contradicts/);
    expect(() => readResults(`citrate-node differs ${SHA("a")}`)).toThrow(/is not/);
    expect(() => readResults(`x same ${SHA("a")} ${SHA("a")}\nx same ${SHA("a")} ${SHA("a")}`)).toThrow(/twice/);
    expect(() => readResults("\n")).toThrow(/no component/);
  });

  it("a PR cannot loosen the ratchet: same on the base must stay same on the head (review of #1333)", () => {
    const head = (v) => ({ version: 1, targets: { [T]: v } });
    expect(loosened(doc, head({ "citrate-node": "differs", "hermes-sidecar": "same" }))).toEqual([]);
    expect(loosened(doc, head({ "citrate-node": "same", "hermes-sidecar": "same" }))).toEqual([]);
    expect(loosened(doc, head({ "citrate-node": "differs", "hermes-sidecar": "differs" }))).toEqual([
      expect.stringMatching(/^hermes-sidecar: expectation on x86_64-unknown-linux-gnu moved from "same" to "differs"/),
    ]);
    expect(loosened(doc, head({ "citrate-node": "differs" }))).toEqual([expect.stringMatching(/^hermes-sidecar: .* to missing/)]);
    expect(loosened(doc, { version: 1, targets: {} })).toHaveLength(1);
  });

  it("CLI judge with --base-expect fails a loosened head even when the results match it", () => {
    const d = tmp();
    fs.writeFileSync(path.join(d, "base.json"), JSON.stringify(doc));
    fs.writeFileSync(path.join(d, "head.json"), JSON.stringify({ version: 1, targets: { [T]: { "citrate-node": "differs", "hermes-sidecar": "differs" } } }));
    fs.writeFileSync(path.join(d, "r.txt"), `citrate-node differs ${SHA("a")} ${SHA("b")}\nhermes-sidecar differs ${SHA("c")} ${SHA("d")}\n`);
    const args = [CLI, "judge", "--expect", path.join(d, "head.json"), "--target", T, "--results", path.join(d, "r.txt")];
    expect(spawnSync(process.execPath, args, { encoding: "utf8" }).status).toBe(0);
    const r = spawnSync(process.execPath, [...args, "--base-expect", path.join(d, "base.json")], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout).toMatch(/FAIL hermes-sidecar: expectation .* moved from "same"/);
  });

  describe("dated, tracked exceptions (strict runs only)", () => {
    const exc = { since: "2026-11-30", until: "2026-12-31", tracking: "core#1068", interim: "consensus fingerprint" };
    const withExc = { ...doc, exceptions: { "citrate-node": exc } };

    it("a strict run names an excepted difference as EXCEPTION and does not fail on it", () => {
      const p = judge(withExc, T, { "citrate-node": "differs", "hermes-sidecar": "same" }, true, "2026-12-01");
      expect([...p]).toEqual([]);
      expect(p.notes).toEqual([expect.stringMatching(/^EXCEPTION citrate-node: .* until 2026-12-31 \(core#1068\); interim: consensus fingerprint/)]);
    });

    it("fails once the exception has expired", () => {
      expect([...judge(withExc, T, { "citrate-node": "differs" }, true, "2027-01-01")]).toEqual([expect.stringMatching(/NOT reproducible.*expired 2026-12-31/)]);
    });

    it("fails when the excepted component reproduces, so the exception is removed", () => {
      expect([...judge(withExc, T, { "citrate-node": "same" }, true, "2026-12-01")]).toEqual([expect.stringMatching(/remove its exception/)]);
    });

    it("covers only the component it names, and refuses an exception without dates or tracking", () => {
      expect([...judge(withExc, T, { "hermes-sidecar": "differs" }, true, "2026-12-01")]).toEqual([expect.stringMatching(/^hermes-sidecar: NOT/)]);
      expect(() => exceptionsOf({ exceptions: { x: { since: "2026-11-30", tracking: "t", interim: "i" } } }, "2026-12-01")).toThrow(/until/);
    });

    it("a PR can neither add nor extend an exception", () => {
      expect(loosened(doc, withExc)).toEqual([expect.stringMatching(/^citrate-node: exception added by this PR/)]);
      const later = { ...doc, exceptions: { "citrate-node": { ...exc, until: "2027-06-30" } } };
      expect(loosened(withExc, later)).toEqual([expect.stringMatching(/extended from 2026-12-31 to 2027-06-30/)]);
      expect(loosened(withExc, doc)).toEqual([]);
    });
  });

  it("the committed expectation file is valid for the x86_64 Linux job", () => {
    const f = JSON.parse(fs.readFileSync(path.join(here, "repro-expect.json"), "utf8"));
    expect(f.version).toBe(1);
    for (const v of Object.values(f.targets["x86_64-unknown-linux-gnu"])) expect(["same", "differs"]).toContain(v);
    expect(f.targets["x86_64-unknown-linux-gnu"]["citrate-node"]).toBe("differs");
    expect(Object.keys(exceptionsOf(f, "2026-12-31"))).toEqual([]);
  });
});

describe("cross-host: one sha256 per (component, target, rev) across hosts", () => {
  const rec = (sha, runner, rev = "6".repeat(40)) =>
    `x86_64-unknown-linux-gnu  citrate-node  CitrateNetwork/citrate-chain@${rev}  toolchain=1.96.0  sha256=${sha}  reproduced=2-clean-builds  runner=${runner}  sdk=x  run=y`;

  it("passes when every host built the same bytes", () => {
    const r = crossHost([{ name: "h1", text: rec(SHA("a"), "host1") }, { name: "h2", text: rec(SHA("a"), "host2") }]);
    expect(r).toEqual({ groups: 1, problems: [] });
  });

  it("fails and names each host when one rev has two digests", () => {
    const r = crossHost([{ name: "h1", text: rec(SHA("a"), "host1") }, { name: "gh", text: rec(SHA("b"), "ubuntu22/2026") }]);
    expect(r.problems).toEqual([expect.stringMatching(/citrate-node x86_64-unknown-linux-gnu 666666666666: 2 different sha256: a{16} \(host1\) vs b{16} \(ubuntu22\/2026\)/)]);
  });

  it("keeps different revs apart", () => {
    const r = crossHost([{ name: "h1", text: rec(SHA("a"), "host1") + "\n" + rec(SHA("b"), "host1", "7".repeat(40)) }]);
    expect(r).toEqual({ groups: 2, problems: [] });
  });

  it("refuses a line that is not a PROVENANCE record, and no records at all", () => {
    expect(() => crossHost([{ name: "h1", text: "citrate-node sha256=abc" }])).toThrow(/not a PROVENANCE record/);
    expect(() => crossHost([{ name: "h1", text: "" }])).toThrow(/no records/);
  });
});
