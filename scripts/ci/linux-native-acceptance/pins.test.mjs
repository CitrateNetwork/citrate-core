// created: 2026-11-30 | branch: feat/v60-l0-wp21l-lq-pins-059 | author: Larry Klosowski | status: active
// LQ-WP15 (AR-L0-WP21l seam): pins.txt may name a release that is on the CDN only (0.5.9), as long
// as the release updater key's signature for that exact file is committed next to the pins and the
// bytes verify against the key the app pins (src-tauri/tauri.conf.json). And the "to" pin is never
// older than the release the live feed serves, so packaged acceptance always tests what members run.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT = path.resolve(HERE, "../linux-native-acceptance.sh");
const CDN = "https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater";
const SHA = "b09279560b175c33c67e7742ffb424836cbe5ef2a8d77e4e696cf817305dd59c";
const NAME = "Citrate-Core-linux-aarch64.deb";
const REAL_SIG = path.join(HERE, "sigs/v0.5.9", `${NAME}.minisig`);

let dir;
beforeEach(() => { dir = fs.mkdtempSync(path.join(os.tmpdir(), "k1l-pins-")); });
afterEach(() => { fs.rmSync(dir, { recursive: true, force: true }); });

function feed(version) {
  const f = path.join(dir, "latest.json");
  fs.writeFileSync(f, JSON.stringify({ version, platforms: {} }));
  return `file://${f}`;
}
function pins(rows) { fs.writeFileSync(path.join(dir, "pins.txt"), `# role version arch kind sha256 url\n${rows.join("\n")}\n`); }
function sig(ver, name, body) {
  fs.mkdirSync(path.join(dir, "sigs", `v${ver}`), { recursive: true });
  fs.writeFileSync(path.join(dir, "sigs", `v${ver}`, `${name}.minisig`), body ?? fs.readFileSync(REAL_SIG));
}
function run(args, feedVersion = "0.5.9") {
  const r = spawnSync("bash", [SCRIPT, ...args], {
    encoding: "utf8",
    env: { ...process.env, K1L_PINS_FILE: path.join(dir, "pins.txt"), K1L_FEED_URL: feed(feedVersion), GH_TOKEN: "" },
  });
  return { code: r.status, out: `${r.stdout}${r.stderr}` };
}

describe("pins.txt: a CDN-only release pinned with its committed updater signature", () => {
  it("accepts a CDN row whose signature for that file is committed", () => {
    pins([`to 0.5.9 aarch64 deb ${SHA} ${CDN}/v0.5.9/${NAME}`]); sig("0.5.9", NAME);
    const r = run(["--check-pins"]);
    expect(r.out).toContain("0.5.9 aarch64 deb: CDN release file, updater signature committed");
    expect(r.code).toBe(0);
  });

  it("refuses a CDN row at any other path", () => {
    pins([`to 0.5.9 aarch64 deb ${SHA} ${CDN}/v0.5.8/${NAME}`]); sig("0.5.9", NAME);
    const r = run(["--check-pins"]);
    expect(r.code).toBe(1);
    expect(r.out).toContain("is neither the GitHub release asset v0.5.9/");
  });

  it("refuses a CDN row with no committed signature", () => {
    pins([`to 0.5.9 aarch64 deb ${SHA} ${CDN}/v0.5.9/${NAME}`]);
    const r = run(["--check-pins"]);
    expect(r.code).toBe(1);
    expect(r.out).toContain(`no committed updater signature sigs/v0.5.9/${NAME}.minisig`);
  });

  it("refuses a signature whose signed trusted comment names another file", () => {
    pins([`to 0.5.9 aarch64 deb ${SHA} ${CDN}/v0.5.9/${NAME}`]);
    sig("0.5.9", NAME, fs.readFileSync(path.join(HERE, "sigs/v0.5.9/Citrate-Core-linux-aarch64.AppImage.minisig")));
    const r = run(["--check-pins"]);
    expect(r.code).toBe(1);
    expect(r.out).toContain("signed trusted comment does not name");
  });

  it("refuses a \"to\" pin older than the release the live feed serves", () => {
    pins([`to 0.5.9 aarch64 deb ${SHA} ${CDN}/v0.5.9/${NAME}`]); sig("0.5.9", NAME);
    const r = run(["--check-pins"], "0.6.0");
    expect(r.code).toBe(1);
    expect(r.out).toContain("\"to\" pin 0.5.9 aarch64 deb is not the release the live feed serves (0.6.0)");
  });
});

describe("--verify-pin: the bytes, not just the row", () => {
  it("refuses a file whose sha256 is not the pin", () => {
    pins([`to 0.5.9 aarch64 deb ${SHA} ${CDN}/v0.5.9/${NAME}`]); sig("0.5.9", NAME);
    const f = path.join(dir, "to.deb"); fs.writeFileSync(f, "not the release\n");
    const r = run(["--verify-pin", "to", "aarch64", "deb", f]);
    expect(r.code).toBe(1);
    expect(r.out).toContain("sha256 mismatch");
  });

  it("refuses bytes that match the pinned sha256 but not the updater key's signature", () => {
    const f = path.join(dir, "to.deb"); fs.writeFileSync(f, "a forged package\n");
    const sha = spawnSync("bash", ["-c", `sha256sum < "${f}" | cut -d' ' -f1`], { encoding: "utf8" }).stdout.trim();
    pins([`to 0.5.9 aarch64 deb ${sha} ${CDN}/v0.5.9/${NAME}`]); sig("0.5.9", NAME);
    const r = run(["--verify-pin", "to", "aarch64", "deb", f]);
    expect(r.code).toBe(1);
    // Fail closed either way: a host without minisign cannot accept a CDN pin.
    expect(r.out).toMatch(/does not verify against the updater key pinned in src-tauri\/tauri\.conf\.json|minisign is required for a CDN pin/);
  });
});

describe("committed pins.txt", () => {
  const rows = fs.readFileSync(path.join(HERE, "pins.txt"), "utf8").split("\n")
    .filter((l) => l.trim() && !l.startsWith("#")).map((l) => l.trim().split(/\s+/));

  // Version-free on purpose (ADR-2026-12-14-l0-wp30g): which release is "to" is checked against the
  // live feed by --check-pins, so these cases do not have to be replaced at every release.
  const combos = ["aarch64 AppImage", "aarch64 deb", "x86_64 AppImage", "x86_64 deb"];
  const of = (role) => rows.filter((r) => r[0] === role);
  const num = (v) => v.split(".").map(Number);
  const older = (a, b) => { const x = num(a), y = num(b); for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] < y[i]; return false; };

  it("pins one release as \"to\" on both arches and both kinds", () => {
    expect(of("to").map((r) => `${r[2]} ${r[3]}`).sort()).toEqual(combos);
    expect([...new Set(of("to").map((r) => r[1]))]).toHaveLength(1);
    expect(of("to")[0][1].split(".")).toHaveLength(3);
  });

  it("pins one earlier release as \"from\" on both arches and both kinds", () => {
    expect(of("from").map((r) => `${r[2]} ${r[3]}`).sort()).toEqual(combos);
    expect([...new Set(of("from").map((r) => r[1]))]).toHaveLength(1);
    expect(older(of("from")[0][1], of("to")[0][1])).toBe(true);
  });

  it("has no row besides the four \"to\" and the four \"from\", each with a 64-hex sha256", () => {
    expect(rows).toHaveLength(8);
    for (const r of rows) {
      expect(r).toHaveLength(6);
      expect(r[4]).toHaveLength(64);
      expect([...r[4]].every((c) => "0123456789abcdef".includes(c))).toBe(true);
    }
  });

  it("commits the updater signature of every CDN row, naming that file", () => {
    for (const [, ver, arch, kind, , url] of rows.filter((r) => r[5].startsWith(`${CDN}/`))) {
      const name = `Citrate-Core-linux-${arch}.${kind}`;
      expect(url).toBe(`${CDN}/v${ver}/${name}`);
      const s = fs.readFileSync(path.join(HERE, "sigs", `v${ver}`, `${name}.minisig`), "utf8");
      const tc = s.split("\n").filter((l) => l.startsWith("trusted comment: "));
      expect(tc).toHaveLength(1);
      expect(tc[0].endsWith(`\tfile:${name}`)).toBe(true);
    }
  });
});
