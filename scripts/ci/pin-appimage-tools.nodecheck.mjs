import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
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

// `prepare` reads the pins beside the script and downloads with curl. These cases run a copy of the
// script in a scratch tree with its own pins file, and a stand-in `curl` first on PATH that serves
// the bytes of a local folder. The script under test is the shipped file, unchanged.
const NAMES = ["AppRun-x86_64", "linuxdeploy-x86_64.AppImage", "linuxdeploy-plugin-gtk.sh", "linuxdeploy-plugin-gstreamer.sh", "linuxdeploy-plugin-appimage.AppImage"];
const bytesOf = (name) => Buffer.from(name.endsWith(".sh") ? `#!/bin/sh\n# ${name}\nexit 0\n` : `\x7fELF${name}`);
let scratchCount = 0;
function scratch({ served = {}, cached = {} } = {}) {
  const root = join(work, `tree-${++scratchCount}`);
  for (const d of ["scripts/ci", "release", "bin", "served", "cache/tauri"]) mkdirSync(join(root, d), { recursive: true });
  copyFileSync(script, join(root, "scripts/ci/pin-appimage-tools.sh"));
  writeFileSync(join(root, "release/appimage-tools.pins"), NAMES.map((n) => `${n.endsWith(".sh") ? "any shell" : "x86_64 elf"} ${n} ${sha(bytesOf(n))} https://pins.invalid/${n}`).join("\n") + "\n");
  for (const n of NAMES) writeFileSync(join(root, "served", n), served[n] ?? bytesOf(n));
  for (const [n, b] of Object.entries(cached)) writeFileSync(join(root, "cache/tauri", n), b);
  // The stand-in takes the last argument as the URL and the value after --output as the target.
  writeFileSync(join(root, "bin/curl"), `#!/usr/bin/env bash\nout=""; url=""\nwhile [ $# -gt 0 ]; do case "$1" in --output) out="$2"; shift 2 ;; *) url="$1"; shift ;; esac; done\necho "$url" >> "${root}/fetched"\ncp "${root}/served/$(basename "$url")" "$out"\n`);
  chmodSync(join(root, "bin/curl"), 0o755);
  const run = () => spawnSync("bash", [join(root, "scripts/ci/pin-appimage-tools.sh"), "prepare", "x86_64", join(root, "cache")], { encoding: "utf8", env: { ...process.env, PATH: `${join(root, "bin")}:${process.env.PATH}` } });
  const cache = () => readdirSync(join(root, "cache/tauri")).sort();
  const fetched = () => { try { return readFileSync(join(root, "fetched"), "utf8").trim().split("\n").map((u) => u.split("/").pop()); } catch { return []; } };
  return { root, run, cache, fetched };
}

test("prepare fills an empty cache with the pinned bytes and nothing else", () => {
  const t = scratch();
  const r = t.run();
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(t.cache(), [...NAMES].sort());
  for (const n of NAMES) assert.equal(sha(readFileSync(join(t.root, "cache/tauri", n))), sha(bytesOf(n)));
});

test("a cached helper that matches its pin is not fetched again", () => {
  const t = scratch({ cached: { "AppRun-x86_64": bytesOf("AppRun-x86_64") } });
  assert.equal(t.run().status, 0);
  assert.ok(!t.fetched().includes("AppRun-x86_64"));
  assert.equal(t.fetched().length, NAMES.length - 1);
});

test("a cached helper with the wrong bytes is fetched again and replaced", () => {
  const t = scratch({ cached: { "AppRun-x86_64": Buffer.from("\x7fELFstale") } });
  const r = t.run();
  assert.equal(r.status, 0, r.stderr);
  assert.ok(t.fetched().includes("AppRun-x86_64"));
  assert.equal(sha(readFileSync(join(t.root, "cache/tauri/AppRun-x86_64"))), sha(bytesOf("AppRun-x86_64")));
});

test("a download that does not match its pin fails with the reason and the helper's name, and leaves no temporary file", () => {
  const t = scratch({ served: { "linuxdeploy-plugin-appimage.AppImage": Buffer.from("\x7fELFmoved") } });
  const r = t.run();
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /SHA-256 checksum mismatch/);
  assert.match(r.stderr, /linuxdeploy-plugin-appimage\.AppImage/);
  assert.deepEqual(t.cache().filter((n) => n.startsWith(".download.")), []);
  assert.ok(!t.cache().includes("linuxdeploy-plugin-appimage.AppImage"));
});

test("a wrong cached helper whose download is wrong too fails with the reason, and the cache keeps no temporary file", () => {
  const stale = Buffer.from("\x7fELFstale");
  const t = scratch({ cached: { "AppRun-x86_64": stale }, served: { "AppRun-x86_64": Buffer.from("\x7fELFmoved") } });
  const r = t.run();
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /SHA-256 checksum mismatch/);
  assert.match(r.stderr, /AppRun-x86_64/);
  assert.deepEqual(t.cache().filter((n) => n.startsWith(".download.")), []);
});

test("the appimage plugin pins name a dated upstream release, not a rolling one", () => {
  const pins = readFileSync(new URL("../../release/appimage-tools.pins", import.meta.url), "utf8");
  const rows = pins.split("\n").filter((l) => l && !l.startsWith("#")).map((l) => l.split(/\s+/));
  const plugin = rows.filter((r) => r[2] === "linuxdeploy-plugin-appimage.AppImage");
  assert.deepEqual(plugin.map((r) => r[0]).sort(), ["aarch64", "x86_64"]);
  for (const r of plugin) assert.ok(!r[4].includes("/continuous/"), r[4]);
});
