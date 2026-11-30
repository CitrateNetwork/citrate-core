// created: 2026-11-30 | branch: feat/v60-l0-req1-mic-entitlement
// author: Larry Klosowski (L0 lane, L0-REQ-1 for L5-WP11; Claude Opus 5.5)
// status: active
//
// L0-REQ-1 (lanes/L5_MODELS_MULTIMODAL_LORA 3.3): the macOS bundle carries the microphone usage
// string and the hardened-runtime audio-input entitlement that L5-WP11 (push-to-talk, capture in
// Rust) needs. Without the usage string macOS kills the app at the first capture; without the
// entitlement a hardened-runtime app gets silence.
//   - src-tauri/Info.plist: the Tauri CLI merges it into every macOS bundle's Info.plist.
//   - src-tauri/entitlements.plist: named by each signed (hardened-runtime) macOS overlay.
// The entitlements file holds exactly one key: Tauri signs every sidecar with the same file, so
// anything added here is granted to hermes, the node and llama-server too.
import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { ROOT } from "./seams-snapshot.mjs";

const read = (rel) => readFileSync(join(ROOT, rel), "utf8");

/** The <key>/<value> pairs of a flat XML plist dict (true/false/string values only). */
function plistDict(xml) {
  const body = xml.match(/<plist version="1\.0">\s*<dict>([\s\S]*)<\/dict>\s*<\/plist>\s*$/);
  if (!body) throw new Error("not a flat plist dict");
  const out = {};
  const re = /<key>([^<]+)<\/key>\s*(<true\/>|<false\/>|<string>([^<]*)<\/string>)/g;
  let m;
  let seen = 0;
  while ((m = re.exec(body[1]))) {
    out[m[1]] = m[2] === "<true/>" ? true : m[2] === "<false/>" ? false : m[3];
    seen += 1;
  }
  expect((body[1].match(/<key>/g) || []).length, "every key has a true/false/string value").toBe(seen);
  return out;
}

describe("L0-REQ-1: macOS microphone usage string and entitlement", () => {
  it("Info.plist holds the microphone usage string and nothing else", () => {
    const d = plistDict(read("src-tauri/Info.plist"));
    expect(Object.keys(d)).toEqual(["NSMicrophoneUsageDescription"]);
    const s = d.NSMicrophoneUsageDescription;
    expect(s.length).toBeGreaterThan(20);
    expect(s).toMatch(/talk button/);
    expect(s).not.toMatch(/[—–]/); // no em or en dashes in member copy
  });

  it("the entitlements file grants audio-input and only that", () => {
    expect(plistDict(read("src-tauri/entitlements.plist"))).toEqual({
      "com.apple.security.device.audio-input": true,
    });
  });

  it("every hardened-runtime macOS overlay names the entitlements file", () => {
    const overlays = readdirSync(join(ROOT, "src-tauri")).filter((f) => /^tauri.*\.conf\.json$/.test(f));
    const hardened = [];
    for (const f of overlays) {
      const mac = JSON.parse(read(`src-tauri/${f}`)).bundle?.macOS;
      if (mac?.hardenedRuntime === true) {
        hardened.push(f);
        expect(mac.entitlements, f).toBe("entitlements.plist");
      } else {
        expect(mac?.entitlements, `${f} is not hardened, so it needs no entitlements`).toBeUndefined();
      }
    }
    // The release overlay (scripts/ci/macos-acceptance.mjs RELEASE_OVERLAY) is among them.
    expect(hardened).toEqual(expect.arrayContaining(["tauri.bundle-lite.conf.json", "tauri.bundle-node.conf.json"]));
  });
});
