// release-windows.yml and windows-smoke.ps1 name the network they build and smoke-test from the
// release's network cut, never a hardcoded profile (0.6.0 soak RC, L0-WP24d). A requested profile
// that is not the release's is refused before anything builds.
import { afterEach, describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const TOOL = path.join(repo, "scripts", "ci", "release-network-profile.mjs");
const read = (rel) => fs.readFileSync(path.join(repo, rel), "utf8");
const run = (...args) => spawnSync(process.execPath, [TOOL, ...args], { cwd: repo, encoding: "utf8" });

const tmp = [];
afterEach(() => {
  for (const d of tmp.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});
function fixture(cutProfile, active, names) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "rel-net-"));
  tmp.push(root);
  fs.mkdirSync(path.join(root, "release"));
  fs.mkdirSync(path.join(root, "src-tauri", "network"), { recursive: true });
  fs.writeFileSync(path.join(root, "release", "network-cut.json"), JSON.stringify({ profile: cutProfile }));
  fs.writeFileSync(path.join(root, "src-tauri", "network", "profiles.json"), JSON.stringify({ active, profiles: Object.fromEntries(names.map((n) => [n, {}])) }));
  return root;
}

describe("release-network-profile.mjs", () => {
  it("prints the release's network profile: release/network-cut.json, the active profile", () => {
    const r = run();
    expect(r.status).toBe(0);
    const cut = JSON.parse(read("release/network-cut.json")).profile;
    expect(r.stdout.trim()).toBe(cut);
    expect(JSON.parse(read("src-tauri/network/profiles.json")).active).toBe(cut);
  });

  it("accepts --want naming that profile, and an empty --want (the dispatch default)", () => {
    const cut = JSON.parse(read("release/network-cut.json")).profile;
    expect(run("--want", cut).stdout.trim()).toBe(cut);
    expect(run("--want", "").stdout.trim()).toBe(cut);
  });

  it("refuses an unknown profile", () => {
    const r = run("--want", "no-such-network");
    expect(r.status).not.toBe(0);
    expect(r.stderr).toContain("'no-such-network' is not a network profile in src-tauri/network/profiles.json");
  });

  it("refuses a known profile that is not the release's", () => {
    const root = fixture("soak", "soak", ["old", "soak"]);
    const r = run("--root", root, "--want", "old");
    expect(r.status).not.toBe(0);
    expect(r.stderr).toContain("'old' is not this release's network profile 'soak' (release/network-cut.json)");
  });

  it("refuses a cut whose profile is not the active one", () => {
    const root = fixture("soak", "old", ["old", "soak"]);
    const r = run("--root", root);
    expect(r.status).not.toBe(0);
    expect(r.stderr).toContain("release/network-cut.json profile 'soak' is not the active network profile 'old'");
  });
});

describe("no hardcoded network in the Windows release path", () => {
  it("release-windows.yml takes a `network` dispatch input and resolves it through the tool", () => {
    const y = read(".github/workflows/release-windows.yml");
    expect(y).toMatch(/\n {6}network:\n {8}description: [^\n]+\n {8}required: false\n {8}default: ""\n/);
    expect(y).toContain("node scripts/ci/release-network-profile.mjs --want");
    expect(y).toContain('--require-active "$NETWORK_PROFILE"');
    expect(y).not.toMatch(/\br100\d\b/);
  });

  it("windows-smoke.ps1 takes the profile as a parameter and checks it against the cut", () => {
    const s = read("scripts/ci/windows-smoke.ps1");
    expect(s).toContain("[Parameter(Mandatory = $true)][string]$NetworkProfile");
    expect(s).toContain("$cut.profile -ne $NetworkProfile");
    expect(s).not.toMatch(/\br100\d\b/);
  });
});
