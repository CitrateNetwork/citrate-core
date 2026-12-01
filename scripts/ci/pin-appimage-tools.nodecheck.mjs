import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { after } from "node:test";

const script = new URL("./pin-appimage-tools.sh", import.meta.url).pathname;
const work = mkdtempSync(join(tmpdir(), "citrate-appimage-pin-test-"));
after(() => rmSync(work, { recursive: true, force: true }));
const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");
const verify = (name, kind, bytes, expected = sha(bytes)) => {
  const file = join(work, name);
  writeFileSync(file, bytes);
  return spawnSync("bash", [script, "verify", kind, expected, file], { encoding: "utf8" });
};

test("rejects an XML error body even when its checksum matches", () => {
  const xml = Buffer.from('<?xml version="1.0"?><Error>expired</Error>\n');
  const result = verify("AppRun-x86_64", "elf", xml);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /ELF|content/i);
});

test("rejects a digest mismatch before installing a helper", () => {
  const result = verify("linuxdeploy-x86_64.AppImage", "elf", Buffer.from("\x7fELFpayload"), "0".repeat(64));
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /SHA-256|checksum/i);
});

test("accepts only exact ELF and shell helper bytes", () => {
  assert.equal(verify("AppRun-aarch64", "elf", Buffer.from("\x7fELFpayload")).status, 0);
  assert.equal(verify("linuxdeploy-plugin-gtk.sh", "shell", Buffer.from("#!/bin/sh\nexit 0\n")).status, 0);
  const result = verify("linuxdeploy-plugin-gtk.sh", "shell", Buffer.from("<html>error</html>"));
  assert.notEqual(result.status, 0);
});

test("release and updater builds verify pinned helpers before Tauri bundles", () => {
  const updater = readFileSync(new URL("./linux-native-acceptance/update-e2e-build.sh", import.meta.url), "utf8");
  const release = readFileSync(new URL("../../.github/workflows/release.yml", import.meta.url), "utf8");
  const updaterGuard = updater.indexOf('"$ROOT/scripts/ci/pin-appimage-tools.sh" prepare');
  const releaseGuard = release.indexOf("scripts/ci/pin-appimage-tools.sh prepare");
  assert.ok(updaterGuard >= 0);
  assert.ok(updaterGuard < updater.indexOf('"$TAURI" build --bundles appimage'));
  assert.ok(releaseGuard >= 0);
  assert.ok(releaseGuard < release.indexOf('npx tauri build --target "$TRIPLE"'));
});
