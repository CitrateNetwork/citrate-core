// created: 2026-11-30 | branch: feat/v60-l0-wp15c-remote-check
// author: Larry Klosowski (L0 lane, L0-WP15; Claude Opus 5.5)
// status: active
//
// L0-WP15 part 2 (lanes/L0_INTEGRATION_SEAMS 5): scripts/ci/remote-check.sh runs fmt, clippy and
// the lib tests of a PUSHED commit on a Linux build host, in a fresh directory per run, so a lane
// on the Mac checks Rust without running cargo there. GitHub CI stays the authority. These tests
// never reach a host: --print plans the run and prints what would be sent, and every case runs in a
// scratch clone with a bare "origin" on disk.
import { afterEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ROOT } from "../seams-snapshot.mjs";

const SCRIPT = join(ROOT, "scripts/ci/remote-check.sh");
// The toolchain of ci.yml's `rust (fmt, clippy, test, audit)` job: the gate remote-check predicts.
const CI = readFileSync(join(ROOT, ".github/workflows/ci.yml"), "utf8");
const RUST_JOB = (() => {
  const at = CI.indexOf("\n  rust:\n");
  const next = CI.slice(at + 1).search(/\n  [A-Za-z0-9_-]+:\s*\n/);
  return CI.slice(at, next < 0 ? undefined : at + 1 + next);
})();
const CI_TOOLCHAIN = (/toolchain: "(1\.\d+\.\d+)"/.exec(RUST_JOB) || [])[1];
const dirs = [];
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const git = (cwd, ...args) => {
  const r = spawnSync("git", args, { cwd, encoding: "utf8", env: { ...process.env, GIT_CONFIG_NOSYSTEM: "1" } });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout.trim();
};

/** A clone with a bare origin; the branch `feat/x` is pushed unless `pushed` is false. */
function repo({ pushed = true } = {}) {
  const base = mkdtempSync(join(tmpdir(), "remote-check-"));
  dirs.push(base);
  const origin = join(base, "origin.git");
  const work = join(base, "work");
  git(base, "init", "--quiet", "--bare", origin);
  git(base, "init", "--quiet", "-b", "feat/x", work);
  git(work, "config", "user.email", "t@example.invalid");
  git(work, "config", "user.name", "t");
  git(work, "config", "commit.gpgsign", "false");
  writeFileSync(join(work, "a.txt"), "a\n");
  git(work, "add", "a.txt");
  git(work, "commit", "--quiet", "-m", "one");
  git(work, "remote", "add", "origin", origin);
  if (pushed) git(work, "push", "--quiet", "origin", "feat/x");
  return work;
}

function run(cwd, args, env = {}) {
  // The scratch clones have no ci.yml: every run reads this repo's (the real rust-job toolchain).
  const withCi = args.includes("--ci") ? args : [...args, "--ci", join(ROOT, ".github/workflows/ci.yml")];
  const r = spawnSync("bash", [SCRIPT, ...withCi], {
    cwd,
    encoding: "utf8",
    env: { PATH: "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin", HOME: cwd, ...env },
  });
  return { out: (r.stdout ?? "") + (r.stderr ?? ""), code: r.status };
}

describe("L0-WP15: remote-check.sh", () => {
  it("refuses_dirty_tree: uncommitted changes are not what the host would test", () => {
    const w = repo();
    writeFileSync(join(w, "a.txt"), "changed\n");
    const r = run(w, ["--print"]);
    expect(r.code).toBe(2);
    expect(r.out).toMatch(/uncommitted changes/);
  });

  it("refuses an untracked file before planning a remote check", () => {
    const w = repo();
    writeFileSync(join(w, "untracked.txt"), "local-only\n");
    const r = run(w, ["--print"]);
    expect(r.code).toBe(2);
    expect(r.out).toMatch(/uncommitted changes/);
  });

  it("refuses a failed git status even when it prints no changes", () => {
    const w = repo();
    const bin = mkdtempSync(join(tmpdir(), "remote-check-git-fail-"));
    dirs.push(bin);
    const wrapper = join(bin, "git");
    writeFileSync(wrapper, '#!/bin/sh\nif [ "$1" = status ]; then exit 1; fi\nexec /usr/bin/git "$@"\n');
    chmodSync(wrapper, 0o755);
    const r = run(w, ["--print"], { PATH: `${bin}:/usr/bin:/bin:/usr/local/bin` });
    expect(r.code).toBe(2);
    expect(r.out).toMatch(/cannot check git status/);
  });

  it("refuses an unpushed head: the host fetches from GitHub, so it can only test what was pushed", () => {
    const w = repo({ pushed: false });
    const r = run(w, ["--print"]);
    expect(r.code).toBe(2);
    expect(r.out).toMatch(/is not pushed/);
  });

  it("uses_a_fresh_worktree_per_run: a new directory named after the commit and the run, removed at the end", () => {
    const w = repo();
    const sha = git(w, "rev-parse", "HEAD");
    const a = run(w, ["--print"]);
    const b = run(w, ["--print"]);
    expect(a.code).toBe(0);
    const dirOf = (out) => (/^dir: (\S+)$/m.exec(out) || [])[1];
    expect(dirOf(a.out)).toMatch(new RegExp(`^/root/swarm/remote-check/${sha.slice(0, 12)}-[0-9]+-[0-9a-f]{8}$`));
    expect(dirOf(a.out)).not.toBe(dirOf(b.out));
    expect(a.out).toMatch(/trap 'rm -rf -- "\$DIR"' EXIT/);
    expect(a.out).toMatch(/cargo "\+\$TC" fmt --all -- --check/);
    expect(a.out).toMatch(/cargo "\+\$TC" clippy --locked --all-targets -- -D warnings/);
    expect(a.out).toMatch(/cargo "\+\$1" test --locked --lib' _ "\$TC"/);
  });

  it("never_passes_secrets_on_argv: only the commit, the branch and the directory travel, and the host key is pinned", () => {
    const w = repo();
    const r = run(w, ["--print"], { GH_TOKEN: "ghp_SECRETVALUE", GITHUB_TOKEN: "ghs_SECRETVALUE", CITRATE_CHAIN_READ_TOKEN: "x-SECRETVALUE" });
    expect(r.code).toBe(0);
    expect(r.out).not.toMatch(/SECRETVALUE/);
    const argv = (/^ssh argv: (.*)$/m.exec(r.out) || [])[1] ?? "";
    expect(argv).toMatch(/-o BatchMode=yes/);
    expect(argv).toMatch(/-o StrictHostKeyChecking=yes/);
    expect(argv).not.toMatch(/TOKEN|SendEnv|-A\b/);
  });

  it("refuses a branch or host name that is not a plain name (nothing is interpolated into the remote shell)", () => {
    const w = repo();
    expect(run(w, ["--print", "--host", "h;id"]).code).toBe(2);
    expect(run(w, ["--print", "--branch", "x$(id)"]).code).toBe(2);
  });

  // Review R2b (#1513): the toolchain is ci.yml's rust job's, read at run time, and the host session
  // finds cargo (rustup's env) or stops with a clear reason instead of a false red.
  it("uses ci.yml's rust-job toolchain and preflights cargo on the host", () => {
    expect(CI_TOOLCHAIN).toMatch(/^1\.\d+\.\d+$/);
    const w = repo();
    const r = run(w, ["--print", "--ci", join(ROOT, ".github/workflows/ci.yml")]);
    expect(r.code).toBe(0);
    expect(r.out).toContain(`toolchain: ${CI_TOOLCHAIN} (ci.yml rust job)`);
    const argv = (/^ssh argv: (.*)$/m.exec(r.out) || [])[1] ?? "";
    expect(argv.endsWith(" " + CI_TOOLCHAIN)).toBe(true);
    expect(r.out).toMatch(/\. "\$HOME\/\.cargo\/env"/);
    expect(r.out).toMatch(/rustup run "\$TC" cargo --version/);
    expect(r.out).toMatch(/remote-check: no cargo \+\$TC on this host/);
    expect(r.out).toContain("lib tests only");
  });

  it("checks the run directory on the host before the cleanup trap can remove it", () => {
    const r = run(repo(), ["--print"]);
    const script = r.out.slice(r.out.indexOf("remote script:"));
    const guard = script.indexOf('[[ "$DIR" =~ ^/root/swarm/remote-check/');
    expect(guard).toBeGreaterThan(-1);
    expect(guard).toBeLessThan(script.indexOf("trap 'rm -rf -- \"$DIR\"' EXIT"));
  });
});
