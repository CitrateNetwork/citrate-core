// @vitest-environment node
//
// scripts/updater-feed.mjs: the updater feed (latest.json) entries a release job writes for the
// files it built, and the merge of those entries into the one feed both endpoints serve
// (docs/release/053-UPDATER.md section 3, step 4). The platform keys and file names are the ones
// the 0.5.2 feed carries, which every installed app reads.
import { afterEach, describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { PLATFORM_FILES, fragment, merge } from "./updater-feed.mjs";

const SCRIPT = path.join(path.dirname(fileURLToPath(import.meta.url)), "updater-feed.mjs");
const BASE = "https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/v0.5.3";
const tmp = [];
afterEach(() => {
  for (const d of tmp.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

// A .sig as `tauri signer sign` writes it: base64 of the minisign signature text.
const sigFor = (file) =>
  Buffer.from(
    `untrusted comment: signature from tauri secret key\nRUTFCH8Q3YLDjrFN\ntrusted comment: timestamp:1793325985\tfile:${file}\nwQEN7jM6QqUX\n`,
  ).toString("base64");

function dirWith(names, { sig = true } = {}) {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "updater-feed-"));
  tmp.push(d);
  for (const n of names) {
    fs.writeFileSync(path.join(d, n), `bytes of ${n}`);
    if (sig) fs.writeFileSync(path.join(d, `${n}.sig`), sigFor(n));
  }
  return d;
}

const LINUX_ARM = ["Citrate-Core-linux-aarch64.AppImage", "Citrate-Core-linux-aarch64.deb"];

describe("updater feed platforms", () => {
  // The 0.5.2 contract, unchanged: every installed 0.5.x app looks for these keys and files.
  it("names the platforms and files of the 0.5.2 feed", () => {
    expect(PLATFORM_FILES).toMatchObject({
      "darwin-aarch64": "Citrate-Core.app.tar.gz",
      "linux-x86_64": "Citrate-Core-linux-x86_64.AppImage",
      "linux-aarch64": "Citrate-Core-linux-aarch64.AppImage",
      "linux-x86_64-deb": "Citrate-Core-linux-x86_64.deb",
      "linux-aarch64-deb": "Citrate-Core-linux-aarch64.deb",
    });
  });

  // The whole table: the 0.5.2 entries and nothing else but windows-x86_64.
  it("names the platforms and files of the 0.5.2 feed, plus windows-x86_64 (L0-WP23)", () => {
    expect(PLATFORM_FILES).toEqual({
      "darwin-aarch64": "Citrate-Core.app.tar.gz",
      "linux-x86_64": "Citrate-Core-linux-x86_64.AppImage",
      "linux-aarch64": "Citrate-Core-linux-aarch64.AppImage",
      "linux-x86_64-deb": "Citrate-Core-linux-x86_64.deb",
      "linux-aarch64-deb": "Citrate-Core-linux-aarch64.deb",
      "windows-x86_64": "Citrate-Core-windows-x86_64-setup.exe",
    });
  });

  // L0-WP23 (E14.6): the Windows NSIS update file, signed with the same minisign updater key. The
  // key is tauri-plugin-updater's {os}-{arch} target for Windows x64; the entry is written only
  // when the release names the platform (release-local.sh --windows-dir).
  it("windows_entry_when_given", () => {
    const WIN = ["Citrate-Core-windows-x86_64-setup.exe"];
    const d = dirWith(WIN);
    const f = fragment({ version: "0.6.0", baseUrl: BASE, dir: d, platforms: ["windows-x86_64"] });
    expect(f).toEqual({
      version: "0.6.0",
      platforms: { "windows-x86_64": { signature: sigFor(WIN[0]), url: `${BASE}/Citrate-Core-windows-x86_64-setup.exe` } },
    });
    const noWin = fragment({ version: "0.6.0", baseUrl: BASE, dir: dirWith(["Citrate-Core.app.tar.gz"]), platforms: ["darwin-aarch64"] });
    expect(Object.keys(noWin.platforms)).toEqual(["darwin-aarch64"]);
  });
});

describe("fragment", () => {
  it("writes the linux-aarch64 and linux-aarch64-deb entries with each file's signature", () => {
    const d = dirWith(LINUX_ARM);
    const f = fragment({ version: "0.5.3", baseUrl: BASE, dir: d, platforms: ["linux-aarch64", "linux-aarch64-deb"] });
    expect(f).toEqual({
      version: "0.5.3",
      platforms: {
        "linux-aarch64": { signature: sigFor(LINUX_ARM[0]), url: `${BASE}/Citrate-Core-linux-aarch64.AppImage` },
        "linux-aarch64-deb": { signature: sigFor(LINUX_ARM[1]), url: `${BASE}/Citrate-Core-linux-aarch64.deb` },
      },
    });
  });

  it("refuses a platform the installed apps do not read", () => {
    const d = dirWith(LINUX_ARM);
    expect(() => fragment({ version: "0.5.3", baseUrl: BASE, dir: d, platforms: ["linux-aarch64-appimage"] })).toThrow(/unknown platform 'linux-aarch64-appimage'/);
  });

  it("refuses a file with no signature", () => {
    const d = dirWith(LINUX_ARM, { sig: false });
    expect(() => fragment({ version: "0.5.3", baseUrl: BASE, dir: d, platforms: ["linux-aarch64"] })).toThrow(/Citrate-Core-linux-aarch64.AppImage.sig/);
  });

  it("refuses a signature that is not a minisign signature", () => {
    const d = dirWith(LINUX_ARM);
    fs.writeFileSync(path.join(d, "Citrate-Core-linux-aarch64.AppImage.sig"), Buffer.from("not a signature").toString("base64"));
    expect(() => fragment({ version: "0.5.3", baseUrl: BASE, dir: d, platforms: ["linux-aarch64"] })).toThrow(/not a minisign signature/);
  });

  it("refuses a missing file even when its signature is present", () => {
    const d = dirWith(LINUX_ARM);
    fs.rmSync(path.join(d, "Citrate-Core-linux-aarch64.deb"));
    expect(() => fragment({ version: "0.5.3", baseUrl: BASE, dir: d, platforms: ["linux-aarch64-deb"] })).toThrow(/Citrate-Core-linux-aarch64.deb/);
  });

  it("refuses a base URL that is not https, and a version that is not x.y.z", () => {
    const d = dirWith(LINUX_ARM);
    expect(() => fragment({ version: "0.5.3", baseUrl: "http://example.com/u", dir: d, platforms: ["linux-aarch64"] })).toThrow(/https/);
    expect(() => fragment({ version: "v0.5.3", baseUrl: BASE, dir: d, platforms: ["linux-aarch64"] })).toThrow(/version/);
  });
});

describe("merge", () => {
  const mac = { version: "0.5.3", platforms: { "darwin-aarch64": { signature: sigFor("Citrate Core.app.tar.gz"), url: `${BASE}/Citrate-Core.app.tar.gz` } } };
  const arm = () => fragment({ version: "0.5.3", baseUrl: BASE, dir: dirWith(LINUX_ARM), platforms: ["linux-aarch64", "linux-aarch64-deb"] });

  it("joins the fragments into the feed shape the apps read (version, notes, pub_date, platforms)", () => {
    const feed = merge({ fragments: [mac, arm()], notes: "Citrate Core 0.5.3", pubDate: "2026-11-20T00:00:00Z" });
    expect(Object.keys(feed)).toEqual(["version", "notes", "pub_date", "platforms"]);
    expect(feed.version).toBe("0.5.3");
    expect(Object.keys(feed.platforms).sort()).toEqual(["darwin-aarch64", "linux-aarch64", "linux-aarch64-deb"]);
  });

  it("refuses fragments of different versions (a feed names one release)", () => {
    expect(() => merge({ fragments: [mac, { ...arm(), version: "0.5.2" }], notes: "n", pubDate: "2026-11-20T00:00:00Z" })).toThrow(/version/);
  });

  it("refuses the same platform twice", () => {
    expect(() => merge({ fragments: [arm(), arm()], notes: "n", pubDate: "2026-11-20T00:00:00Z" })).toThrow(/linux-aarch64 appears twice/);
  });

  it("refuses a pub_date that is not RFC 3339 UTC", () => {
    expect(() => merge({ fragments: [mac], notes: "n", pubDate: "Nov 20" })).toThrow(/pub_date/);
  });
});

describe("CLI", () => {
  it("prints a fragment for the files in a directory", () => {
    const d = dirWith(LINUX_ARM);
    const out = execFileSync(process.execPath, [SCRIPT, "fragment", "--version", "0.5.3", "--base-url", BASE, "--dir", d, "linux-aarch64", "linux-aarch64-deb"], { encoding: "utf8" });
    expect(Object.keys(JSON.parse(out).platforms)).toEqual(["linux-aarch64", "linux-aarch64-deb"]);
  });

  it("exits 1 and names the problem when a signature is missing", () => {
    const d = dirWith(LINUX_ARM, { sig: false });
    let code = 0;
    let err = "";
    try {
      execFileSync(process.execPath, [SCRIPT, "fragment", "--version", "0.5.3", "--base-url", BASE, "--dir", d, "linux-aarch64"], { encoding: "utf8", stdio: "pipe" });
    } catch (e) {
      code = e.status;
      err = String(e.stderr);
    }
    expect(code).toBe(1);
    expect(err).toMatch(/Citrate-Core-linux-aarch64.AppImage.sig/);
  });
});

// 0.5.4: the signed update policy (minimum version) the feed carries for apps from 0.5.4 on.
import { MAX_ISSUED_AHEAD_S, POLICY_DOMAIN, policyBytes, policyEntry } from "./updater-feed.mjs";

describe("update policy", () => {
  it("writes exactly the document the app verifies", () => {
    const b = policyBytes({ min: "0.5.4", reason: "0.5.4 fixes Hermes", issuedAt: "1794000000" });
    expect(JSON.parse(b.toString())).toEqual({ domain: POLICY_DOMAIN, minimumVersion: "0.5.4", issuedAt: 1794000000, reason: "0.5.4 fixes Hermes" });
    expect(POLICY_DOMAIN).toBe("citrate-core-update-policy/v1");
    expect(() => policyBytes({ min: "0.5", issuedAt: 1 })).toThrow(/--min/);
    expect(() => policyBytes({ min: "0.5.4", issuedAt: "soon" })).toThrow(/--issued-at/);
  });

  it("merge carries the signed policy as citrate.updatePolicy", () => {
    const d = dirWith(LINUX_ARM);
    const pol = path.join(d, "update-policy.json");
    fs.writeFileSync(pol, policyBytes({ min: "0.5.4", issuedAt: 1 }));
    fs.writeFileSync(`${pol}.sig`, sigFor("update-policy.json"));
    const f = fragment({ version: "0.5.4", baseUrl: BASE, dir: d, platforms: ["linux-aarch64"] });
    const feed = merge({ fragments: [f], notes: "n", pubDate: "2026-11-20T00:00:00Z", policy: pol });
    expect(feed.citrate.updatePolicy).toEqual({ policy: fs.readFileSync(pol).toString("base64"), signature: sigFor("update-policy.json") });
    // Without --policy the feed is exactly the 0.5.3 shape.
    expect(merge({ fragments: [f], notes: "n", pubDate: "2026-11-20T00:00:00Z" }).citrate).toBeUndefined();
  });

  it("refuses a policy above the feed's version, an unsigned one, or a file that is not a policy", () => {
    const d = dirWith([]);
    const pol = path.join(d, "p.json");
    fs.writeFileSync(pol, policyBytes({ min: "0.5.5", issuedAt: 1 }));
    fs.writeFileSync(`${pol}.sig`, sigFor("p.json"));
    expect(() => policyEntry(pol, "0.5.4")).toThrow(/nothing to update to/);
    const unsigned = path.join(d, "u.json");
    fs.writeFileSync(unsigned, policyBytes({ min: "0.5.4", issuedAt: 1 }));
    expect(() => policyEntry(unsigned, "0.5.4")).toThrow(/no signature/);
    const other = path.join(d, "o.json");
    fs.writeFileSync(other, JSON.stringify({ minimumVersion: "0.5.4" }));
    fs.writeFileSync(`${other}.sig`, sigFor("o.json"));
    expect(() => policyEntry(other, "0.5.4")).toThrow(/not a citrate-core-update-policy/);
  });

  it("--min none writes a rescind (minimumVersion null) that merge accepts for any feed version", () => {
    expect(JSON.parse(policyBytes({ min: "none", issuedAt: 2 }).toString()).minimumVersion).toBeNull();
    const d = dirWith([]);
    const pol = path.join(d, "r.json");
    fs.writeFileSync(pol, policyBytes({ min: "none", issuedAt: 2 }));
    fs.writeFileSync(`${pol}.sig`, sigFor("r.json"));
    expect(policyEntry(pol, "0.5.3").policy).toBe(fs.readFileSync(pol).toString("base64"));
  });

  it("refuses an issuedAt more than 24 h ahead of the clock, as the app does", () => {
    const now = 1_800_000_000;
    expect(MAX_ISSUED_AHEAD_S).toBe(86_400);
    expect(() => policyBytes({ min: "0.5.4", issuedAt: now + MAX_ISSUED_AHEAD_S, now })).not.toThrow();
    expect(() => policyBytes({ min: "0.5.4", issuedAt: now + MAX_ISSUED_AHEAD_S + 1, now })).toThrow(/24 h ahead/);
    // The CLI uses the real clock.
    const d = dirWith([]);
    expect(() =>
      execFileSync("node", [SCRIPT, "policy", "--min", "0.5.4", "--issued-at", String(Math.floor(Date.now() / 1000) + 2 * 86_400), "--out", path.join(d, "p.json")], { stdio: "pipe" }),
    ).toThrow();
  });

  it("the policy CLI writes the file to sign", () => {
    const d = dirWith([]);
    const out = path.join(d, "update-policy.json");
    execFileSync("node", [SCRIPT, "policy", "--min", "0.5.4", "--issued-at", "1794000000", "--out", out]);
    expect(JSON.parse(fs.readFileSync(out, "utf8")).minimumVersion).toBe("0.5.4");
  });
});
