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
// The entitlements file holds exactly one key. Tauri signs every sidecar with the same file; the
// release path re-signs them with entitlements-sidecar.plist (nothing), tested below.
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

// L0-REQ-1 part 2 (#1236 condition, lead 2026-11-30): Tauri 2.11 signs every externalBin with
// bundle.macOS.entitlements (tauri-bundler macos/sign.rs passes the one file to every sign target),
// so without a re-sign hermes, the node and llama-server would hold the microphone entitlement too.
// The release path re-signs each sidecar with src-tauri/entitlements-sidecar.plist (nothing granted),
// re-seals the app with src-tauri/entitlements.plist, and checks every binary before notarizing.
describe("L0-REQ-1 part 2: the sidecars do not inherit the app's entitlements", () => {
  const step = (name) => {
    const y = read(".github/workflows/release.yml");
    const at = y.indexOf(`- name: ${name}\n`);
    expect(at, name).toBeGreaterThan(0);
    const next = y.indexOf("\n      - name: ", at + 1);
    return y.slice(at, next < 0 ? undefined : next);
  };
  const inOrder = (text, needles) => {
    let from = 0;
    for (const n of needles) {
      const i = text.indexOf(n, from);
      expect(i, `"${n}" after position ${from}`).toBeGreaterThanOrEqual(0);
      from = i + n.length;
    }
  };

  it("the sidecar entitlements file grants nothing", () => {
    expect(plistDict(read("src-tauri/entitlements-sidecar.plist"))).toEqual({});
  });

  // ACP-061: the one exception, agent-node (the pinned Node that runs codex-acp), gets allow-jit and
  // nothing else; the re-sign script names it alone.
  it("agent-node alone holds allow-jit, from its own file", () => {
    expect(plistDict(read("src-tauri/entitlements-node.plist"))).toEqual({ "com.apple.security.cs.allow-jit": true });
    const sh = read("scripts/macos-sidecar-entitlements.sh");
    expect(sh).toMatch(/^JIT_SIDECARS="agent-node"$/m);
    expect(sh).toMatch(/^JIT_ENT="\$ROOT\/src-tauri\/entitlements-node.plist"$/m);
  });

  it("the release build signs without notarizing, re-signs the sidecars, checks, then notarizes and rebuilds the update files and the DMG", () => {
    const s = step("Build · sign · notarize (macOS arm64)");
    inOrder(s, [
      "env -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID npx tauri build --target aarch64-apple-darwin --config src-tauri/tauri.bundle-lite.conf.json",
      'scripts/macos-sidecar-entitlements.sh resign "${app[0]}" "$APPLE_SIGNING_IDENTITY" src-tauri/tauri.bundle-lite.conf.json',
      'scripts/macos-sidecar-entitlements.sh check "${app[0]}" src-tauri/tauri.bundle-lite.conf.json',
      'xcrun notarytool submit "$RUNNER_TEMP/app-notarize.zip"',
      'xcrun stapler staple "${app[0]}"',
      'COPYFILE_DISABLE=1 tar -czf',
      'npx tauri signer sign "${tgz[0]}"',
      'scripts/macos-sidecar-entitlements.sh dmg-replace "${dmg[0]}" "${app[0]}" "$APPLE_SIGNING_IDENTITY"',
      'xcrun notarytool submit "${dmg[0]}"',
    ]);
    // Tauri itself never notarizes here: the notarized app is the re-signed one.
    expect(s.match(/npx tauri build/g)).toHaveLength(1);
  });

  it("every dry run re-signs ad hoc and checks the entitlements of each bundled binary", () => {
    inOrder(step("Build the bundle unsigned (dry run)"), [
      "npx tauri build --target aarch64-apple-darwin --no-sign",
      'scripts/macos-sidecar-entitlements.sh resign "${app[0]}" - src-tauri/tauri.bundle-lite.conf.json',
      'scripts/macos-sidecar-entitlements.sh check "${app[0]}" src-tauri/tauri.bundle-lite.conf.json',
    ]);
  });

  it("the macOS acceptance harness checks every binary's entitlements and its self-test has a sidecar that kept the microphone", () => {
    const h = read("scripts/ci/macos-acceptance.mjs");
    expect(h).toMatch(/"sign\.entitlements"/);
    expect(h).toMatch(/\{ mode: "mic-sidecar", run: "verify", expectFail: \["sign\.entitlements"\] \}/);
    const wf = read(".github/workflows/macos-acceptance.yml");
    for (const p of ["scripts/macos-sidecar-entitlements.sh", "src-tauri/entitlements.plist", "src-tauri/entitlements-sidecar.plist"]) expect(wf).toContain(`- ${p}`);
  });
});
