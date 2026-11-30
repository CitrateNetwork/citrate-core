// created: 2026-11-30 | branch: feat/v60-l0-wp15-local-ci-no-cargo
// author: Larry Klosowski (L0 lane, L0-WP15; Claude Opus 5.5)
// status: active
//
// L0-WP15 (lanes/L0_INTEGRATION_SEAMS 5): scripts/ci/local-ci.sh never runs cargo on the Mac
// (owner rule: Rust builds only on the Linux build hosts). The script runs in a scratch copy of
// the repo with a fake `cargo` first on PATH, so no real cargo is ever started by this test, and
// UNAME_OVERRIDE picks the platform.
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ROOT } from "../seams-snapshot.mjs";

function run(uname) {
  const dir = mkdtempSync(join(tmpdir(), "local-ci-"));
  try {
    mkdirSync(join(dir, "scripts/ci"), { recursive: true });
    copyFileSync(join(ROOT, "scripts/ci/local-ci.sh"), join(dir, "scripts/ci/local-ci.sh"));
    writeFileSync(join(dir, "Cargo.toml"), "[workspace]\n");
    mkdirSync(join(dir, "bin"));
    const marker = join(dir, "cargo-ran");
    writeFileSync(join(dir, "bin/cargo"), `#!/bin/sh\necho "$@" > "${marker}"\nexit 0\n`);
    chmodSync(join(dir, "bin/cargo"), 0o755);
    const r = spawnSync("bash", [join(dir, "scripts/ci/local-ci.sh")], {
      cwd: dir,
      encoding: "utf8",
      env: { PATH: `${join(dir, "bin")}:/usr/bin:/bin`, HOME: dir, UNAME_OVERRIDE: uname },
    });
    return { out: r.stdout + r.stderr, code: r.status, cargoRan: existsSync(marker) };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

describe("L0-WP15: local-ci.sh and cargo", () => {
  it("darwin_skips_cargo: rust-clippy is a named skip that points at the build host", () => {
    const r = run("Darwin");
    expect(r.cargoRan).toBe(false);
    expect(r.out).toMatch(/rust-clippy\s+SKIP .*no cargo builds on the Mac/s);
    expect(r.code).toBe(0);
  });

  it("linux_runs_clippy: the same tree on Linux runs cargo clippy -D warnings", () => {
    const r = run("Linux");
    expect(r.cargoRan).toBe(true);
    expect(r.out).toMatch(/rust-clippy\s+PASS/);
  });
});
