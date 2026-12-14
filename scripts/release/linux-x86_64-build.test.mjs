// Linux x86_64 release build (0.6.0 RC; L0-WP24c). The recipe lives in the repo, reviewed, instead of
// a host-only script that can vanish (the 0.6.0-qa.1 one did). These tests pin what it must and must
// not do; the build itself is proven on citrate-core-linux-build (glibc 2.35), never on a Mac.
import { afterEach, describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCRIPT = path.join(repo, "scripts", "release", "linux-x86_64-build.sh");
const PLAN = path.join(repo, "scripts", "release", "linux-x86_64-plan.mjs");
const TRIPLE = "x86_64-unknown-linux-gnu";
const read = (rel) => fs.readFileSync(path.join(repo, rel), "utf8");
const manifest = () => JSON.parse(read("release/components.json"));
const sha = (buf) => createHash("sha256").update(buf).digest("hex");

const tmp = [];
afterEach(() => {
  for (const d of tmp.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});
const tdir = () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "linux-x64-plan-"));
  tmp.push(d);
  return d;
};
const plan = (...args) => spawnSync(process.execPath, [PLAN, ...args], { cwd: repo, encoding: "utf8" });
const { readJson } = await import(PLAN);

describe("linux-x86_64-build.sh: the recipe is a reviewed repo file", () => {
  it("exists, is strict bash, and is executable", () => {
    const s = fs.readFileSync(SCRIPT, "utf8");
    expect(s.startsWith("#!/usr/bin/env bash\n")).toBe(true);
    expect(s).toContain("set -euo pipefail");
    expect(fs.statSync(SCRIPT).mode & 0o111).not.toBe(0);
  });

  it("hardcodes no version and no network profile (the version authority and the active profile decide)", () => {
    const s = fs.readFileSync(SCRIPT, "utf8");
    expect(s).not.toMatch(/\b0\.\d+\.\d+\b/);
    expect(s).not.toMatch(/\br100\d\b/);
    expect(s).not.toMatch(/genesis-20\d\d/);
  });

  it("needs no GitHub credentials on the build host (no gh, no token variables)", () => {
    const s = fs.readFileSync(SCRIPT, "utf8");
    expect(s).not.toMatch(/(^|[\s;(|&])gh\s/m);
    expect(s).not.toMatch(/GH_TOKEN|GITHUB_TOKEN|x-access-token/);
  });

  it("refuses unpinned or mismatched sidecar bytes (verify-staged-digests without --allow-unpinned)", () => {
    const s = fs.readFileSync(SCRIPT, "utf8");
    expect(s).toContain("component-pins.mjs verify-staged-digests src-tauri/binaries");
    expect(s).not.toContain("--allow-unpinned");
    expect(s).toContain("component-pins.mjs verify-staged src-tauri/binaries");
  });

  it("makes --out and --work absolute (tauri resolves CARGO_TARGET_DIR from src-tauri/, the script from the root)", () => {
    const s = fs.readFileSync(SCRIPT, "utf8");
    expect(s).toContain(`--out) mkdir -p "$2"; OUT="$(cd "$2" && pwd)"`);
    expect(s).toContain(`--work) mkdir -p "$2"; WORK="$(cd "$2" && pwd)"`);
    expect(s).not.toMatch(/WORK="\$\(dirname "\$OUT"\)\/work"\n/);
  });

  it("writes the checksums, the staged-sidecar digests and a provenance record", () => {
    const s = fs.readFileSync(SCRIPT, "utf8");
    for (const f of ["SHA256SUMS-linux-x86_64", "STAGED-SIDECARS-linux-x86_64.sha256", "PROVENANCE-linux-x86_64.txt", "Citrate-Core-linux-x86_64.AppImage", "Citrate-Core-linux-x86_64.deb"]) {
      expect(s).toContain(f);
    }
  });
});

describe("linux-x86_64-plan.mjs: what the build stages, from release/components.json", () => {
  it("version is the src-tauri/tauri.conf.json version (B16 authority)", () => {
    const r = plan("version");
    expect(r.status).toBe(0);
    expect(r.stdout.trim()).toBe(JSON.parse(read("src-tauri/tauri.conf.json")).version);
  });

  it("profile is the active network profile, which must be the network cut's profile", () => {
    const active = JSON.parse(read("src-tauri/network/profiles.json")).active;
    const r = plan("profile");
    expect(r.status).toBe(0);
    expect(r.stdout.trim()).toBe(active);
    expect(JSON.parse(read("release/network-cut.json")).profile).toBe(active);
  });

  // #1684: the TOK1B cut carries validator_activation_height = u64::MAX, which a plain JSON.parse
  // rounds. The plan reads only the cut's profile name today; its reader still never hands back a
  // rounded integer.
  it("the plan's JSON reader keeps an integer above 2^53 exact, and refuses rather than rounds (#1684)", () => {
    const digits = read("release/network-cut.json").split('"validator_activation_height": ')[1].split(/[^0-9]/)[0];
    expect(digits.length).toBeGreaterThan(0);
    expect(String(readJson(repo, "release/network-cut.json").chainParams.validator_activation_height)).toBe(digits);
    const d = tdir();
    fs.writeFileSync(path.join(d, "a.json"), '{"big": 9007199254740993, "small": 60000000, "f": 2.5, "s": "18446744073709551615"}');
    expect(readJson(d, "a.json")).toEqual({ big: 9007199254740993n, small: 60000000, f: 2.5, s: "18446744073709551615" });
    fs.writeFileSync(path.join(d, "b.json"), '{"big": 1.8446744073709551615e19}');
    expect(() => readJson(d, "b.json")).toThrow(/cannot be read exactly/);
  });

  it("refuses a requested profile that is not the active one", () => {
    const r = plan("profile", "--want", "no-such-profile");
    expect(r.status).not.toBe(0);
    expect(r.stderr).toContain("not the active network profile");
  });

  it("staging lists every x86_64 sidecar once, by its pin kind", () => {
    const r = plan("staging");
    expect(r.status).toBe(0);
    const lines = r.stdout.trim().split("\n").filter((l) => !l.startsWith("data "));
    const m = manifest();
    const want = m.components.filter((c) => c.external_bin && c.artifacts && c.artifacts[TRIPLE]);
    expect(lines.length).toBe(want.length);
    for (const c of want) {
      const a = c.artifacts[TRIPLE];
      const bin = path.basename(c.external_bin);
      const line = lines.find((l) => l.split(" ")[1] === c.id);
      expect(line, c.id).toBeDefined();
      if (a.runtime_deps_asset) expect(line).toBe(`asset ${c.id} ${bin} ${a.runtime_deps_asset}`);
      // a download kind (Kubo) carries its binary's sha256 too, but is always fetched by the engine
      else if (a.sha256 && c.build.kind !== "download") expect(line).toBe(`input ${c.id} ${bin} ${a.sha256}`);
      else expect(line).toBe(`engine ${c.id} ${bin} -`);
    }
  });

  it("staging also names the runtime-deps data assets (skills, BGE, corpus)", () => {
    const r = plan("staging");
    const data = r.stdout.split("\n").filter((l) => l.startsWith("data ")).map((l) => l.slice(5));
    expect(data).toEqual(expect.arrayContaining(["bge-base-en-v1.5-f16.gguf", "bge-base-en-v1.5.tar.gz", "knowledge-corpus.tar.gz"]));
    expect(data.some((d) => /^skills-bundle-[0-9a-f]{12}\.tar\.gz$/.test(d))).toBe(true);
  });

  it("check fails closed and names every missing file", () => {
    const rd = tdir();
    const inp = tdir();
    const r = plan("check", "--rdeps", rd, "--inputs", inp);
    expect(r.status).toBe(2);
    expect(r.stderr).toContain("missing");
    expect(r.stderr).toContain("knowledge-corpus.tar.gz");
  });

  it("check refuses an input whose bytes are not the pin", () => {
    const m = manifest();
    const c = m.components.find((x) => x.artifacts && x.artifacts[TRIPLE] && x.artifacts[TRIPLE].sha256 && x.build.kind !== "download");
    expect(c, "an inline-pinned x86_64 sidecar").toBeDefined();
    const inp = tdir();
    fs.writeFileSync(path.join(inp, path.basename(c.external_bin)), "not the pinned bytes");
    const r = plan("check", "--rdeps", tdir(), "--inputs", inp);
    expect(r.status).toBe(2);
    expect(r.stderr).toContain(`${c.id}: ${path.basename(c.external_bin)} sha256 ${sha("not the pinned bytes")} is not the pin ${c.artifacts[TRIPLE].sha256}`);
  });

  it("resolve prints the file to install for an asset row from the rdeps dir", () => {
    const m = manifest();
    const c = m.components.find((x) => x.artifacts && x.artifacts[TRIPLE] && x.artifacts[TRIPLE].runtime_deps_asset);
    expect(c, "a runtime-deps x86_64 sidecar").toBeDefined();
    const rd = tdir();
    const a = c.artifacts[TRIPLE].runtime_deps_asset;
    fs.writeFileSync(path.join(rd, a), "x");
    const r = plan("resolve", c.id, "--rdeps", rd, "--inputs", tdir());
    expect(r.status).toBe(0);
    expect(r.stdout.trim()).toBe(path.join(rd, a));
  });

  it("the CLI usage names every command", () => {
    const r = plan();
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/version\|profile\|staging\|check\|resolve/);
  });
});

