// created: 2026-12-14 | branch: fix/062-acp-local-route-turn | author: Larry Klosowski (Claude Fable 5.2, ACP-LOCALFIX lane) | status: active
// swap-app-binary.sh writes a copy of a .deb whose app executable is another build: only that file
// changes, the package's checksum list names the new bytes, and a file that is not an executable
// for the package's machine (or is the same bytes) is refused. Needs dpkg-deb, so it runs where
// the acceptance harness runs (Linux); elsewhere the cases are skipped by name.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT = path.join(HERE, "swap-app-binary.sh");
const HAS_DPKG = spawnSync("dpkg-deb", ["--version"]).status === 0;
const md5 = (b) => crypto.createHash("md5").update(b).digest("hex");

// A 64-byte ELF header for `machine` (e_machine low byte at offset 18), then a marker.
function elf(machine, marker) {
  const h = Buffer.alloc(64);
  Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1]).copy(h);
  h[18] = machine;
  return Buffer.concat([h, Buffer.from(marker)]);
}

let dir;
beforeEach(() => { dir = fs.mkdtempSync(path.join(os.tmpdir(), "swap-app-")); });
afterEach(() => { fs.rmSync(dir, { recursive: true, force: true }); });

function release() {
  const tree = path.join(dir, "tree");
  fs.mkdirSync(path.join(tree, "DEBIAN"), { recursive: true });
  fs.mkdirSync(path.join(tree, "usr", "bin"), { recursive: true });
  const app = elf(0x3e, "release app");
  const side = elf(0x3e, "release sidecar");
  fs.writeFileSync(path.join(tree, "usr/bin/citrate-core"), app, { mode: 0o755 });
  fs.writeFileSync(path.join(tree, "usr/bin/goose-acp"), side, { mode: 0o755 });
  fs.writeFileSync(path.join(tree, "DEBIAN/control"),
    "Package: citrate-core\nVersion: 0.0.1\nArchitecture: amd64\nMaintainer: test\nDescription: test\n");
  fs.writeFileSync(path.join(tree, "DEBIAN/md5sums"),
    `${md5(app)}  usr/bin/citrate-core\n${md5(side)}  usr/bin/goose-acp\n`);
  const deb = path.join(dir, "in.deb");
  const r = spawnSync("dpkg-deb", ["--root-owner-group", "-Zgzip", "--build", tree, deb], { encoding: "utf8" });
  expect(r.status, r.stderr).toBe(0);
  return { deb, side };
}
function swap(inDeb, appBytes) {
  const app = path.join(dir, "app");
  fs.writeFileSync(app, appBytes);
  const out = path.join(dir, "out.deb");
  const r = spawnSync("bash", [SCRIPT, inDeb, app, out], { encoding: "utf8" });
  return { code: r.status, out: r.stdout, err: r.stderr, deb: out };
}
function unpack(deb) {
  const to = path.join(dir, "unpacked");
  expect(spawnSync("dpkg-deb", ["-R", deb, to]).status).toBe(0);
  return to;
}

// skipped where dpkg-deb is absent (a macOS developer machine); runs on every Linux runner: https://github.com/CitrateNetwork/citrate-core/issues/1818
describe.skipIf(!HAS_DPKG)("swap-app-binary.sh", () => {
  it("replaces only the app executable and names its bytes in the checksum list", () => {
    const { deb, side } = release();
    const build = elf(0x3e, "this checkout's app");
    const r = swap(deb, build);
    expect(r.code, r.err).toBe(0);
    const to = unpack(r.deb);
    expect(fs.readFileSync(path.join(to, "usr/bin/citrate-core")).equals(build)).toBe(true);
    expect(fs.statSync(path.join(to, "usr/bin/citrate-core")).mode & 0o777).toBe(0o755);
    expect(fs.readFileSync(path.join(to, "usr/bin/goose-acp")).equals(side)).toBe(true);
    expect(fs.readFileSync(path.join(to, "DEBIAN/md5sums"), "utf8"))
      .toBe(`${md5(build)}  usr/bin/citrate-core\n${md5(side)}  usr/bin/goose-acp\n`);
    expect(fs.readFileSync(path.join(to, "DEBIAN/control"), "utf8")).toContain("Version: 0.0.1");
  });

  it("refuses a file that is not an executable, one for another machine, and the same bytes", () => {
    const { deb } = release();
    const script = swap(deb, Buffer.from("#!/bin/sh\n"));
    expect(script.code).toBe(1);
    expect(script.err).toContain("not an ELF executable");
    const arm = swap(deb, elf(0xb7, "arm build"));
    expect(arm.code).toBe(1);
    expect(arm.err).toContain("another architecture");
    const same = swap(deb, elf(0x3e, "release app"));
    expect(same.code).toBe(1);
    expect(same.err).toContain("same bytes");
    expect(fs.existsSync(path.join(dir, "out.deb"))).toBe(false);
  });

  it("refuses a package without the app executable, and a missing argument", () => {
    const tree = path.join(dir, "bare");
    fs.mkdirSync(path.join(tree, "DEBIAN"), { recursive: true });
    fs.writeFileSync(path.join(tree, "DEBIAN/control"),
      "Package: other\nVersion: 1\nArchitecture: amd64\nMaintainer: test\nDescription: test\n");
    const deb = path.join(dir, "bare.deb");
    expect(spawnSync("dpkg-deb", ["--root-owner-group", "--build", tree, deb]).status).toBe(0);
    const r = swap(deb, elf(0x3e, "build"));
    expect(r.code).toBe(1);
    expect(r.err).toContain("has no usr/bin/citrate-core");
    expect(spawnSync("bash", [SCRIPT, deb], { encoding: "utf8" }).status).toBe(2);
  });
});
