// created: 2026-12-13 | branch: feat/v60-l0-wp24x-acceptance-pins-060 | author: Larry Klosowski | status: active
// update-e2e-build.sh takes each sidecar of the test builds from the pinned release package when
// that package carries it, and otherwise only from the tree's pinned download (a `download`
// component in release/components.json, such as the agents #1713 added). A missing cargo-built
// or manual sidecar is refused, never built in the update-e2e job.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../../..");
const SCRIPT = path.join(HERE, "update-e2e-build.sh");
const linuxBins = () =>
  JSON.parse(fs.readFileSync(path.join(ROOT, "src-tauri/tauri.bundle-linux.conf.json"), "utf8"))
    .bundle.externalBin.map((p) => p.split("/").pop());
const components = () => JSON.parse(fs.readFileSync(path.join(ROOT, "release/components.json"), "utf8")).components;
const kindOf = (name) => {
  const c = components().find((x) => x.external_bin === `binaries/${name}`);
  return c ? { id: c.id, kind: c.build && c.build.kind } : null;
};

let dir;
beforeEach(() => { dir = fs.mkdtempSync(path.join(os.tmpdir(), "ue-plan-")); });
afterEach(() => { fs.rmSync(dir, { recursive: true, force: true }); });

function pkg(names) {
  fs.mkdirSync(path.join(dir, "usr", "bin"), { recursive: true });
  for (const n of names) fs.writeFileSync(path.join(dir, "usr", "bin", n), "#!/bin/sh\n");
}
function plan() {
  const r = spawnSync("bash", [SCRIPT, "--plan-sidecars", dir], { encoding: "utf8" });
  return { code: r.status, out: r.stdout, err: r.stderr };
}

describe("update-e2e-build.sh --plan-sidecars", () => {
  it("takes every sidecar the release package carries from the package", () => {
    pkg(linuxBins());
    const r = plan();
    expect(r.code).toBe(0);
    expect(r.out.trim().split("\n").sort()).toEqual(linuxBins().map((n) => `release ${n}`).sort());
  });

  it("takes a download component the release does not carry (the 0.6.1 agents) from the tree", () => {
    const downloads = linuxBins().filter((n) => (kindOf(n) || {}).kind === "download" && n !== "ipfs");
    expect(downloads.length).toBeGreaterThan(0);
    pkg(linuxBins().filter((n) => !downloads.includes(n)));
    const r = plan();
    expect(r.code).toBe(0);
    for (const n of downloads) expect(r.out).toContain(`tree ${n} ${kindOf(n).id}\n`);
    for (const n of linuxBins().filter((x) => !downloads.includes(x))) expect(r.out).toContain(`release ${n}\n`);
  });

  it("refuses a cargo-built sidecar the release does not carry, instead of building it", () => {
    const cargo = linuxBins().find((n) => (kindOf(n) || {}).kind === "cargo");
    expect(cargo).toBeTruthy();
    pkg(linuxBins().filter((n) => n !== cargo));
    const r = plan();
    expect(r.code).toBe(1);
    expect(r.err).toContain(`the pinned release has no usr/bin/${cargo}, and it is not a download component (cargo)`);
  });

  it("the overlays still bundle every sidecar the tree bundles", () => {
    const out = path.join(dir, "out");
    fs.mkdirSync(out);
    const r = spawnSync("bash", [SCRIPT, "--out", out, "--overlay-only"], { encoding: "utf8" });
    expect(r.status).toBe(0);
    const o = JSON.parse(fs.readFileSync(path.join(out, "overlay-to.json"), "utf8"));
    expect(o.bundle.externalBin.map((p) => p.split("/").pop()).sort()).toEqual(linuxBins().sort());
  });
});
