// created: 2026-11-11 | branch: feat/053-release-local
// author: Larry Klosowski (MAC lane, CORE-053; Claude Opus 5.5)
// status: active
//
// scripts/release-local.sh: the release Mac's local release (owner decision 2026-11-11). These
// tests check its argument rules (--check-args, which stops before any signing, notarizing or
// publishing) and, in its source, the order and guards that matter: a rehearsal is only ever a
// draft prerelease, the update tarball is made from the stapled app, every signature is verified
// against the pinned key, and the built app is never run.
import { describe, expect, it, beforeEach, afterEach } from "vitest";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const script = path.join(here, "release-local.sh");
const conf = JSON.parse(fs.readFileSync(path.join(repo, "src-tauri/tauri.conf.json"), "utf8"));
const LINUX = ["Citrate-Core-linux-x86_64.AppImage", "Citrate-Core-linux-x86_64.deb", "Citrate-Core-linux-aarch64.AppImage", "Citrate-Core-linux-aarch64.deb"];
const WINDOWS_FILE = "Citrate-Core-windows-x86_64-setup.exe";
const WINDOWS_MANIFEST = `${WINDOWS_FILE}.provenance.json`;
const WINDOWS_ARTIFACT_ID = "123456789";
const HEAD = spawnSync("git", ["-C", repo, "rev-parse", "HEAD"], { encoding: "utf8", env: { ...process.env, GIT_MASTER: "1" } }).stdout.trim();
const BASH = process.platform === "win32" ? "C:\\Program Files\\Git\\bin\\bash.exe" : "bash";
const bashPath = (p) => (process.platform === "win32" ? p.replace(/^([A-Za-z]):/, (_, drive) => `/${drive.toLowerCase()}`).replaceAll("\\", "/") : p);

let dir;
beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "core053-release-local-"));
  fs.writeFileSync(
    path.join(dir, "bash-env"),
    'python3() { local a; local args=(); for a in "$@"; do args+=("${a//\\/c\\//C:\\/}"); done; python "${args[@]}"; }\nexport -f python3\n',
  );
  fs.mkdirSync(path.join(dir, "linux"));
  for (const f of LINUX) fs.writeFileSync(path.join(dir, "linux", f), "stand-in");
  fs.mkdirSync(path.join(dir, "windows"));
  const bytes = Buffer.from("unsigned NSIS installer");
  fs.writeFileSync(path.join(dir, "windows", WINDOWS_FILE), bytes);
  fs.writeFileSync(
    path.join(dir, "windows", WINDOWS_MANIFEST),
    `${JSON.stringify({ version: conf.version, commit: HEAD, runId: 987654321, runAttempt: 2, target: "x86_64-pc-windows-msvc", filename: WINDOWS_FILE, sha256: createHash("sha256").update(bytes).digest("hex"), stage: "pinned", sidecarsRun: "", unpinned: [] })}\n`,
  );
  fs.mkdirSync(path.join(dir, "Citrate Core.app"));
});
afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

const run = (args, env = {}) => {
  const r = spawnSync(BASH, [bashPath(script), "--check-args", ...args], {
    encoding: "utf8",
    env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")), RELEASE_NOTES: "", ...env },
  });
  return { code: r.status, out: r.stdout, err: r.stderr };
};
const base = () => ["--target", HEAD, "--linux-dir", path.join(dir, "linux"), "--out", path.join(dir, "out")];
const windows = () => ["--windows-dir", path.join(dir, "windows"), "--windows-artifact-id", WINDOWS_ARTIFACT_ID];
const linux = () => [...base(), ...windows()];

const extractShellFunction = (name) => {
  const source = fs.readFileSync(script, "utf8");
  const start = source.indexOf(`${name}() {`);
  const marker = `# end ${name}`;
  expect(start, `${name} function`).toBeGreaterThan(-1);
  if (start < 0) return "";
  const end = source.indexOf(marker, start);
  expect(end, `${name} end marker`).toBeGreaterThan(start);
  return end < 0 ? "" : source.slice(start, end);
};

const runTagFunction = (name, response, ghStatus, target = HEAD, responseOnStderr = false) => {
  const fn = extractShellFunction(name);
  if (!fn) return { status: null, stdout: "", stderr: "" };
  const work = fs.mkdtempSync(path.join(dir, `${name}.work-`));
  const fixture = path.join(work, "response");
  fs.writeFileSync(fixture, response);
  const harness = `set -euo pipefail
WORK=${JSON.stringify(bashPath(work))}
REPO_SLUG=CitrateNetwork/citrate-core
TAG=v9.9.9
TARGET_SHA=${target}
TAG_FIXTURE=${JSON.stringify(bashPath(fixture))}
GH_RESPONSE_ON_STDERR=${responseOnStderr ? 1 : 0}
die() { echo "release-local: REFUSED: $*" >&2; exit 23; }
gh() { printf '%s\n' "$*" >> "$WORK/gh-args"; if [ "$GH_RESPONSE_ON_STDERR" -eq 1 ]; then cat "$TAG_FIXTURE" >&2; else cat "$TAG_FIXTURE"; fi; return ${ghStatus}; }
${fn}
${name}
`;
  const result = spawnSync(BASH, ["-c", harness], {
    encoding: "utf8",
    env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")) },
  });
  return Object.assign(result, { work });
};

const runWindowsJobsParser = (response) => {
  const fn = extractShellFunction("validate_windows_smoke_jobs");
  if (!fn) return { status: null, stdout: "", stderr: "" };
  const fixture = path.join(dir, "windows-jobs.json");
  fs.writeFileSync(fixture, response);
  return spawnSync(BASH, ["-c", `${fn}\nvalidate_windows_smoke_jobs ${JSON.stringify(bashPath(fixture))}`], {
    encoding: "utf8",
    env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")) },
  });
};

const runWindowsPairValidation = (runId, runAttempt) => {
  const fn = extractShellFunction("validate_windows_pair");
  if (!fn) return { status: null, stdout: "", stderr: "" };
  const harness = `set -euo pipefail
WINDOWS_FILE=${JSON.stringify(WINDOWS_FILE)}
WINDOWS_MANIFEST=${JSON.stringify(WINDOWS_MANIFEST)}
WINDOWS_TARGET=x86_64-pc-windows-msvc
TARGET_SHA=${HEAD}
die() { echo "release-local: REFUSED: $*" >&2; exit 23; }
${fn}
validate_windows_pair ${JSON.stringify(bashPath(path.join(dir, "windows")))} ${conf.version} "authenticated Windows handoff" ${runId} ${runAttempt}
`;
  return spawnSync(BASH, ["-c", harness], {
    encoding: "utf8",
    env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")) },
  });
};

describe("release-local.sh help", () => {
  it("prints every current flag and a complete rehearsal invocation", () => {
    const r = spawnSync(BASH, [bashPath(script), "--help"], { encoding: "utf8" });
    expect(r.status, r.stderr).toBe(0);
    const flags = ["--version", "--target", "--linux-dir", "--windows-dir", "--windows-artifact-id", "--out", "--linux-arches", "--app", "--rehearsal", "--publish", "--ack-public-windows-installer", "--publish-target", "--cleanup", "--check-args", "--select-dmg", "--policy-min", "--help"];
    for (const flag of flags) expect(r.stdout, flag).toContain(flag);
    const lines = r.stdout.split(/\r?\n/);
    const start = lines.findIndex((line) => line.includes("scripts/release-local.sh --rehearsal"));
    expect(start).toBeGreaterThan(-1);
    const synopsis = lines.slice(start, lines.findIndex((line, index) => index > start && line.includes("A rehearsal"))).join(" ");
    for (const flag of ["--target", "--linux-dir", "--windows-dir", "--windows-artifact-id", "--out"]) {
      expect(synopsis, `rehearsal synopsis ${flag}`).toContain(flag);
    }
  });

  it("keeps the active runbook rehearsal shorthand complete", () => {
    const docs = fs.readFileSync(path.join(repo, "docs", "RELEASE.md"), "utf8");
    const command = /\*\*Rehearsal\*\* \(no release\): `([^`]+)`/.exec(docs);
    expect(command).not.toBeNull();
    for (const flag of ["--target", "--linux-dir", "--windows-dir", "--windows-artifact-id", "--out"]) {
      expect(command[1], flag).toContain(flag);
    }
  });
});

describe("release-local.sh GitHub tag binding", () => {
  it("delegates tag creation to publication and verifies the exact tag only after draft readback", () => {
    const source = fs.readFileSync(script, "utf8");
    const githubSection = source.indexOf("# ---- 7b. publish to GitHub");
    const preflight = source.indexOf("\nrequire_github_tag_absent\n", githubSection);
    const draftCreate = source.indexOf('gh release create "$TAG"', preflight);
    const draftVerify = source.indexOf("\nverify_github_draft_metadata\n", draftCreate);
    const assetReadback = source.indexOf('gh release view "$TAG" --repo "$REPO_SLUG" --json assets', draftVerify);
    const assetReadbackComplete = source.indexOf("the release holds every asset at its sha256", assetReadback);
    const secondAbsence = source.indexOf("\n  require_github_tag_absent\n", assetReadbackComplete);
    const publish = source.indexOf('gh release edit "$TAG" --repo "$REPO_SLUG" --draft=false --latest', secondAbsence);
    const tagVerify = source.indexOf("\n  verify_github_tag_target\n", publish);
    expect(githubSection).toBeGreaterThan(source.indexOf("# ---- 7a. publish to Spaces"));
    expect(preflight).toBeGreaterThan(githubSection);
    expect(preflight).toBeLessThan(draftCreate);
    expect(draftCreate).toBeLessThan(draftVerify);
    expect(draftVerify).toBeLessThan(assetReadback);
    expect(assetReadback).toBeLessThan(assetReadbackComplete);
    expect(assetReadbackComplete).toBeLessThan(secondAbsence);
    expect(secondAbsence).toBeLessThan(publish);
    expect(publish).toBeLessThan(tagVerify);
    expect(source).not.toMatch(/gh api(?:[^\n]*\\\n)*[^\n]*--method POST[^\n]*(?:git\/refs|refs\/tags)/);
    expect(source).not.toContain("create_github_lightweight_tag");
  });

  it("accepts only a 404 before creation, rejecting a stale lightweight tag and API failures", () => {
    const absent = runTagFunction("require_github_tag_absent", "gh: Not Found (HTTP 404)\n", 1, HEAD, true);
    expect(absent.status, absent.stderr).toBe(0);

    const stale = runTagFunction("require_github_tag_absent", `HTTP/2.0 200 OK\r\n\r\n${JSON.stringify({ ref: "refs/tags/v9.9.9", object: { type: "commit", sha: HEAD } })}\n`, 0);
    expect(stale.status).toBe(23);
    expect(stale.stderr).toMatch(/exact remote tag refs\/tags\/v9\.9\.9 already exists/);

    const failed = runTagFunction("require_github_tag_absent", "HTTP/2.0 500 Internal Server Error\r\n\r\n{}\n", 1);
    expect(failed.status).toBe(23);
    expect(failed.stderr).toMatch(/cannot verify.*HTTP 500/);
  }, 15_000);

  it("requires exactly one authenticated draft with the expected tag and target commit", () => {
    const correct = runTagFunction("verify_github_draft_metadata", JSON.stringify([[{ tag_name: "v9.9.9", draft: true, target_commitish: HEAD }]]), 0);
    expect(correct.status, correct.stderr).toBe(0);

    const mismatch = runTagFunction("verify_github_draft_metadata", JSON.stringify([[{ tag_name: "v9.9.9", draft: true, target_commitish: "a".repeat(40) }]]), 0);
    expect(mismatch.status).toBe(23);
    expect(mismatch.stderr).toMatch(/draft target_commitish .* expected/);

    const duplicate = runTagFunction("verify_github_draft_metadata", JSON.stringify([[{ tag_name: "v9.9.9", draft: true, target_commitish: HEAD }, { tag_name: "v9.9.9", draft: true, target_commitish: HEAD }]]), 0);
    expect(duplicate.status).toBe(23);
    expect(duplicate.stderr).toMatch(/exactly one draft.*found 2/);

    const missing = runTagFunction("verify_github_draft_metadata", JSON.stringify([[]]), 0);
    expect(missing.status).toBe(23);
    expect(missing.stderr).toMatch(/exactly one draft.*found 0/);

    const published = runTagFunction("verify_github_draft_metadata", JSON.stringify([[{ tag_name: "v9.9.9", draft: false, target_commitish: HEAD }]]), 0);
    expect(published.status).toBe(23);
    expect(published.stderr).toMatch(/draft state is [Ff]alse, expected true/);

    const failed = runTagFunction("verify_github_draft_metadata", "{}", 1);
    expect(failed.status).toBe(23);
    expect(failed.stderr).toMatch(/cannot list GitHub releases to verify draft/);
  }, 30_000);

  it("accepts the publication-created lightweight commit tag only when it is bound to TARGET_SHA", () => {
    const correct = runTagFunction("verify_github_tag_target", JSON.stringify({ ref: "refs/tags/v9.9.9", object: { type: "commit", sha: HEAD } }), 0);
    expect(correct.status, correct.stderr).toBe(0);

    const annotated = runTagFunction("verify_github_tag_target", JSON.stringify({ ref: "refs/tags/v9.9.9", object: { type: "tag", sha: "b".repeat(40) } }), 0);
    expect(annotated.status).toBe(23);
    expect(annotated.stderr).toMatch(/resolves to tag, expected a lightweight commit ref/);

    const wrong = runTagFunction("verify_github_tag_target", JSON.stringify({ ref: "refs/tags/v9.9.9", object: { type: "commit", sha: "a".repeat(40) } }), 0);
    expect(wrong.status).toBe(23);
    expect(wrong.stderr).toMatch(/does not match --target/);

    const failed = runTagFunction("verify_github_tag_target", "{}", 1);
    expect(failed.status).toBe(23);
    expect(failed.stderr).toMatch(/cannot resolve created remote tag/);
  }, 15_000);

  it("keeps rehearsals tagless and cleanup verifies both release and exact tag absence", () => {
    const source = fs.readFileSync(script, "utf8");
    const publish = source.indexOf('gh release edit "$TAG" --repo "$REPO_SLUG" --draft=false --latest');
    const realOnly = source.lastIndexOf('if [ "$REHEARSAL" -eq 0 ]; then', publish);
    const cleanup = source.indexOf('gh release delete "$TAG" --repo "$REPO_SLUG" --yes', publish);
    const realBlock = source.slice(realOnly, cleanup);
    expect(realBlock).toContain("verify_github_tag_target");
    expect(realBlock).toContain("require_github_tag_absent");
    expect(realBlock.indexOf("require_github_tag_absent")).toBeLessThan(realBlock.indexOf('gh release edit "$TAG"'));
    expect(realBlock.indexOf('gh release edit "$TAG"')).toBeLessThan(realBlock.indexOf("verify_github_tag_target"));
    expect(source).not.toContain("--cleanup-tag");
    expect(source.indexOf("\n  require_github_release_absent\n", cleanup)).toBeGreaterThan(cleanup);
    expect(source.indexOf("\n  require_github_tag_absent\n", cleanup)).toBeGreaterThan(cleanup);
  });

  it("cleanup accepts only authenticated release absence", () => {
    const absent = runTagFunction("require_github_release_absent", JSON.stringify([[]]), 0);
    expect(absent.status, absent.stderr).toBe(0);

    const remains = runTagFunction("require_github_release_absent", JSON.stringify([[{ tag_name: "v9.9.9", draft: true, target_commitish: HEAD }]]), 0);
    expect(remains.status).toBe(23);
    expect(remains.stderr).toMatch(/release v9\.9\.9 still exists/);

    const failed = runTagFunction("require_github_release_absent", "{}", 1);
    expect(failed.status).toBe(23);
    expect(failed.stderr).toMatch(/cannot list GitHub releases to verify deletion/);
  }, 15_000);
});

describe("release-local.sh arguments (--check-args)", () => {
  it("a real release takes the app's own version and is the latest release", () => {
    const r = run(["--version", conf.version, ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain(`tag v${conf.version}, latest release`);
  });

  it("a rehearsal takes a throwaway version and an app, and is a draft prerelease", () => {
    const r = run(["--rehearsal", "--version", "0.0.53", "--app", path.join(dir, "Citrate Core.app"), ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toMatch(/tag rehearsal-0\.0\.53, draft prerelease/);
  });

  it("--linux-arches x86_64 ships Linux x86_64 only, and the feed does not list linux-aarch64 (owner 2026-11-12)", () => {
    for (const f of LINUX.filter((f) => f.includes("aarch64"))) fs.rmSync(path.join(dir, "linux", f));
    const r = run(["--version", conf.version, "--linux-arches", "x86_64", ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("Linux x86_64 only; the feed does not list linux-aarch64 or linux-aarch64-deb");
  });

  it("without --linux-arches every Linux arch is required (the default is unchanged)", () => {
    const r = run(["--version", conf.version, ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("Linux x86_64 aarch64");
    expect(r.out).toContain(`Windows x86_64: ${WINDOWS_FILE} from ${HEAD}`);
  });

  // L0-WP23 (E14.6): Windows joins the feed only when the release names it (--windows-dir); the
  // lead decision of 2026-11-30 keeps it out until the Authenticode certificate exists (REL-5).
  it("windows_dir_check_args: --windows-dir adds windows-x86_64; without it the feed has no Windows entry", () => {
    const off = run(["--version", conf.version, ...base()]);
    expect(off.code, off.err).toBe(0);
    expect(off.out).toContain("Windows: not in the feed");
    fs.mkdirSync(path.join(dir, "win"));
    const missing = run(["--version", conf.version, ...base(), "--windows-dir", path.join(dir, "win"), "--windows-artifact-id", WINDOWS_ARTIFACT_ID]);
    expect(missing.code).not.toBe(0);
    expect(missing.err + missing.out).toMatch(/no .*Citrate-Core-windows-x86_64-setup\.exe/);
    const on = run(["--version", conf.version, ...base(), ...windows()]);
    expect(on.code, on.err).toBe(0);
    expect(on.out).toContain("Windows x86_64 in the feed (windows-x86_64)");
  });

  it("signs, checks and ships the Windows update file with the others", () => {
    const src = fs.readFileSync(script, "utf8");
    expect(src).toContain('for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do rm -f "$OUT/$f.sig"; done');
    expect(src).toMatch(/minisign -V -q -P "\$PUBKEY" -m "\$OUT\/\$f"/);
    expect(src).toContain('cp "$WINDOWS_SOURCE/$WINDOWS_FILE" "$OUT/$WINDOWS_FILE"');
  });

  const refusals = [
    ["a version that is not x.y.z", () => ["--version", "0.5.3-rc.1", ...linux()], /x\.y\.z/],
    ["a real release whose version is not the app's", () => ["--version", "9.9.9", ...linux()], /not tauri\.conf\.json/],
    ["a real release with --app", () => ["--version", conf.version, "--app", path.join(dir, "Citrate Core.app"), ...linux()], /rehearsal/],
    ["--cleanup on a real release", () => ["--version", conf.version, "--cleanup", ...linux()], /rehearsal draft only/],
    ["a rehearsal without an app", () => ["--rehearsal", "--version", "0.0.53", ...linux()], /--app/],
    ["a rehearsal on the app's own version", () => ["--rehearsal", "--version", conf.version, "--app", path.join(dir, "Citrate Core.app"), ...linux()], /throwaway version/],
    ["a missing Linux update file", () => { fs.rmSync(path.join(dir, "linux", LINUX[3])); return ["--version", conf.version, ...linux()]; }, /no .*linux-aarch64\.deb/],
    ["an unknown Linux arch", () => ["--version", conf.version, "--linux-arches", "x86_64,riscv64", ...linux()], /--linux-arches.*riscv64/],
    ["no Linux arch", () => ["--version", conf.version, "--linux-arches", "", ...linux()], /--linux-arches/],
    ["--linux-arches x86_64 with an x86_64 file missing", () => { fs.rmSync(path.join(dir, "linux", LINUX[1])); return ["--version", conf.version, "--linux-arches", "x86_64", ...linux()]; }, /no .*linux-x86_64\.deb/],
    ["no --out", () => ["--version", conf.version, "--linux-dir", path.join(dir, "linux")], /--out/],
    ["no --windows-dir", () => ["--version", conf.version, "--target", HEAD, "--linux-dir", path.join(dir, "linux"), "--windows-artifact-id", WINDOWS_ARTIFACT_ID, "--out", path.join(dir, "out")], /--windows-dir/],
    ["no --windows-artifact-id", () => ["--version", conf.version, "--target", HEAD, "--linux-dir", path.join(dir, "linux"), "--windows-dir", path.join(dir, "windows"), "--out", path.join(dir, "out")], /--windows-artifact-id/],
    ["a non-numeric --windows-artifact-id", () => { const args = ["--version", conf.version, ...linux()]; args[args.indexOf("--windows-artifact-id") + 1] = "artifact-123"; return args; }, /--windows-artifact-id must be digits/],
  ];
  for (const [what, args, msg] of refusals) {
    it(`refuses ${what}`, () => {
      const r = run(args());
      expect(r.code).not.toBe(0);
      expect(r.err).toMatch(msg);
    });
  }
});

describe("release-local.sh Windows handoff validation (--check-args)", () => {
  const manifestPath = () => path.join(dir, "windows", WINDOWS_MANIFEST);
  const installerPath = () => path.join(dir, "windows", WINDOWS_FILE);
  const rewrite = (change) => {
    const doc = JSON.parse(fs.readFileSync(manifestPath(), "utf8"));
    change(doc);
    fs.writeFileSync(manifestPath(), JSON.stringify(doc));
  };

  it("accepts the exact nonempty EXE and ten-field manifest bound to version, commit, run attempt, target, filename, bytes, pinned stage and no reused or unpinned sidecars", () => {
    const r = run(["--version", conf.version, ...linux()]);
    expect(r.code, r.err).toBe(0);
  });

  it("validates a rehearsal handoff structurally but defers its packaged-app version until the actual ceremony", () => {
    const before = fs.readFileSync(manifestPath(), "utf8");
    const r = run(["--rehearsal", "--version", "0.0.53", "--app", path.join(dir, "Citrate Core.app"), ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("Windows manifest version validation deferred until the rehearsal app version is read");
    expect(fs.readFileSync(manifestPath(), "utf8")).toBe(before);
  });

  it.runIf(process.platform !== "win32")("rejects symlink installer and manifest inputs", () => {
    const realInstaller = path.join(dir, "real-installer.exe");
    fs.renameSync(installerPath(), realInstaller);
    fs.symlinkSync(realInstaller, installerPath());
    const r = run(["--version", conf.version, ...linux()]);
    expect(r.code).not.toBe(0);
    expect(r.err).toMatch(/must not be a symlink/);
  });

  const invalid = [
    ["missing installer", () => fs.rmSync(installerPath()), /no nonempty .*Citrate-Core-windows-x86_64-setup\.exe/],
    ["empty installer", () => fs.writeFileSync(installerPath(), ""), /no nonempty .*Citrate-Core-windows-x86_64-setup\.exe/],
    ["missing manifest", () => fs.rmSync(manifestPath()), /no .*\.provenance\.json/],
    ["wrong version", () => rewrite((d) => (d.version = "9.9.9")), /manifest version 9\.9\.9, expected/],
    ["abbreviated commit", () => rewrite((d) => (d.commit = HEAD.slice(0, 12))), /manifest commit must be a full 40-character SHA/],
    ["wrong commit", () => rewrite((d) => (d.commit = "a".repeat(40))), /manifest commit .* expected/],
    ["non-integer run id", () => rewrite((d) => (d.runId = "987654321")), /manifest runId must be a positive integer/],
    ["boolean run id", () => rewrite((d) => (d.runId = true)), /manifest runId must be a positive integer/],
    ["zero run id", () => rewrite((d) => (d.runId = 0)), /manifest runId must be a positive integer/],
    ["non-integer run attempt", () => rewrite((d) => (d.runAttempt = "2")), /manifest runAttempt must be a positive integer/],
    ["boolean run attempt", () => rewrite((d) => (d.runAttempt = true)), /manifest runAttempt must be a positive integer/],
    ["zero run attempt", () => rewrite((d) => (d.runAttempt = 0)), /manifest runAttempt must be a positive integer/],
    ["wrong target", () => rewrite((d) => (d.target = "aarch64-pc-windows-msvc")), /manifest target .* expected x86_64-pc-windows-msvc/],
    ["wrong filename", () => rewrite((d) => (d.filename = "other.exe")), /manifest filename .* expected Citrate-Core-windows-x86_64-setup\.exe/],
    ["wrong SHA-256", () => rewrite((d) => (d.sha256 = "0".repeat(64))), /manifest SHA-256 .* does not match/],
    ["extra manifest field", () => rewrite((d) => (d.unreviewed = true)), /manifest fields must be exactly version, commit, runId, runAttempt, target, filename, sha256, stage, sidecarsRun, unpinned/],
    // REVIEWER-4 on #1605: a dry_run_stage=build probe (or a run that reused another run's
    // sidecars, or bundled sidecars with no Windows pin) at TARGET is never a release candidate.
    ["missing stage", () => rewrite((d) => delete d.stage), /manifest fields must be exactly/],
    ["build-stage probe", () => rewrite((d) => (d.stage = "build")), /manifest stage 'build', expected 'pinned'/],
    ["non-string stage", () => rewrite((d) => (d.stage = ["pinned"])), /manifest stage \['pinned'\], expected 'pinned'/],
    ["reused sidecar run", () => rewrite((d) => (d.sidecarsRun = "123456")), /manifest sidecarsRun must be empty/],
    ["non-string sidecar run", () => rewrite((d) => (d.sidecarsRun = 0)), /manifest sidecarsRun must be empty/],
    ["unpinned sidecars", () => rewrite((d) => (d.unpinned = ["citrate-node"])), /manifest lists unpinned sidecars: citrate-node/],
    ["non-array unpinned", () => rewrite((d) => (d.unpinned = "")), /manifest unpinned must be an empty list/],
  ];
  for (const [what, breakIt, message] of invalid) {
    it(`refuses a ${what} before leaving argument checks`, () => {
      breakIt();
      const r = run(["--version", conf.version, ...linux()]);
      expect(r.code).not.toBe(0);
      expect(r.err).toMatch(message);
    });
  }
});

describe("release-local.sh public Windows installer acknowledgment", () => {
  it("requires the owner acknowledgment for every publish path", () => {
    const r = run(["--version", conf.version, "--publish", ...linux()]);
    expect(r.code).not.toBe(0);
    expect(r.err).toMatch(/--ack-public-windows-installer/);
  });

  it("rejects the acknowledgment when not publishing", () => {
    const r = run(["--version", conf.version, "--ack-public-windows-installer", ...linux()]);
    expect(r.code).not.toBe(0);
    expect(r.err).toMatch(/only valid with --publish/);
  });

  it("accepts an acknowledged publish argument set and states that updater URLs expose the complete installer", () => {
    // At 0.6.0+ a release publishes only from a stage with the feed's PQ signatures (G-SS1), so the
    // acknowledged publish argument set is the from-stage one.
    fs.mkdirSync(path.join(dir, "pq"), { recursive: true });
    const r = run(["--version", conf.version, "--from-stage", "--pq-dir", path.join(dir, "pq"), "--publish", "--ack-public-windows-installer", ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("owner acknowledged that public Windows updater URLs expose the complete NSIS installer");
  });
});

describe("release-local.sh source", () => {
  // The commands only: comment lines (the header describes the steps too) are left out.
  const src = fs.readFileSync(script, "utf8").split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
  const at = (s) => {
    const i = src.indexOf(s);
    expect(i, s).toBeGreaterThan(-1);
    return i;
  };

  it("stages the skills bundle pinned in runtime-deps.sha256, the asset release.yml stages (#737)", () => {
    // The old skills-bundle.tar.gz (ea95d49d, 240 skills) is refused by skills.lock and has no pin.
    expect(src).not.toMatch(/-p skills-bundle\.tar\.gz/);
    const sed = /SKILLS_ASSET="\$\(sed -n '([^']+)' "\$ROOT\/src-tauri\/runtime-deps\.sha256"\)"/.exec(src);
    expect(sed, "SKILLS_ASSET is read from runtime-deps.sha256").not.toBeNull();
    const r = spawnSync(BASH, ["-c", 'sed -n "$1" "$2"', "release-local-test", sed[1], path.join(repo, "src-tauri/runtime-deps.sha256")], { encoding: "utf8" });
    const asset = r.stdout.trim();
    expect(asset).toMatch(/^skills-bundle-[0-9a-f]{12}\.tar\.gz$/);
    const wf = fs.readFileSync(path.join(repo, ".github/workflows/release.yml"), "utf8");
    expect(wf).toContain(`ASSETS=(${asset})`);
    expect(at('gh release download runtime-deps -p "$SKILLS_ASSET"')).toBeLessThan(at('verify-runtime-deps.sh src-tauri/runtime-deps.sha256 "$WORK/runtime-deps" "$SKILLS_ASSET"'));
    expect(src).toContain('from-tarball "$WORK/runtime-deps/$SKILLS_ASSET"');
  });

  it("a rehearsal is created only as a draft prerelease that cannot be latest", () => {
    expect(src).toMatch(/gh release create "\$TAG" "\$\{ASSETS\[@\]\}" --repo "\$REPO_SLUG" --draft --prerelease --latest=false/);
    expect(src.match(/gh release create/g)).toHaveLength(2);
  });

  it("the real release becomes latest only by the post-verify flip, and is checked anonymously through the fallback feed 0.5.2 reads", () => {
    expect(src).not.toMatch(/gh release create[^\n]*--latest \\\n/);
    expect(src).toContain('gh release edit "$TAG" --repo "$REPO_SLUG" --draft=false --latest');
    expect(src).toContain("releases/latest/download/latest.json");
  });

  it("notarizes, then staples, then makes the update tarball from the stapled app, then signs", () => {
    expect(at("notarytool submit")).toBeLessThan(at('xcrun stapler staple "$APP"'));
    expect(at('xcrun stapler staple "$APP"')).toBeLessThan(at("-czf \"$OUT/Citrate-Core.app.tar.gz\""));
    expect(at("-czf \"$OUT/Citrate-Core.app.tar.gz\"")).toBeLessThan(at("tauri signer sign"));
    expect(src).toContain('[ "$status" = "Accepted" ]');
    expect(src).toContain("source=Notarized Developer ID");
  });

  it("re-signs as release.yml does: sidecars with entitlements-sidecar.plist, the app with entitlements.plist, then checks (L0-REQ-1 part 2)", () => {
    // 0.6.0 RC1 signed DMG (macos-acceptance run 49007412994): every sidecar held the microphone.
    expect(src).toContain('MAC_OVERLAY="$ROOT/src-tauri/tauri.bundle-lite.conf.json"');
    expect(src).toContain('"$ROOT/scripts/macos-sidecar-entitlements.sh" resign "$APP" "$IDENTITY" "$MAC_OVERLAY"');
    expect(src).toContain('"$ROOT/scripts/macos-sidecar-entitlements.sh" check "$APP" "$MAC_OVERLAY"');
    // the overlay is the one the build used, and release.yml re-signs with the same one
    expect(at("--config src-tauri/tauri.bundle-lite.conf.json")).toBeGreaterThan(-1);
    const wf = fs.readFileSync(path.join(repo, ".github/workflows/release.yml"), "utf8");
    expect(wf).toContain('scripts/macos-sidecar-entitlements.sh resign "${app[0]}" "$APPLE_SIGNING_IDENTITY" src-tauri/tauri.bundle-lite.conf.json');
    // after the build (both the built app and the rehearsal's --deep signing), before any notarization
    const calls = [...src.matchAll(/^\s*resign_and_check_app\s*$/gm)].map((m) => m.index);
    expect(calls).toHaveLength(2);
    expect(calls[0]).toBeGreaterThan(at("npx --no-install tauri build"));
    expect(calls[1]).toBeGreaterThan(at('codesign --force --deep --options runtime --timestamp --sign "$IDENTITY" "$APP"'));
    for (const c of calls) expect(c).toBeLessThan(at("notarytool submit"));
    for (const c of calls) expect(c).toBeLessThan(at('notarize "$WORK/app-notarize.zip"'));
  });

  it("notarizes and staples the APP, rebuilds the DMG around it, then notarizes and staples the DMG (as release.yml)", () => {
    // 0.6.0 RC1 signed DMG: the app inside the DMG had no ticket (notarization.staple failed).
    const order = [
      'ditto -c -k --keepParent "$APP" "$WORK/app-notarize.zip"',
      'notarize "$WORK/app-notarize.zip" "$WORK/notary-app.json"',
      'xcrun stapler staple "$APP"',
      'xcrun stapler validate "$APP"',
      '"$ROOT/scripts/macos-sidecar-entitlements.sh" dmg-replace "$WORK/app.dmg" "$APP" "$IDENTITY"',
      'check_dmg_version "$WORK/app.dmg"\nsay "2/7 notarizing the DMG',
      'notarize "$WORK/app.dmg" "$WORK/notary.json"',
      'xcrun stapler staple "$WORK/app.dmg"',
      'xcrun stapler validate "$WORK/app.dmg"',
      'cp "$WORK/app.dmg" "$OUT/Citrate-Core_${VERSION}_aarch64.dmg"',
    ].map(at);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
    // one submission each: the app's zip and the DMG, through the one helper
    expect(src.match(/xcrun notarytool submit/g)).toHaveLength(1);
    expect(src.match(/^\s*notarize "/gm)).toHaveLength(2);
    // a rehearsal's DMG is rebuilt the same way, with the app at the volume root (check_dmg_version reads it there)
    expect(src).toContain('ditto "$APP" "$WORK/dmg-src/$APP_NAME"');
    expect(src).toContain('hdiutil create -quiet -volname "Citrate Core" -srcfolder "$WORK/dmg-src" -ov -format UDZO "$WORK/app.dmg"');
    expect(src).not.toContain('-srcfolder "$APP"');
  });

  it("notarize requires Accepted and names the file it refused (bash 3.2, set -u)", () => {
    const fn = /\nnotarize\(\) \{\n[\s\S]*?\n\}\n/.exec(src);
    expect(fn, "notarize() in release-local.sh").not.toBeNull();
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "rl-notarize-"));
    try {
      fs.writeFileSync(path.join(dir, "xcrun"), '#!/usr/bin/env bash\nprintf \'{"id":"x","status":"%s"}\\n\' "$FAKE_STATUS"\n', { mode: 0o755 });
      const run = (status) => spawnSync(BASH, ["-c", `set -euo pipefail\ndie() { echo "DIE $*" >&2; exit 9; }\nNOTARY_PROFILE=p\n${fn[0]}\nnotarize "$1" "$2"\necho done`,
        "t", path.join(dir, "app.dmg"), path.join(dir, "n.json")], { encoding: "utf8", env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, FAKE_STATUS: status } });
      const ok = run("Accepted");
      expect(ok.status, ok.stderr).toBe(0);
      expect(ok.stdout.trim()).toBe("done");
      expect(JSON.parse(fs.readFileSync(path.join(dir, "n.json"), "utf8")).status).toBe("Accepted");
      for (const bad of ["Invalid", "In Progress", ""]) {
        const r = run(bad);
        expect(r.status, bad).toBe(9);
        expect(r.stderr).toContain(`notarization status '${bad}' for app.dmg`);
      }
    } finally { fs.rmSync(dir, { recursive: true, force: true }); }
  });

  it("release.yml's dry run puts the re-signed app into the DMG the unsigned smoke accepts", () => {
    const wf = fs.readFileSync(path.join(repo, ".github/workflows/release.yml"), "utf8");
    const start = wf.indexOf("- name: Build the bundle unsigned (dry run)");
    expect(start).toBeGreaterThan(0);
    const step = wf.slice(start, wf.indexOf("\n      - name:", start + 10));
    const i = (s) => { const k = step.indexOf(s); expect(k, s).toBeGreaterThan(-1); return k; };
    expect(i('macos-sidecar-entitlements.sh resign "${app[0]}" -')).toBeLessThan(i('macos-sidecar-entitlements.sh check "${app[0]}"'));
    expect(i('macos-sidecar-entitlements.sh check "${app[0]}"')).toBeLessThan(i('macos-sidecar-entitlements.sh dmg-replace "${dmg[0]}" "${app[0]}" -'));
    expect(i('macos-sidecar-entitlements.sh dmg-replace "${dmg[0]}" "${app[0]}" -')).toBeLessThan(i('cp "${dmg[0]}" "out-unsigned/'));
  });

  it("verifies every signature against the pinned updater key, and points latest.json at the release", () => {
    expect(src).toMatch(/minisign -V -q -P "\$PUBKEY"/);
    expect(src).toContain("['plugins']['updater']['pubkey']");
    expect(src).toContain('base64.b64decode(sys.argv[1])');
    expect(src).toContain('"$V052_UPDATER_PUBKEY")"');
    expect(src).toContain('BASE_URL="https://github.com/$REPO_SLUG/releases/download/$TAG"');
    // The platform keys are the 0.5.2 feed's: darwin-aarch64, then linux-<arch> and linux-<arch>-deb per shipped arch.
    expect(src).toContain("PLATFORMS=(darwin-aarch64)");
    expect(src).toContain('PLATFORMS+=(windows-x86_64)');
    expect(src).toContain('PLATFORMS+=("linux-$a" "linux-$a-deb")');
    expect(src).toContain('LINUX_FILES+=("Citrate-Core-linux-$a.AppImage" "Citrate-Core-linux-$a.deb")');
  });

  it("copies the validated Windows EXE once, then signs and verifies only that output path", () => {
    const copy = 'cp "$WINDOWS_SOURCE/$WINDOWS_FILE" "$OUT/$WINDOWS_FILE"';
    expect(src.split(copy)).toHaveLength(2);
    const sign = 'for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do sign_update_file "$OUT/$f"; done';
    expect(src).toContain(sign);
    expect(src).toContain('minisign -V -q -P "$PUBKEY" -m "$OUT/$WINDOWS_FILE"');
    expect(src.indexOf(copy)).toBeLessThan(src.indexOf(sign));
  });

  it("authenticates the artifact and checkout before build or updater-key access", () => {
    const checkout = at('ACTUAL_HEAD="$(GIT_MASTER=1 git -C "$ROOT" rev-parse HEAD)"');
    const artifact = at('"repos/$REPO_SLUG/actions/artifacts/$WINDOWS_ARTIFACT_ID" > "$ARTIFACT_JSON"');
    const run = at('"repos/$REPO_SLUG/actions/runs/$WINDOWS_RUN_ID" > "$RUN_JSON"');
    const runIdentity = at('die "GitHub Actions run $WINDOWS_RUN_ID failed identity validation"');
    const jobs = at('"repos/$REPO_SLUG/actions/runs/$WINDOWS_RUN_ID/attempts/$WINDOWS_RUN_ATTEMPT/jobs?per_page=100" > "$JOBS_JSON"');
    const archive = at('GITHUB_API_TOKEN="$(gh auth token)"');
    const download = at('STORAGE_CODE="$({');
    const key = at('[ -f "$KEY_FILE" ]');
    const build = at("tauri build");
    expect(src).toContain('GIT_MASTER=1 git -C "$ROOT" diff --quiet');
    expect(src).toContain('GIT_MASTER=1 git -C "$ROOT" diff --cached --quiet');
    expect(src).toContain('workflow path must be .github/workflows/release-windows.yml');
    expect(src).toContain('artifact digest must be sha256:');
    const artifactFlow = src.slice(at('ARTIFACT_JSON="$WORK/windows-artifact.json"'), at("require_github_tag_absent()"));
    expect(artifactFlow.match(/X-GitHub-Api-Version: 2026-03-10/g)).toHaveLength(4);
    expect(src).not.toMatch(/gh api[^\n]*(?:\\\n[^\n]*)*\s-L\b/);
    expect(src).toContain('GITHUB_API_TOKEN="$(gh auth token)"');
    expect(src).toContain("Authorization: Bearer %s");
    expect(src).toContain('[ "$WINDOWS_ARCHIVE_API_CODE" = "302" ]');
    expect(src).toContain('parsed.scheme != "https"');
    expect(src).toContain('host.endswith(".blob.core.windows.net")');
    expect(src).toContain('host == "results-receiver.actions.githubusercontent.com"');
    const tokenUnset = at("unset GITHUB_API_TOKEN");
    const storageDownload = download;
    expect(tokenUnset).toBeLessThan(storageDownload);
    const storageBlock = src.slice(storageDownload, at("unset WINDOWS_ARCHIVE_URL"));
    expect(storageBlock).not.toMatch(/Authorization|GITHUB_API_TOKEN|api\.github\.com/);
    expect(checkout).toBeLessThan(artifact);
    expect(artifact).toBeLessThan(run);
    expect(run).toBeLessThan(runIdentity);
    expect(runIdentity).toBeLessThan(jobs);
    expect(jobs).toBeLessThan(archive);
    expect(archive).toBeLessThan(download);
    expect(download).toBeLessThan(key);
    expect(checkout).toBeLessThan(build);
  });

  it("uses the validated run attempt and paginated endpoint for the executable Windows smoke parser", () => {
    const runValidation = src.slice(
      at('python3 - "$RUN_JSON" "$WINDOWS_RUN_ID" "$TARGET_SHA" "$REPO_SLUG" "$WORK/windows-run-attempt"'),
      at('WINDOWS_RUN_ATTEMPT="$(sed -n \'1p\' "$WORK/windows-run-attempt")"'),
    );
    expect(runValidation).toContain('run_attempt = doc.get("run_attempt")');
    expect(runValidation).toContain('isinstance(run_attempt, bool)');
    expect(runValidation).toContain('not isinstance(run_attempt, int)');
    expect(runValidation).toContain('run_attempt < 1');

    const jobsFlow = src.slice(at('JOBS_JSON="$WORK/windows-run-jobs.json"'), at('WINDOWS_ARCHIVE_HEADERS="$WORK/windows-artifact-archive.headers"'));
    expect(jobsFlow).toContain("gh api --paginate --slurp -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10'");
    expect(jobsFlow).toContain('repos/$REPO_SLUG/actions/runs/$WINDOWS_RUN_ID/attempts/$WINDOWS_RUN_ATTEMPT/jobs?per_page=100');
    expect(jobsFlow).toContain('validate_windows_smoke_jobs "$JOBS_JSON" ||');
    expect(src).toContain('validate_windows_pair "$WINDOWS_SOURCE" "$APP_VERSION" "authenticated Windows handoff" "$WINDOWS_RUN_ID" "$WINDOWS_RUN_ATTEMPT"');
    expect(src).toContain('Windows provenance manifest runId {doc[\'runId\']}, expected {expected_run_id}');
    expect(src).toContain('Windows provenance manifest runAttempt {doc[\'runAttempt\']}, expected {expected_run_attempt}');
  });

  it("uses a private authenticated snapshot and reverifies the immutable Windows bytes at each boundary", () => {
    expect(src).toContain("umask 077");
    expect(src).toContain('WINDOWS_SOURCE="$WORK/windows-authenticated"');
    expect(src).toContain('cmp -s "$WINDOWS_DIR/$WINDOWS_FILE" "$WINDOWS_SOURCE/$WINDOWS_FILE"');
    expect(src).toContain('cmp -s "$WINDOWS_DIR/$WINDOWS_MANIFEST" "$WINDOWS_SOURCE/$WINDOWS_MANIFEST"');
    const copy = at('cp "$WINDOWS_SOURCE/$WINDOWS_FILE" "$OUT/$WINDOWS_FILE"');
    const beforeSign = at('verify_windows_output "before updater-key access"');
    const sign = at('for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do sign_update_file "$OUT/$f"; done');
    const beforeSums = at('verify_windows_ready "before checksums"');
    const sums = at('say "6/7 SHA256SUMS"');
    const beforePublish = at('verify_windows_ready "before publication"');
    expect(copy).toBeLessThan(beforeSign);
    expect(beforeSign).toBeLessThan(sign);
    expect(sign).toBeLessThan(beforeSums);
    expect(beforeSums).toBeLessThan(sums);
    expect(sums).toBeLessThan(beforePublish);
  });

  it("includes Windows in feed, checksums, release assets, and Spaces sets only through the opt-in signed files", () => {
    expect(src).toContain("PLATFORMS=(darwin-aarch64)");
    expect(src).toContain('PLATFORMS+=(windows-x86_64)');
    expect(src).toContain('SIGNED_FILES=("${LINUX_FILES[@]}" ${WIN_FILES[@]+"${WIN_FILES[@]}"})');
    expect(src).toMatch(/shasum -a 256[^\n]*"\$\{SIGNED_FILES\[@\]\}"/);
    expect(src).toContain('for f in "${SIGNED_FILES[@]}"; do ASSETS+=("$OUT/$f" "$OUT/$f.sig"); done');
    expect(src).toContain('for f in "${SIGNED_FILES[@]}"; do UPDATER_FILES+=("$f" "$f.sig"); done');
    expect(src).toContain('INSTALLERS=("Citrate-Core_${VERSION}_aarch64.dmg" "${SIGNED_FILES[@]}")');
    expect(src).toContain('put_object "$UPD_PREFIX/v$VERSION/$n" "$f" public-read');
    expect(src).toContain('put_object "$UPD_PREFIX/latest.json" "$OUT/latest.json" public-read');
    expect(src).toContain('gh release view "$TAG" --repo "$REPO_SLUG"');
  });

  it("checks the live feed is older before real publication and retains duplicate, version-prefix, and read-back guards", () => {
    const monotonic = at('live feed version $LIVE_VERSION is not older than release $VERSION');
    expect(src).toContain('LIVE_FEED_URL="$CDN_PUBLIC/$UPD_PREFIX/latest.json"');
    expect(src).toContain('LIVE_FEED_URL="https://github.com/$REPO_SLUG/releases/latest/download/latest.json"');
    expect(src).toContain('python3 - "$LIVE_VERSION" "$VERSION"');
    expect(monotonic).toBeLessThan(at('put_object "$UPD_PREFIX/v$VERSION/$n"'));
    expect(monotonic).toBeLessThan(at('gh release create "$TAG"'));
    expect(src).toContain('--prefix "$UPD_PREFIX/v$VERSION/"');
    expect(src).toContain('a release $TAG already exists');
    expect(src).toContain('cdn_feed "$OUT/latest.json" "$CDN_ORIGIN/$UPD_PREFIX/latest.json" "$CDN_PUBLIC/$UPD_PREFIX/latest.json"');
    expect(src).toContain('the fallback feed is not this release\'s latest.json');
  });

  it("never runs the built app and keeps the key off argv", () => {
    expect(src).not.toMatch(/Contents\/MacOS\/|\bopen\s+"?\$APP|--version"?\s*$/m);
    expect(src).not.toMatch(/signer sign[^\n]*(-p|--password|-k|--private-key)\b/);
    expect(src).toContain("unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD");
    expect(src).toContain("sign_update_file()");
    const start = src.indexOf("sign_update_file()");
    const end = src.indexOf("\n)", start);
    const signer = src.slice(start, end);
    expect(signer).toMatch(/TAURI_SIGNING_PRIVATE_KEY=.*\n\s*TAURI_SIGNING_PRIVATE_KEY_PASSWORD=.*\n\s*export TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD\n\s*tauri signer sign/);
    expect(signer).not.toMatch(/\brm\b|\bnode\b|\bfor\b/);
    expect(src.match(/export TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD/g)).toHaveLength(1);
  });

  it("refuses to start a real release below the free-space floor", () => {
    expect(src).toMatch(/REAL_FLOOR_GIB=25/);
    expect(src).toContain('[ "$FREE_GIB" -ge "$FLOOR" ]');
  });

  it("refuses, before signing, a target commit GitHub does not have", () => {
    expect(at("repos/$REPO_SLUG/commits/$TARGET_SHA")).toBeLessThan(at("notarytool submit"));
  });
});

describe("release-local.sh Windows smoke-job parser", () => {
  const successfulJob = (name) => ({ name, status: "completed", conclusion: "success" });
  const parse = (pages) => runWindowsJobsParser(JSON.stringify(pages));

  it("accepts required jobs split across pages and unrelated duplicate names", () => {
    const result = parse([
      { jobs: [successfulJob("smoke test (windows-2022)"), successfulJob("build")] },
      { jobs: [successfulJob("build"), successfulJob("smoke test (windows-2025)")] },
    ]);
    expect(result.status, result.stderr).toBe(0);
  });

  it("rejects a missing required smoke job", () => {
    const result = parse([{ jobs: [successfulJob("smoke test (windows-2022)")] }]);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("expected exactly one 'smoke test (windows-2025)' job, found 0");
  });

  it("rejects a duplicate required smoke job", () => {
    const result = parse([
      { jobs: [successfulJob("smoke test (windows-2022)"), successfulJob("smoke test (windows-2025)")] },
      { jobs: [successfulJob("smoke test (windows-2022)")] },
    ]);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("expected exactly one 'smoke test (windows-2022)' job, found 2");
  });

  for (const [state, status, conclusion] of [
    ["skipped", "completed", "skipped"],
    ["cancelled", "completed", "cancelled"],
    ["failed", "completed", "failure"],
    ["in progress", "in_progress", null],
  ]) {
    it(`rejects a required smoke job that is ${state}`, () => {
      const result = parse([
        {
          jobs: [
            { name: "smoke test (windows-2022)", status, conclusion },
            successfulJob("smoke test (windows-2025)"),
          ],
        },
      ]);
      expect(result.status).not.toBe(0);
      expect(result.stderr).toContain("must be completed successfully");
    });
  }

  it("rejects malformed JSON", () => {
    const result = runWindowsJobsParser("not JSON");
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("workflow jobs returned invalid JSON");
  });

  for (const [shape, pages, message] of [
    ["empty pagination", [], "at least one paginated response"],
    ["non-object page", [[]], "each workflow jobs page must contain a jobs array"],
    ["missing jobs array", [{}], "each workflow jobs page must contain a jobs array"],
    ["non-array jobs", [{ jobs: {} }], "each workflow jobs page must contain a jobs array"],
    ["empty jobs", [{ jobs: [] }], "workflow jobs response contains no jobs"],
  ]) {
    it(`rejects ${shape}`, () => {
      const result = parse(pages);
      expect(result.status).not.toBe(0);
      expect(result.stderr).toContain(message);
    });
  }

  for (const [entry, job] of [
    ["null job", null],
    ["empty job", {}],
    ["empty job name", { name: "" }],
    ["non-string job name", { name: 2022 }],
  ]) {
    it(`rejects a ${entry}`, () => {
      const result = parse([{ jobs: [job] }]);
      expect(result.status).not.toBe(0);
      expect(result.stderr).toContain("every workflow job must have a nonempty name");
    });
  }
});

describe("release-local.sh Windows handoff run-attempt binding", () => {
  it("accepts the producing run and attempt recorded in the authenticated manifest", () => {
    const result = runWindowsPairValidation(987654321, 2);
    expect(result.status, result.stderr).toBe(0);
  });

  it("rejects a manifest from another run", () => {
    const result = runWindowsPairValidation(987654322, 2);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("manifest runId 987654321, expected 987654322");
  });

  it("rejects a manifest from another attempt of the same run", () => {
    const result = runWindowsPairValidation(987654321, 3);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("manifest runAttempt 2, expected 3");
  });
});

// #633 review (BerryManifold P1): the DMG is the one named for this version, never "the first".
describe("release-local.sh --select-dmg (the DMG the build made for this version)", () => {
  const sel = (bundle, version) =>
    spawnSync(BASH, [bashPath(script), "--select-dmg", bundle, "--version", version], {
      encoding: "utf8",
      env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")) },
    });
  const dmgDir = () => {
    const d = path.join(dir, "bundle", "dmg");
    fs.mkdirSync(d, { recursive: true });
    return d;
  };

  it("takes exactly <productName>_<version>_aarch64.dmg", () => {
    const d = dmgDir();
    fs.writeFileSync(path.join(d, `${conf.productName}_9.9.9_aarch64.dmg`), "new");
    const r = sel(path.join(dir, "bundle"), "9.9.9");
    expect(r.status, r.stderr).toBe(0);
    expect(path.normalize(r.stdout.trim())).toBe(path.join(d, `${conf.productName}_9.9.9_aarch64.dmg`));
  });

  it("refuses when an older DMG is still there (it sorts first and would ship)", () => {
    const d = dmgDir();
    fs.writeFileSync(path.join(d, `${conf.productName}_0.5.2_aarch64.dmg`), "stale");
    fs.writeFileSync(path.join(d, `${conf.productName}_9.9.9_aarch64.dmg`), "new");
    const r = sel(path.join(dir, "bundle"), "9.9.9");
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/other DMG.*0\.5\.2/);
  });

  it("refuses when the DMG for this version is missing", () => {
    const d = dmgDir();
    fs.writeFileSync(path.join(d, `${conf.productName}_0.5.2_aarch64.dmg`), "stale");
    const r = sel(path.join(dir, "bundle"), "9.9.9");
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/no .*_9\.9\.9_aarch64\.dmg/);
  });
});

// #633 review: the money-path guards.
describe("release-local.sh release guards (source)", () => {
  const raw = fs.readFileSync(script, "utf8");
  const src = raw.split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
  const at = (s) => {
    const i = src.indexOf(s);
    expect(i, s).toBeGreaterThan(-1);
    return i;
  };

  it("checks latest.json names exactly the platforms built (not a fixed five)", () => {
    expect(src).not.toContain('want = {"darwin-aarch64", "linux-x86_64", "linux-x86_64-deb", "linux-aarch64", "linux-aarch64-deb"}');
    expect(src).toContain('want = set(sys.argv[4:])');
    expect(src).toMatch(/"\$OUT\/latest.json" "\$VERSION" "\$BASE_URL" "\$\{PLATFORMS\[@\]\}"/);
  });

  it("checks the version in the app and in the app inside the DMG before notarizing", () => {
    expect(src).toContain("plutil -extract CFBundleShortVersionString raw");
    expect(src).toContain("hdiutil attach -nobrowse -readonly");
    expect(at("check_app_version \"$APP\"")).toBeLessThan(at("notarytool submit"));
    expect(at("check_dmg_version")).toBeLessThan(at("notarytool submit"));
  });

  it("a rehearsal checks against the version its app was built with, not the throwaway tag version", () => {
    // A rehearsal of an app built from this tree (0.5.3) uses a throwaway --version, so comparing the
    // app with --version would always refuse it. The check stays; its expected value differs.
    expect(src).toContain('APP_VERSION="$VERSION"');
    const read = at('APP_VERSION="$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist" 2>/dev/null)"');
    expect(read).toBeLessThan(at('"repos/$REPO_SLUG/actions/artifacts/$WINDOWS_ARTIFACT_ID" > "$ARTIFACT_JSON"'));
    expect(read).toBeLessThan(at('[ -f "$KEY_FILE" ]'));
    expect(src.match(/APP_VERSION="\$\(plutil -extract CFBundleShortVersionString/g)).toHaveLength(1);
    expect(src).toContain('[ "$v" = "$APP_VERSION" ]');
    expect(src).not.toContain('[ "$v" = "$VERSION" ]');
    expect(src).toContain('is not version $APP_VERSION"');
  });

  it("a rehearsal cleanup deletes the draft without a tag cleanup (a draft has no tag) and checks it is gone", () => {
    expect(src).toContain('gh release delete "$TAG" --repo "$REPO_SLUG" --yes\n');
    expect(src).not.toContain("--cleanup-tag");
    expect(at('gh release delete "$TAG"')).toBeLessThan(at('rehearsal draft $TAG deleted'));
    expect(src).toContain("require_github_release_absent");
    expect(src).toContain("require_github_tag_absent");
  });

  it("gives the updater key only to the signing step, after the build", () => {
    expect(src).not.toMatch(/^export TAURI_SIGNING_PRIVATE_KEY/m);
    expect(at("TAURI_SIGNING_PRIVATE_KEY=")).toBeGreaterThan(at("tauri build"));
    expect(src).toMatch(/createUpdaterArtifacts":false/);
  });

  it("pins the updater public key to the one 0.5.2 installs trust", () => {
    const v052 = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDhFQzM4MkREMTA3RjA4QzUKUldURkNIOFEzWUxEanZsN096Vk1WWm9WMllUUE5GNXVUYVFYeGRQNFluRnVlVG5vWVZnV0F6eXAK";
    expect(src).toContain(`V052_UPDATER_PUBKEY="${v052}"`);
    expect(conf.plugins.updater.pubkey).toBe(v052);
    expect(at("V052_UPDATER_PUBKEY\" ]")).toBeLessThan(at("notarytool submit"));
  });

  it("verifies the read-back by sha256 digest against SHA256SUMS", () => {
    expect(src).toMatch(/\.digest/);
    expect(src).toMatch(/sha256:\$/);
  });

  it("creates the real release as a draft, verifies it, and only then makes it latest", () => {
    const create = at("--draft --latest=false \\\n    --target \"$TARGET_SHA\" --title \"Citrate Core $VERSION\"");
    const verify = at("the release holds every asset");
    const secondAbsence = src.indexOf("require_github_tag_absent", verify);
    const flip = at("gh release edit \"$TAG\" --repo \"$REPO_SLUG\" --draft=false --latest");
    const tagVerify = src.indexOf("verify_github_tag_target", flip);
    const anon = src.indexOf("releases/latest/download/latest.json", flip);
    expect(anon).toBeGreaterThan(flip);
    expect(create).toBeLessThan(verify);
    expect(secondAbsence).toBeGreaterThan(verify);
    expect(secondAbsence).toBeLessThan(flip);
    expect(tagVerify).toBeGreaterThan(flip);
    expect(tagVerify).toBeLessThan(anon);
    expect(flip).toBeLessThan(anon);
    expect(src.match(/--draft=false/g)).toHaveLength(1);
  });
});


// Owner 2026-11-12: 0.5.3 is private. No GitHub release; the updater files go to Spaces
// citrate-cdn under downloads/updater/ (public-read on exactly those objects), the installers and
// SHA256SUMS to downloads/<file> as PRIVATE objects (served by the invite gate's presigned links).
describe("release-local.sh --publish-target spaces", () => {
  const raw = fs.readFileSync(script, "utf8");
  const src = raw.split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
  const at = (s) => {
    const i = src.indexOf(s);
    expect(i, s).toBeGreaterThan(-1);
    return i;
  };

  it("takes --publish-target spaces and says where each kind of file goes", () => {
    const r = run(["--version", conf.version, "--publish-target", "spaces", ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("publish target spaces: updater files public-read under s3://citrate-cdn/downloads/updater/, installers and SHA256SUMS private under s3://citrate-cdn/downloads/; no GitHub release");
  });

  it("a spaces rehearsal stays under its own prefix", () => {
    const r = run(["--rehearsal", "--version", "0.0.56", "--app", path.join(dir, "Citrate Core.app"), "--publish-target", "spaces", ...linux()]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("s3://citrate-cdn/downloads/rehearsal-0.0.56/updater/");
  });

  it("refuses an unknown publish target", () => {
    const r = run(["--version", conf.version, "--publish-target", "s3-public", ...linux()]);
    expect(r.code).not.toBe(0);
    expect(r.err).toMatch(/--publish-target.*github.*spaces/);
  });

  it("the GitHub path is still the default", () => {
    const r = run(["--version", conf.version, ...linux()]);
    expect(r.out).toContain("publish target github");
  });

  it("points latest.json at the CDN objects", () => {
    expect(src).toContain('BASE_URL="$CDN_PUBLIC/$UPD_PREFIX/v$VERSION"');
    expect(src).toContain('CDN_PUBLIC="https://$CDN_BUCKET.$CDN_REGION.cdn.digitaloceanspaces.com"');
  });

  it("uploads updater files public-read, installers and SHA256SUMS private, and latest.json last", () => {
    const upd = at('put_object "$UPD_PREFIX/v$VERSION/$n" "$f" public-read');
    const inst = at('put_object "$INST_PREFIX/$(gate_name "$n")" "$f" private');
    const sums = at('put_object "$INST_PREFIX/SHA256SUMS" "$OUT/SHA256SUMS" private');
    const verify = at("every updater object is public-read and every installer is private");
    const feed = at('put_object "$UPD_PREFIX/latest.json" "$OUT/latest.json" public-read');
    expect(upd).toBeLessThan(verify);
    expect(inst).toBeLessThan(verify);
    expect(sums).toBeLessThan(verify);
    expect(verify).toBeLessThan(feed);
    expect(feed).toBeLessThan(at("the feed and every URL in it answer 200 anonymously at their sha256"));
  });

  it("names the DMG as the invite gate does (citrate-landing src/lib/download.ts)", () => {
    expect(src).toContain('Citrate-Core_"$VERSION"_aarch64.dmg) echo "Citrate-Core-macos-arm64.dmg"');
  });

  it("checks anonymously: updater objects 200 at their sha256, installers refused", () => {
    expect(src).toMatch(/anon_sha "\$u"/);
    expect(src).toMatch(/anon_code "\$CDN_ORIGIN\/\$INST_PREFIX\/\$\(gate_name "\$n"\)"/);
    expect(src).toContain('[ "$c" = "403" ] || die');
  });

  it("never creates a GitHub release on the spaces path, and keeps the secret off argv and output", () => {
    const spaces = src.slice(at('sha_of() {'), at("say \"7/7 creating the DRAFT PRERELEASE $TAG (never latest)\""));
    expect(spaces).not.toContain("gh release");
    expect(src).toContain('AWS_SECRET_ACCESS_KEY="$(security find-generic-password -s "$SPACES_KEY_ITEM" -w)"');
    expect(src).not.toMatch(/echo[^\n]*AWS_SECRET/);
    expect(src).not.toMatch(/--secret|aws configure set/);
  });

  it("counts objects in a way Spaces answers (it omits KeyCount on an empty listing: rehearsal 0.0.56)", () => {
    expect(src).not.toContain("--query KeyCount");
    expect(src.match(/--query 'length\(Contents \|\| `\[\]`\)'/g)).toHaveLength(2);
  });

  it("a spaces rehearsal cleanup removes only its own prefix", () => {
    expect(src).toContain('s3 s3 rm "s3://$CDN_BUCKET/downloads/rehearsal-$VERSION/" --recursive');
    expect(src).not.toMatch(/s3 rm "s3:\/\/\$CDN_BUCKET\/downloads\/"/);
  });
});

// 0.5.4 forced update (owner 2026-11-14): --policy-min signs the update policy at release time.
describe("release-local.sh --policy-min", () => {
  const CRIT = { RELEASE_NOTES: "[critical] Citrate Core 0.5.4" };
  it("accepts a minimum at or below the release's version with [critical] notes", () => {
    const r = run(["--version", conf.version, "--policy-min", conf.version, ...linux()], CRIT);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain(`update policy: minimum ${conf.version}, signed with the updater key at release time`);
  });
  const refusals = [
    ["a minimum that is not x.y.z", ["--policy-min", "0.5"], CRIT, /--policy-min must be x\.y\.z/],
    ["a minimum above the release's version", ["--policy-min", "99.0.0"], CRIT, /above --version/],
    ["notes without [critical]", ["--policy-min", conf.version], { RELEASE_NOTES: "Citrate Core 0.5.4" }, /\[critical\]/],
    ["no notes", ["--policy-min", conf.version], {}, /\[critical\]/],
  ];
  for (const [what, extra, env, msg] of refusals) {
    it(`refuses ${what}`, () => {
      const r = run(["--version", conf.version, ...extra, ...linux()], env);
      expect(r.code).not.toBe(0);
      expect(r.err).toMatch(msg);
    });
  }
  // policy_min_cannot_exceed_version (060-RELEASE-CUT "Code still owed"): the 0.6.0 cut sets the
  // minimum to the release itself; anything above it would gate every install with nothing to update
  // to. Versions compare as numbers, not strings ("0.10.0" is above "0.6.0").
  describe("policy_min_cannot_exceed_version", () => {
    const [maj, min, pat] = conf.version.split(".").map(Number);
    const above = [`${maj}.${min}.${pat + 1}`, `${maj}.${min + 1}.0`, `${maj + 1}.0.0`, `${maj}.${min + 4}.0`];
    it(`accepts --policy-min equal to --version (${conf.version}, the 0.6.0 cut's setting)`, () => {
      const r = run(["--version", conf.version, "--policy-min", conf.version, ...linux()], CRIT);
      expect(r.code, r.err).toBe(0);
    });
    for (const v of above) {
      it(`refuses --policy-min ${v} above --version ${conf.version}`, () => {
        const r = run(["--version", conf.version, "--policy-min", v, ...linux()], CRIT);
        expect(r.code).not.toBe(0);
        expect(r.err).toContain(`--policy-min ${v} is above --version ${conf.version}`);
      });
    }
    if (min >= 1) {
      it(`accepts a lower minimum that sorts after it as a string (${maj}.${min - 1}.10 < ${conf.version})`, () => {
        const r = run(["--version", conf.version, "--policy-min", `${maj}.${min - 1}.10`, ...linux()], CRIT);
        expect(r.code, r.err).toBe(0);
      });
    }
  });
  it("signs the policy in the same key subshell as the update files, verifies it, and embeds it", () => {
    const src = fs.readFileSync(script, "utf8");
    const signerStart = src.indexOf("sign_update_file() (");
    const signerEnd = src.indexOf("\n)", signerStart);
    const signer = src.slice(signerStart, signerEnd);
    expect(src).toContain('sign_update_file "$OUT/update-policy.json"');
    expect(signer).toContain('tauri signer sign "$file"');
    expect(src).toMatch(/minisign -V -q -P "\$PUBKEY" -m "\$OUT\/update-policy\.json"/);
    expect(src).toContain('POLICY_ARGS=(--policy "$OUT/update-policy.json")');
    expect(src).toContain('PUB_DATE="$(date -u -r "$RELEASE_TS"');
    // #698 review: node writes the policy before the key subshell, never inside it, and with the key
    // variables removed from its environment.
    expect(signer).not.toMatch(/\bnode\b|\brm\b/);
    const nodeAt = src.indexOf("node scripts/updater-feed.mjs policy");
    expect(nodeAt).toBeGreaterThan(0);
    expect(nodeAt).toBeLessThan(src.indexOf('sign_update_file "$OUT/update-policy.json"'));
    const nodeCmd = src.slice(src.lastIndexOf("(cd", nodeAt), src.indexOf(">/dev/null", nodeAt));
    expect(nodeCmd).toMatch(/env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD\s*\\?\s*node scripts\/updater-feed\.mjs policy/);
    expect(nodeCmd).toContain('--issued-at "$RELEASE_TS"');
    expect(src.indexOf('RELEASE_TS="$(date -u +%s)"')).toBeLessThan(nodeAt);
    // The key never reaches argv.
    expect(src).not.toMatch(/signer sign[^\n]*(-p|--password|-k|--private-key)\b/);
  });
});

describe("release-local.sh: the policy writer never sees the updater key (#698 review)", () => {
  it("running the script's own node invocation with the key exported leaves no key variable in node's environment", () => {
    const src = fs.readFileSync(script, "utf8");
    const at = src.indexOf("node scripts/updater-feed.mjs policy");
    const line = src.slice(src.lastIndexOf("env -u", at), at);
    // The same env -u prefix, around a node that reports what it sees.
    const probe = `${line.replace(/\\\s*$/, "")} node -e 'process.stdout.write(JSON.stringify([!!process.env.TAURI_SIGNING_PRIVATE_KEY, !!process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD]))'`;
    const r = spawnSync(BASH, ["-c", probe], {
      encoding: "utf8",
      env: { ...process.env, TAURI_SIGNING_PRIVATE_KEY: "secret-key", TAURI_SIGNING_PRIVATE_KEY_PASSWORD: "secret-pass" },
    });
    expect(r.status, r.stderr).toBe(0);
    expect(JSON.parse(r.stdout)).toEqual([false, false]);
  });
});

// #698 review P1: macOS /bin/bash 3.2 aborts on "${empty[@]}" under `set -u`. The latest.json step is
// run for real (the script's own lines, real node and updater-feed.mjs) without --policy-min, under
// /bin/bash when it is 3.x (the release Mac's shell), else under the bash on PATH.
describe("release-local.sh latest.json step without --policy-min (bash 3.2, set -u)", () => {
  const bash32 = (() => {
    if (process.platform === "win32") return null;
    const r = spawnSync("/bin/bash", ["-c", "echo ${BASH_VERSINFO[0]}"], { encoding: "utf8" });
    return r.status === 0 && r.stdout.trim() === "3" ? "/bin/bash" : null;
  })();
  const shell = bash32 ?? BASH;
  const src = fs.readFileSync(script, "utf8");
  const from = src.indexOf("POLICY_ARGS=()");
  const to = src.indexOf('> "$OUT/latest.json"', from) + '> "$OUT/latest.json"'.length;
  const step = src.slice(from, to);
  const harness = (body) => {
    const out = path.join(dir, "out");
    const work = path.join(dir, "work");
    fs.mkdirSync(out, { recursive: true });
    fs.mkdirSync(work, { recursive: true });
    fs.writeFileSync(
      path.join(work, "fragment.json"),
      JSON.stringify({ version: "0.5.4", platforms: { "darwin-aarch64": { signature: "c2ln", url: "https://example.invalid/Citrate-Core.app.tar.gz" } } }),
    );
    const prelude = `set -euo pipefail\nROOT=${JSON.stringify(bashPath(repo))}\nOUT=${JSON.stringify(bashPath(out))}\nWORK=${JSON.stringify(bashPath(work))}\nNOTES="Citrate Core 0.5.4"\nPUB_DATE="2026-11-15T00:00:00Z"\nPOLICY_MIN=""\n`;
    const r = spawnSync(shell, ["-c", prelude + body], {
      encoding: "utf8",
      env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")) },
    });
    return { ...r, feed: fs.existsSync(path.join(out, "latest.json")) ? fs.readFileSync(path.join(out, "latest.json"), "utf8") : "" };
  };

  it("the step is the merge with the guarded policy expansion", () => {
    expect(step).toContain('${POLICY_ARGS[@]+"${POLICY_ARGS[@]}"}');
    // Every expansion of the array is the guarded form.
    const bare = src.split('"${POLICY_ARGS[@]}"').length - 1;
    const guarded = src.split('${POLICY_ARGS[@]+"${POLICY_ARGS[@]}"}').length - 1;
    expect(guarded).toBeGreaterThan(0);
    expect(bare).toBe(guarded);
  });

  it("writes latest.json with no policy and exits 0", () => {
    const r = harness(step);
    expect(r.status, r.stderr).toBe(0);
    const feed = JSON.parse(r.feed);
    expect(feed.version).toBe("0.5.4");
    expect(feed.citrate).toBeUndefined();
  });

  it.runIf(bash32)("the old bare expansion really aborts under bash 3.2 (the test catches the bug)", () => {
    const r = harness(step.replace('${POLICY_ARGS[@]+"${POLICY_ARGS[@]}"}', '"${POLICY_ARGS[@]}"'));
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/unbound variable/);
  });

  it("the header says macOS only and bash-3.2 safe", () => {
    expect(src.slice(0, 2500)).toMatch(/macOS only/);
    expect(src.slice(0, 2500)).toMatch(/bash 3\.2/);
  });
});

// L0-WP22 (E14.5): the feed's CDN step. doctl unauthorized used to stop the script at the CDN_ID
// line (set -e + pipefail); now it verifies the origin copy and prints the plain-URL re-check.
describe("release-local.sh --feed-check (the feed's CDN step, L0-WP22)", () => {
  const HOST = "citrate-cdn.nyc3.digitaloceanspaces.com";
  const KEY = "downloads/updater/latest.json";
  const ORIGIN_URL = "https://origin.example.invalid/downloads/updater/latest.json";
  const CDN_URL = "https://cdn.example.invalid/downloads/updater/latest.json";
  const setup = (mode, { origin = "new", cdn = "old" } = {}) => {
    const bin = path.join(dir, "bin");
    fs.mkdirSync(bin, { recursive: true });
    // A stand-in doctl for this test only: "unauthorized" fails every call; "authorized" answers the
    // account check, lists one endpoint for HOST (or none) and records each flush.
    fs.writeFileSync(path.join(bin, "doctl"), [
      "#!/bin/bash",
      `mode=${JSON.stringify(mode)}`,
      '[ "$mode" = unauthorized ] && { echo "Error: unable to authenticate" >&2; exit 1; }',
      'case "$1 $2 $3" in',
      '  "account get "*) echo active ;;',
      `  "compute cdn list") [ "$mode" = authorized ] && echo "cdn-1 ${HOST}"; echo "cdn-2 other.nyc3.digitaloceanspaces.com" ;;`,
      `  "compute cdn flush") echo "$@" >> ${JSON.stringify(bashPath(path.join(dir, "flushes")))} ;;`,
      "  *) exit 2 ;;",
      "esac",
    ].join("\n") + "\n", { mode: 0o755 });
    fs.writeFileSync(path.join(bin, "shasum"), [
      "#!/bin/bash",
      '[ "$1" = "-a" ] && { shift; [ "$1" = "256" ] && shift; }',
      'python -c \'import hashlib,sys; data=open(sys.argv[1], "rb").read() if len(sys.argv) > 1 else sys.stdin.buffer.read(); print(hashlib.sha256(data).hexdigest(), sys.argv[1] if len(sys.argv) > 1 else "-")\' "$@"',
    ].join("\n") + "\n", { mode: 0o755 });
    fs.appendFileSync(path.join(dir, "bash-env"), [
      'curl() { local url=""; while [ $# -gt 0 ]; do case "$1" in -*) shift ;; *) url="$1"; shift ;; esac; done;',
      `case "$url" in ${ORIGIN_URL}) cat ${JSON.stringify(bashPath(path.join(dir, "origin.json")))} ;; ${CDN_URL}) cat ${JSON.stringify(bashPath(path.join(dir, "cdn.json")))} ;; *) return 22 ;; esac; }`,
      "export -f curl",
    ].join("\n") + "\n");
    fs.writeFileSync(path.join(dir, "latest.json"), '{"version":"new"}\n');
    fs.writeFileSync(path.join(dir, "origin.json"), origin === "new" ? '{"version":"new"}\n' : '{"version":"old"}\n');
    fs.writeFileSync(path.join(dir, "cdn.json"), cdn === "new" ? '{"version":"new"}\n' : '{"version":"old"}\n');
    const args = [bashPath(script), "--feed-check", bashPath(path.join(dir, "latest.json")), ORIGIN_URL, CDN_URL, HOST, KEY];
    const r = spawnSync(BASH, args, { encoding: "utf8", env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")), PATH: `${bashPath(bin)}:${process.env.PATH}` } });
    const flushes = fs.existsSync(path.join(dir, "flushes")) ? fs.readFileSync(path.join(dir, "flushes"), "utf8") : "";
    return { code: r.status, out: r.stdout, err: r.stderr, flushes };
  };

  it("feed_step_survives_unauthorized_doctl: warns, checks the origin, prints the re-check, exits 0", () => {
    const r = setup("unauthorized");
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("CDN not flushed (doctl unauthorized)");
    expect(r.out).toContain(`curl -sf ${CDN_URL} | shasum -a 256`);
    expect(r.out).toMatch(/[0-9a-f]{64}/);
    expect(r.flushes).toBe("");
  });

  it("verifies_origin_when_not_flushed: refuses when the origin does not hold this latest.json", () => {
    const r = setup("unauthorized", { origin: "old" });
    expect(r.code).not.toBe(0);
    expect(r.err).toContain(`the feed at ${ORIGIN_URL} is not this latest.json`);
  });

  it("an authorized doctl with no endpoint for the bucket is not flushed either (warning, origin checked)", () => {
    const r = setup("no-endpoint");
    expect(r.code, r.err).toBe(0);
    expect(r.out).toContain("CDN not flushed");
    expect(r.flushes).toBe("");
  });

  it("an authorized doctl flushes exactly the feed key on the bucket's endpoint, then checks the CDN copy", () => {
    const ok = setup("authorized", { cdn: "new" });
    expect(ok.code, ok.err).toBe(0);
    expect(ok.flushes.trim()).toBe(`compute cdn flush cdn-1 --files ${KEY}`);
    fs.rmSync(path.join(dir, "flushes"));
    const stale = setup("authorized", { cdn: "old" });
    expect(stale.code).not.toBe(0);
    expect(stale.err).toContain(`the feed at ${CDN_URL} is not this latest.json`);
  });

  it("never_adds_a_query_string_to_the_feed_check (the CDN caches per URL; a cache-buster checks a different object)", () => {
    const src = fs.readFileSync(script, "utf8");
    expect(src).not.toMatch(/latest\.json\?/);
    expect(setup("unauthorized").out).not.toMatch(/cdn\.json\?/);
  });

  it("the spaces preflight says up front when doctl is not authorized", () => {
    const src = fs.readFileSync(script, "utf8");
    expect(src).toMatch(/doctl account get >\/dev\/null 2>&1 \|\|\s*say "NOTICE: doctl is not authorized/);
  });
});

// G-SS1 (SOAK-SIGN): a 0.6.0+ feed carries a PQ object on every platform, signed over the exact
// bytes that are uploaded. release-local therefore runs in two phases: --stage-only (steps 1-5,
// STAGE.json, nothing published), the signing on the staged files, then --from-stage --pq-dir
// (nothing rebuilt; each pq verified and merged before SHA256SUMS). A real 0.6.0+ release cannot
// publish any other way.
describe("release-local.sh two phases and the feed's PQ signatures (G-SS1)", () => {
  const app = () => ["--rehearsal", "--version", "0.6.99", "--app", path.join(dir, "Citrate Core.app")];
  it("--stage-only stops after the stage record and publishes nothing", () => {
    const r = run([...app(), ...base(), "--stage-only"]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toMatch(/stage only: steps 1-5 and STAGE\.json in --out; nothing is published/);
    const p = run([...app(), ...base(), "--stage-only", "--publish"]);
    expect(p.code).not.toBe(0);
    expect(p.err).toMatch(/--stage-only publishes nothing/);
  });
  it("--pq-dir belongs to the --from-stage run, and --stage-only and --from-stage exclude each other", () => {
    fs.mkdirSync(path.join(dir, "pq"));
    expect(run([...app(), ...base(), "--pq-dir", path.join(dir, "pq")]).err).toMatch(/--pq-dir needs --from-stage/);
    expect(run([...app(), ...base(), "--stage-only", "--pq-dir", path.join(dir, "pq")]).err).toMatch(/--pq-dir belongs to the --from-stage run/);
    expect(run([...app(), ...base(), "--stage-only", "--from-stage"]).err).toMatch(/are the two phases; pass one/);
    expect(run([...app(), ...base(), "--from-stage", "--pq-dir", path.join(dir, "nope")]).err).toMatch(/is not a directory/);
  });
  it("a 0.6.0+ stage needs --pq-dir to publish from (rehearsal 0.6.99)", () => {
    fs.mkdirSync(path.join(dir, "pq"));
    const none = run([...app(), ...base(), "--from-stage"]);
    expect(none.code).not.toBe(0);
    expect(none.err).toMatch(/a 0\.6\.99 feed needs its PQ signatures: --from-stage --pq-dir/);
    const ok = run([...app(), ...base(), "--from-stage", "--pq-dir", path.join(dir, "pq"), "--publish"]);
    expect(ok.code, ok.err).toBe(0);
    expect(ok.out).toMatch(/PQ signatures from .* merged into latest\.json before SHA256SUMS/);
  });
  it("a version below 0.6.0 keeps the one-run release and may publish from a stage without pq", () => {
    const r = run([...app().map((a) => (a === "0.6.99" ? "0.5.99" : a)), ...base(), "--from-stage"]);
    expect(r.code, r.err).toBe(0);
    expect(r.out).toMatch(/no PQ signatures \(version 0\.5\.99 is not gated\)/);
  });
  it("a REAL 0.6.0 release refuses --publish unless it runs from a stage with --pq-dir", () => {
    // A copy of the script beside a tauri.conf.json at 0.6.0 (the tree's own version is earlier).
    const fake = path.join(dir, "repo");
    fs.mkdirSync(path.join(fake, "scripts"), { recursive: true });
    fs.mkdirSync(path.join(fake, "src-tauri"), { recursive: true });
    fs.copyFileSync(script, path.join(fake, "scripts", "release-local.sh"));
    fs.writeFileSync(path.join(fake, "src-tauri", "tauri.conf.json"), JSON.stringify({ ...conf, version: "0.6.0" }));
    const runFake = (args) => {
      const r = spawnSync(BASH, [bashPath(path.join(fake, "scripts", "release-local.sh")), "--check-args", ...args], {
        encoding: "utf8",
        env: { ...process.env, BASH_ENV: bashPath(path.join(dir, "bash-env")), RELEASE_NOTES: "" },
      });
      return { code: r.status, out: r.stdout, err: r.stderr };
    };
    const single = runFake(["--version", "0.6.0", ...base(), "--publish"]);
    expect(single.code).not.toBe(0);
    expect(single.err).toMatch(/a 0\.6\.0 release publishes only with the feed's PQ signatures: run --stage-only/);
    fs.mkdirSync(path.join(dir, "pq"));
    const staged = runFake(["--version", "0.6.0", ...base(), "--from-stage", "--pq-dir", path.join(dir, "pq"), "--publish"]);
    expect(staged.code, staged.err).toBe(0);
    // Without --publish the one-run dry dist stays possible (nothing leaves the Mac).
    expect(runFake(["--version", "0.6.0", ...base()]).code).toBe(0);
  });

  const src = fs.readFileSync(script, "utf8").split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
  const at = (s) => {
    const i = src.indexOf(s);
    expect(i, s).toBeGreaterThan(-1);
    return i;
  };
  it("the stage skips nothing before step 5 and stops before SHA256SUMS; the publish phase rebuilds nothing", () => {
    const open = at('if [ "$FROM_STAGE" -eq 0 ]; then');
    expect(open).toBeLessThan(at("1/7 building and codesigning"));
    expect(at("tauri signer sign")).toBeGreaterThan(open);
    expect(at("updater-feed.mjs merge")).toBeLessThan(at('if [ "$STAGE_ONLY" -eq 1 ]; then\n  verify_windows_ready "before the stage record"'));
    expect(at('with open(path, "x") as f:')).toBeLessThan(at('say "6/7 SHA256SUMS"'));
    // The publish phase: stage check, minisign re-check, then the PQ merge, all before SHA256SUMS.
    const from = at('say "1-5/7 from the stage in $OUT (nothing rebuilt)"');
    expect(from).toBeGreaterThan(open);
    expect(at("stage mismatch:")).toBeGreaterThan(from);
    expect(at("scripts/release/feed-pq.mjs merge")).toBeGreaterThan(at('"$WORK/$f.restage.minisig"'));
    expect(at("scripts/release/feed-pq.mjs merge")).toBeLessThan(at('say "6/7 SHA256SUMS"'));
    expect(at("scripts/release/feed-pq.mjs check")).toBeLessThan(at('say "6/7 SHA256SUMS"'));
    // tauri build and the signer appear once each (inside the stage branch only).
    expect(src.match(/npx --no-install tauri build/g)).toHaveLength(1);
    expect(src.match(/tauri signer sign "\$file"/g)).toHaveLength(1);
  });
  it("the stage record binds the arguments, the notes and every file's sha256", () => {
    for (const k of ['"version": v', '"tag": tag', '"target": target', '"rehearsal": reh == "1"', '"publishTarget": pt', '"linuxArches": shipped', '"windowsArtifactId": win', '"policyMin": pmin', '"notesSha256"']) {
      expect(src).toContain(k);
    }
    expect(src).toContain('if n in (".work", "STAGE.json"):');
    expect(src).toContain('bad += [f"{n}: not in the stage" for n in files if n not in want]');
  });
});
