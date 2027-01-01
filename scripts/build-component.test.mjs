// @vitest-environment node
//
// scripts/build-component.sh (and the per-component wrappers that delegate to it) build a bundled
// component at the rev pinned in release/components.json and install it only when its sha256
// matches the pin. These cases run the real scripts against a scratch git checkout with two
// commits and a fake `cargo` (first on PATH) whose output depends on the checked-out source, plus
// a local Kubo-shaped archive for the download path, and a scratch manifest
// (CITRATE_COMPONENTS_MANIFEST) and build root (CITRATE_COMPONENT_BUILD_ROOT).
import { afterEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.join(here, "..");
const has = (cmd) => spawnSync("sh", ["-c", `command -v ${cmd}`]).status === 0;
const HOST =
  process.platform === "darwin"
    ? `${process.arch === "arm64" ? "aarch64" : "x86_64"}-apple-darwin`
    : process.platform === "linux"
      ? `${process.arch === "arm64" ? "aarch64" : "x86_64"}-unknown-linux-gnu`
      : null;
const CAN_RUN = Boolean(HOST) && has("git") && has("bash") && has("tar") && has("shasum") && has("curl");

const sha256 = (buf) => createHash("sha256").update(buf).digest("hex");
const tmpDirs = [];
afterEach(() => {
  for (const d of tmpDirs.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

const git = (cwd, ...args) => {
  const r = spawnSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout.trim();
};

/** What the fake cargo produces from a source tree whose payload.txt holds `p`. */
const builtBytes = (p) => `#!/bin/sh\necho ${p}\n`;

function fixture() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "build-component-"));
  tmpDirs.push(root);
  // A checkout with two commits: A (to be pinned) and B (HEAD).
  const co = path.join(root, "citrate-cluster");
  fs.mkdirSync(co);
  git(co, "init", "-q");
  fs.writeFileSync(path.join(co, "payload.txt"), "A\n");
  git(co, "add", "payload.txt");
  git(co, "commit", "-q", "-m", "A");
  const revA = git(co, "rev-parse", "HEAD");
  fs.writeFileSync(path.join(co, "payload.txt"), "B\n");
  git(co, "commit", "-q", "-am", "B");
  const revB = git(co, "rev-parse", "HEAD");
  // Fake cargo: writes <target-dir>/<triple>/release/<bin> from the source tree it runs in, and
  // leaves a marker so a test can tell whether a build ran at all.
  const bin = path.join(root, "bin");
  fs.mkdirSync(bin);
  fs.writeFileSync(
    path.join(bin, "cargo"),
    [
      "#!/bin/sh",
      `printf '%s\\n' "$*" > "${root}/cargo-args"`,
      'T=""; B=""; P=""',
      'while [ $# -gt 0 ]; do case "$1" in --target) T="$2"; shift ;; --bin) B="$2"; shift ;; -p) P="$2"; shift ;; esac; shift; done',
      '[ -n "$B" ] || B="$P"',
      'D="${CARGO_TARGET_DIR:-$PWD/target}/$T/release"',
      'mkdir -p "$D"',
      `touch "${root}/cargo-ran"`,
      // What this cargo ran with, for the reproducible-environment cases.
      `env | grep -E '^(SOURCE_DATE_EPOCH|TZ|LC_ALL|RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|RUSTUP_TOOLCHAIN|CFLAGS|CXXFLAGS|CC|CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER|CITRATE_LINK_CC|CITRATE_MAP_WP)=' | sort > "${root}/cargo-env"`,
      'if [ "${CC:-}" = citrate-cc ]; then "$CC" "-DTEST=one two" -c unit.c || exit 7; fi',
      'case "$T" in *-windows-*) B="$B.exe" ;; esac',
      'printf "#!/bin/sh\\necho %s\\n" "$(cat payload.txt)" > "$D/$B"',
      'chmod +x "$D/$B"',
      "",
    ].join("\n"),
  );
  fs.chmodSync(path.join(bin, "cargo"), 0o755);
  // A Kubo-shaped archive served from a file:// URL.
  const kdir = path.join(root, "kubo-src", "kubo");
  fs.mkdirSync(kdir, { recursive: true });
  fs.writeFileSync(path.join(kdir, "ipfs"), "#!/bin/sh\necho kubo\n");
  const archive = path.join(root, "kubo.tar.gz");
  spawnSync("tar", ["-czf", archive, "-C", path.join(root, "kubo-src"), "kubo"]);
  // The scratch manifest: the real one, with cluster-daemon and kubo pointed at the fixtures.
  const m = JSON.parse(fs.readFileSync(path.join(REPO, "release", "components.json"), "utf8"));
  const cluster = m.components.find((c) => c.id === "cluster-daemon");
  cluster.source.rev = revA;
  cluster.artifacts = { [HOST]: { sha256: sha256(builtBytes("A")), evidence: "test" } };
  const kubo = m.components.find((c) => c.id === "kubo");
  kubo.artifacts = {
    [HOST]: {
      url: `file://${archive}`,
      archive_sha256: sha256(fs.readFileSync(archive)),
      member: "kubo/ipfs",
      sha256: sha256(fs.readFileSync(path.join(kdir, "ipfs"))),
      evidence: "test",
    },
  };
  fs.mkdirSync(path.join(root, "release"));
  const manifestPath = path.join(root, "release", "components.json");
  const save = () => fs.writeFileSync(manifestPath, JSON.stringify(m, null, 2));
  save();
  const out = path.join(root, "out");
  const cargoHome = path.join(root, "cargo-home");
  fs.mkdirSync(cargoHome);
  return { root, co, revA, revB, bin, out, m, cluster, kubo, archive, save, manifestPath, cargoHome };
}

function runScript(f, script, args, env = {}) {
  return spawnSync("bash", [path.join(here, script), ...args], {
    encoding: "utf8",
    env: {
      ...process.env,
      PATH: `${f.bin}:${process.env.PATH}`,
      CARGO_TARGET_DIR: "",
      CARGO_HOME: f.cargoHome,
      CITRATE_COMPONENTS_MANIFEST: f.manifestPath,
      CITRATE_COMPONENT_BUILD_ROOT: path.join(f.root, "cb"),
      ...env,
    },
  });
}
/** The environment the fake cargo ran with, as an object. */
const cargoEnv = (f) =>
  Object.fromEntries(
    fs.readFileSync(path.join(f.root, "cargo-env"), "utf8").split("\n").filter(Boolean).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]),
  );
/**
 * A fake cargo whose binary embeds its target dir the way rustc embeds source and OUT_DIR paths:
 * after applying any --remap-path-prefix=FROM=TO in RUSTFLAGS. Its bytes then depend on the build
 * root unless the build remaps it.
 */
function pathEmbeddingCargo(f) {
  fs.writeFileSync(
    path.join(f.bin, "cargo"),
    [
      "#!/bin/sh",
      'T=""; B=""; P=""',
      'while [ $# -gt 0 ]; do case "$1" in --target) T="$2"; shift ;; --bin) B="$2"; shift ;; -p) P="$2"; shift ;; esac; shift; done',
      '[ -n "$B" ] || B="$P"',
      'D="${CARGO_TARGET_DIR:-$PWD/target}/$T/release"',
      'mkdir -p "$D"',
      'E="$CARGO_TARGET_DIR"',
      'for a in $RUSTFLAGS; do case "$a" in --remap-path-prefix=*) kv="${a#--remap-path-prefix=}"; from="${kv%%=*}"; to="${kv#*=}"; case "$E" in "$from"*) E="$to${E#"$from"}" ;; esac ;; esac; done',
      'printf "#!/bin/sh\\necho %s %s\\n" "$(cat payload.txt)" "$E" > "$D/$B"',
      'chmod +x "$D/$B"',
      "",
    ].join("\n"),
  );
}
const cluster = (f, ...extra) => runScript(f, "build-cluster-daemon.sh", ["--cluster", f.co, "--target", HOST, "--out-dir", f.out, ...extra]);
const kubo = (f, ...extra) => runScript(f, "build-component.sh", ["kubo", "--target", HOST, "--out-dir", f.out, ...extra]);
const installed = (f, name) => path.join(f.out, `${name}-${HOST}`);

const checkRepro = (f, ...extra) =>
  runScript(f, "check-reproducible.sh", ["cluster-daemon", "--checkout", f.co, "--target", HOST, ...extra], {
    TMPDIR: path.join(f.root, "tmp"),
  });

describe.skipIf(!CAN_RUN)("build-component.sh: build at the pin, install only a matching digest", { timeout: 60_000 }, () => {
  function nodeBuild(f, target, env, toolchain = "1.101.0") {
    const node = f.m.components.find((c) => c.id === "citrate-node");
    node.source.rev = f.revA;
    node.build.toolchain = toolchain;
    f.save();
    return runScript(f, "build-component.sh", ["citrate-node", "--checkout", f.co,
      "--target", target, "--out-dir", f.out, "--print-digest"], {
      CITRATE_BUILD_HOST_TRIPLE: target, HOST_CC: undefined, ...env,
    });
  }

  it("maps paths in the native compiler even with a symlink, preserving caller flags and argv", () => {
    const f = fixture();
    const real = path.join(f.root, "actual");
    const link = path.join(f.root, "alias");
    fs.mkdirSync(real);
    fs.symlinkSync(real, link);
    const compiler = path.join(f.bin, "clang-18");
    fs.writeFileSync(compiler, `#!/bin/sh\nprintf '%s\\n' "$@" > "${f.root}/cc-argv"\n`, { mode: 0o755 });
    const r = nodeBuild(f, HOST, { CC: "clang-18", CFLAGS: "-O2 -DUSER=1", CITRATE_COMPONENT_BUILD_ROOT: link });
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    expect(env.CC).toBe("citrate-cc");
    expect(env.CFLAGS).toBe("-O2 -DUSER=1");
    expect(env.CXXFLAGS).toContain("-ffile-prefix-map=");
    const w = path.join(link, "citrate-node-" + f.revA.slice(0, 12));
    expect(fs.readFileSync(path.join(f.root, "cc-argv"), "utf8").trim().split("\n")).toEqual([
      "-DTEST=one two", "-c", "unit.c", `-ffile-prefix-map=${w}=/build`,
      `-ffile-prefix-map=${fs.realpathSync(w)}=/build`, `-ffile-prefix-map=${fs.realpathSync(f.cargoHome)}=/cargo`,
    ]);
  });

  const armMac = "aarch64-apple-darwin";
  const linkerKey = "CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER";

  it("keeps the 1.96.0 native node recipe when reproducing the existing pin", () => {
    const f = fixture();
    const r = nodeBuild(f, armMac, { CC: "original-cc", CFLAGS: "-O2", [linkerKey]: undefined }, "1.96.0");
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    expect(env.RUSTUP_TOOLCHAIN).toBe("1.96.0");
    expect(env.CC).toBe("original-cc");
    expect(env.CFLAGS).toMatch(/^-O2 -ffile-prefix-map=/);
    expect(env[linkerKey]).toBeUndefined();
    expect(env.RUSTFLAGS).not.toContain("-Wl,-reproducible");
  });

  function compilerFixture(f) {
    const exe = path.join(f.bin, "fixture-compiler");
    fs.writeFileSync(exe, "#!/bin/sh\nexit 0\n", { mode: 0o755 });
    return exe;
  }

  it("passes the physical OSO prefix only at the final Mac ARM node link", () => {
    const f = fixture();
    const link = path.join(f.root, "alias");
    const dir = path.join(f.root, "actual");
    fs.mkdirSync(dir);
    fs.symlinkSync(dir, link);
    const cc = path.join(f.bin, "cc");
    const calls = path.join(f.root, "driver-args");
    fs.writeFileSync(cc, `#!/bin/sh\nprintf '%s\\n' call "$@" >> "${calls}"\n`, { mode: 0o755 });
    const r = nodeBuild(f, armMac, { CC: compilerFixture(f), [linkerKey]: undefined, CITRATE_COMPONENT_BUILD_ROOT: link });
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    const physical = fs.realpathSync(path.join(dir, "citrate-node-" + f.revA.slice(0, 12)));
    expect(env.RUSTFLAGS.split(" ")).toContain("-Clink-arg=-Wl,-reproducible");
    expect(env.RUSTFLAGS).not.toContain("oso_prefix");
    expect(env[linkerKey]).toBe("citrate-link");
    expect(env.CITRATE_MAP_WP).toBe(physical);
    expect(env.CITRATE_LINK_CC).toBe(cc);
    const out = path.join(physical, "target/release/citrate");
    const run = (args, binary) => spawnSync(path.join(here, "native-cc", env[linkerKey]), args, {
      encoding: "utf8", env: { ...process.env, ...env, CARGO_BIN_NAME: binary },
    });
    for (const args of [["-o"], ["-o", out, "-o", out], ["@args"], ["-o", "citrate"], ["-v", "unit.o"],
                        ["-o", out, "-Wl,-oso_prefix,x"], ["-o", path.join(f.root, "citrate")]]) {
      expect(run(args, "citrate").status).toBe(64);
    }
    expect(fs.existsSync(calls)).toBe(false);
    expect(run(["-v"], "citrate").status).toBe(0);
    expect(run(["--version"], "citrate").status).toBe(0);
    const probe = ["-o", "libhost.dylib", "macro.o"];
    expect(run(probe, undefined).status).toBe(0);
    const args = ["one object.o", "-o", out, "-Wl,-reproducible"];
    expect(run(args, "citrate").status).toBe(0);
    expect(fs.readFileSync(calls, "utf8").trim().split("\n")).toEqual([
      "call", "-v", "call", "--version", "call", ...probe, "call", ...args, "-Xlinker", "-oso_prefix", "-Xlinker", physical + "/",
    ]);
  });

  it("rejects a competing native Mac ARM linker and leaves other targets unchanged", () => {
    const f = fixture();
    const refused = nodeBuild(f, armMac, { CC: compilerFixture(f), [linkerKey]: "other" });
    expect(refused.status).not.toBe(0);
    expect(refused.stderr).toMatch(/conflicting flags or linker/);
    expect(fs.existsSync(path.join(f.root, "cargo-ran"))).toBe(false);
    const linux = "aarch64-unknown-linux-gnu";
    for (const [target, host] of [[armMac, linux], [linux, linux], ["x86_64-apple-darwin", "x86_64-apple-darwin"]]) {
      const g = fixture();
      const r = nodeBuild(g, target, { CC: compilerFixture(g), CITRATE_BUILD_HOST_TRIPLE: host, [linkerKey]: undefined });
      expect(r.status, r.stderr).toBe(0);
      expect(cargoEnv(g)[linkerKey]).toBeUndefined();
      expect(cargoEnv(g).RUSTFLAGS).not.toContain("-Wl,-reproducible");
    }
  });

  it("rejects compiler overrides, commands and recursion before starting Cargo", () => {
    for (const env of [{ HOST_CC: "cc" }, { ["CC_" + HOST.replaceAll("-", "_")]: "cc" },
        { CC: "cc -O3" }, { CC: path.join(here, "native-cc", "citrate-cc") }]) {
      const f = fixture();
      const r = nodeBuild(f, HOST, env);
      expect(r.status).not.toBe(0);
      expect(r.stderr).toMatch(/native node|recursive native compiler/);
      expect(fs.existsSync(path.join(f.root, "cargo-ran"))).toBe(false);
    }
  });

  it("requests deterministic PE metadata only for the new native MSVC node with the static CRT", () => {
    const f = fixture();
    const target = "x86_64-pc-windows-msvc";
    const r = nodeBuild(f, target, { CC: "cl", CFLAGS: "-O2", CXXFLAGS: "-O1" });
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    expect(env.CFLAGS).toBe("-O2");
    expect(env.CXXFLAGS).toBe("-O1");
    expect(env.CC).toBe("cl");
    expect(env.RUSTFLAGS.split(" ")).toEqual(expect.arrayContaining([
      "-Ctarget-feature=+crt-static", "-Clink-arg=-Brepro", "-Clink-arg=-PDBALTPATH:%_PDB%",
    ]));
    expect(fs.readFileSync(path.join(f.root, "cargo-args"), "utf8")).toContain("--target " + target);
  });

  it("keeps the existing 1.96 Windows and cross-target C recipe", () => {
    for (const [target, host, rust] of [
      ["x86_64-pc-windows-msvc", "x86_64-pc-windows-msvc", "1.96.0"],
      ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "1.101.0"],
      ["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu", "1.101.0"],
    ]) {
      const f = fixture();
      const r = nodeBuild(f, target, { CITRATE_BUILD_HOST_TRIPLE: host, CC: "other-compiler", CFLAGS: "-O2" },
        rust);
      expect(r.status, r.stderr).toBe(0);
      const env = cargoEnv(f);
      expect(env.CC).toBe("other-compiler");
      expect(env.RUSTFLAGS).not.toContain("-Brepro");
      expect(env.CFLAGS).toMatch(/^-O2 -ffile-prefix-map=/);
    }
  });

  it("builds the pinned rev, not the checkout's HEAD, and records the full rev and digest", () => {
    const f = fixture();
    const r = cluster(f);
    expect(r.status, r.stderr).toBe(0);
    expect(fs.readFileSync(installed(f, "cluster-daemon"), "utf8")).toBe(builtBytes("A"));
    const prov = fs.readFileSync(`${installed(f, "cluster-daemon")}.provenance`, "utf8");
    expect(prov).toContain(`@${f.revA}`);
    expect(prov).toContain(`sha256=${sha256(builtBytes("A"))}`);
    // The checkout itself is untouched: still on B.
    expect(git(f.co, "rev-parse", "HEAD")).toBe(f.revB);
  });

  it("refuses bytes whose digest differs from the pin, and installs nothing", () => {
    const f = fixture();
    f.cluster.artifacts[HOST].sha256 = sha256(builtBytes("B"));
    f.save();
    const r = cluster(f);
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/digest mismatch for cluster-daemon/);
    expect(fs.existsSync(installed(f, "cluster-daemon"))).toBe(false);
  });

  it("keeps the previously installed binary when a rebuild does not match", () => {
    const f = fixture();
    fs.mkdirSync(f.out, { recursive: true });
    fs.writeFileSync(installed(f, "cluster-daemon"), "previous");
    f.cluster.artifacts[HOST].sha256 = "0".repeat(64);
    f.save();
    const r = cluster(f);
    expect(r.status).not.toBe(0);
    expect(fs.readFileSync(installed(f, "cluster-daemon"), "utf8")).toBe("previous");
  });

  it("refuses a target with no pin before building anything", () => {
    const f = fixture();
    f.cluster.artifacts = { "riscv64gc-unknown-linux-gnu": { sha256: "0".repeat(64), evidence: "test" } };
    f.save();
    const r = cluster(f);
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/no pin for cluster-daemon on/);
    expect(fs.existsSync(path.join(f.root, "cargo-ran"))).toBe(false);
    expect(fs.existsSync(installed(f, "cluster-daemon"))).toBe(false);
  });

  it("refuses a pinned rev the checkout does not have", () => {
    const f = fixture();
    f.cluster.source.rev = "1".repeat(40);
    f.save();
    const r = cluster(f);
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/does not have the pinned commit 1{40}/);
    expect(fs.existsSync(installed(f, "cluster-daemon"))).toBe(false);
  });

  it("refuses a build tree with local changes", () => {
    const f = fixture();
    expect(cluster(f, "--print-digest").status).toBe(0);
    const src = path.join(f.root, "cb", `cluster-daemon-${f.revA.slice(0, 12)}`, "src");
    fs.writeFileSync(path.join(src, "payload.txt"), "tampered\n");
    const r = cluster(f);
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/has local changes/);
    expect(fs.existsSync(installed(f, "cluster-daemon"))).toBe(false);
  });

  it("--print-digest prints the digest of the pinned build and installs nothing", () => {
    const f = fixture();
    f.cluster.artifacts = {};
    f.save();
    const r = cluster(f, "--print-digest");
    expect(r.status, r.stderr).toBe(0);
    const last = r.stdout.trim().split("\n").pop().split(" ");
    expect(last.slice(0, 3)).toEqual(["cluster-daemon", HOST, sha256(builtBytes("A"))]);
    expect(fs.existsSync(installed(f, "cluster-daemon"))).toBe(false);
  });

  it("builds a reproducible component with the commit time, UTC, the C locale and remapped paths", () => {
    const f = fixture();
    f.cluster.build.reproducible = true;
    f.save();
    const r = cluster(f, "--print-digest");
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    expect(env.SOURCE_DATE_EPOCH).toBe(git(f.co, "log", "-1", "--format=%ct", f.revA));
    expect(env.TZ).toBe("UTC");
    expect(env.LC_ALL).toBe("C");
    const tree = fs.realpathSync(path.join(f.root, "cb", `cluster-daemon-${f.revA.slice(0, 12)}`));
    expect(env.RUSTFLAGS.split(" ")).toEqual(expect.arrayContaining([`--remap-path-prefix=${tree}=/build`, `--remap-path-prefix=${fs.realpathSync(f.cargoHome)}=/cargo`]));
  });

  // LQ's third node cause (2026-11-30): with --target, cargo applies RUSTFLAGS (and so the
  // --remap-path-prefix flags) to the target only, never to build scripts and proc macros, which
  // then embed the build root (halo2curves' proc-macro deps). A reproducible build for the host's
  // own triple therefore runs without --target, so every artifact gets the remaps; a cross build
  // keeps --target (its host artifacts do not reach the binary's bytes in the measured sidecars).
  it("a reproducible build for the host triple runs without --target, so build scripts and proc macros get the remaps", () => {
    const f = fixture();
    f.cluster.build.reproducible = true;
    f.save();
    const r = runScript(f, "build-cluster-daemon.sh", ["--cluster", f.co, "--target", HOST, "--out-dir", f.out, "--print-digest"], { CITRATE_BUILD_HOST_TRIPLE: HOST });
    expect(r.status, r.stderr).toBe(0);
    const args = fs.readFileSync(path.join(f.root, "cargo-args"), "utf8");
    expect(args).not.toMatch(/--target/);
    expect(args).toMatch(/--locked/);
    // The binary is found at target/release (no triple dir; the build would fail otherwise) and its
    // digest printed under the target triple.
    expect(r.stdout.trim().split("\n").pop()).toMatch(new RegExp(`^cluster-daemon ${HOST} [0-9a-f]{64} `));
  });

  it("a reproducible cross build, and any non-reproducible build, keep --target", () => {
    const f = fixture();
    f.cluster.build.reproducible = true;
    f.save();
    const cross = runScript(f, "build-cluster-daemon.sh", ["--cluster", f.co, "--target", HOST, "--out-dir", f.out, "--print-digest"], { CITRATE_BUILD_HOST_TRIPLE: "riscv64gc-unknown-linux-gnu" });
    expect(cross.status, cross.stderr).toBe(0);
    expect(fs.readFileSync(path.join(f.root, "cargo-args"), "utf8")).toMatch(new RegExp(`--target ${HOST}`));
    const g = fixture();
    g.cluster.build.reproducible = false;
    g.save();
    const plain = runScript(g, "build-cluster-daemon.sh", ["--cluster", g.co, "--target", HOST, "--out-dir", g.out, "--print-digest"], { CITRATE_BUILD_HOST_TRIPLE: HOST });
    expect(plain.status, plain.stderr).toBe(0);
    expect(fs.readFileSync(path.join(g.root, "cargo-args"), "utf8")).toMatch(new RegExp(`--target ${HOST}`));
  });

  it("a reproducible build remaps the build tree and CARGO_HOME for C and C++ too (CFLAGS, CXXFLAGS; LQ-WP08j)", () => {
    // OpenSSL (openssl-src), zlib and blst compile through the cc crate, which reads CFLAGS and
    // CXXFLAGS; without the remap their objects embed the build root (two roots, two hashes).
    const f = fixture();
    f.cluster.build.reproducible = true;
    f.save();
    const r = runScript(f, "build-cluster-daemon.sh", ["--cluster", f.co, "--target", HOST, "--out-dir", f.out, "--print-digest"], { CFLAGS: "-O2" });
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    const tree = fs.realpathSync(path.join(f.root, "cb", `cluster-daemon-${f.revA.slice(0, 12)}`));
    for (const v of ["CFLAGS", "CXXFLAGS"]) {
      expect(env[v], v).toBeDefined();
      expect(env[v].split(" "), v).toEqual(expect.arrayContaining([`-ffile-prefix-map=${tree}=/build`, `-ffile-prefix-map=${fs.realpathSync(f.cargoHome)}=/cargo`]));
    }
    expect(env.CFLAGS.split(" ")[0]).toBe("-O2"); // the caller's C flags are kept, the remap appended
  });

  it("a reproducible build ignores rustflags from the caller's environment", () => {
    const f = fixture();
    f.cluster.build.reproducible = true;
    f.save();
    const r = runScript(f, "build-cluster-daemon.sh", ["--cluster", f.co, "--target", HOST, "--out-dir", f.out, "--print-digest"], {
      RUSTFLAGS: "-C target-cpu=native",
      CARGO_ENCODED_RUSTFLAGS: "-Ctarget-cpu=native",
    });
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    expect(env.RUSTFLAGS).not.toMatch(/target-cpu/);
    expect(env.CARGO_ENCODED_RUSTFLAGS).toBeUndefined();
  });

  it("a reproducible build keeps the target's rustflags from build.env", () => {
    const f = fixture();
    f.cluster.build.reproducible = true;
    const tvar = `CARGO_TARGET_${HOST.toUpperCase().replace(/[.-]/g, "_")}_RUSTFLAGS`;
    f.cluster.build.env = { ...(f.cluster.build.env || {}), [tvar]: "-Ctarget-feature=+crt-static", CARGO_TARGET_NOT_THIS_ONE_RUSTFLAGS: "-Cother" };
    f.save();
    const r = cluster(f, "--print-digest");
    expect(r.status, r.stderr).toBe(0);
    const flags = cargoEnv(f).RUSTFLAGS.split(" ");
    expect(flags[0]).toBe("-Ctarget-feature=+crt-static");
    expect(flags).not.toContain("-Cother");
    expect(flags.some((x) => x.startsWith("--remap-path-prefix="))).toBe(true);
  });

  it("a reproducible host build that keeps target rustflags (the Windows +crt-static) keeps --target, so they never reach proc macros", () => {
    const f = fixture();
    f.cluster.build.reproducible = true;
    const tvar = `CARGO_TARGET_${HOST.toUpperCase().replace(/[.-]/g, "_")}_RUSTFLAGS`;
    f.cluster.build.env = { ...(f.cluster.build.env || {}), [tvar]: "-Ctarget-feature=+crt-static" };
    f.save();
    const r = runScript(f, "build-cluster-daemon.sh", ["--cluster", f.co, "--target", HOST, "--out-dir", f.out, "--print-digest"], { CITRATE_BUILD_HOST_TRIPLE: HOST });
    expect(r.status, r.stderr).toBe(0);
    expect(fs.readFileSync(path.join(f.root, "cargo-args"), "utf8")).toMatch(new RegExp(`--target ${HOST}`));
  });

  it("leaves the build environment alone for a component that is not marked reproducible", () => {
    const f = fixture();
    // The release manifest marks every cargo component reproducible (owner P0, 2026-11-30); this
    // case is about one that is not, so the fixture turns it off.
    f.cluster.build.reproducible = false;
    f.save();
    const r = cluster(f, "--print-digest");
    expect(r.status, r.stderr).toBe(0);
    const env = cargoEnv(f);
    expect(env.SOURCE_DATE_EPOCH).toBeUndefined();
    expect(env.RUSTFLAGS).toBeUndefined();
    expect(env.RUSTUP_TOOLCHAIN).toBe(f.m.toolchain.rust);
  });

  it("builds with a component's own toolchain when it pins one", () => {
    const f = fixture();
    f.cluster.build.toolchain = "1.99.1";
    f.save();
    const r = cluster(f, "--print-digest");
    expect(r.status, r.stderr).toBe(0);
    expect(cargoEnv(f).RUSTUP_TOOLCHAIN).toBe("1.99.1");
    expect(r.stdout).toMatch(/toolchain : 1\.99\.1/);
  });

  it("fetches a pinned download, checks archive and binary, and installs it", () => {
    const f = fixture();
    const r = kubo(f);
    expect(r.status, r.stderr).toBe(0);
    expect(fs.existsSync(installed(f, "ipfs"))).toBe(true);
    expect(fs.readFileSync(installed(f, "ipfs"), "utf8")).toBe("#!/bin/sh\necho kubo\n");
  });

  it("refuses a download whose archive differs from the pin", () => {
    const f = fixture();
    fs.appendFileSync(f.archive, "x");
    const r = kubo(f);
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/archive digest mismatch/);
    expect(fs.existsSync(installed(f, "ipfs"))).toBe(false);
  });

  it("refuses a download whose binary differs from the pin", () => {
    const f = fixture();
    f.kubo.artifacts[HOST].sha256 = "0".repeat(64);
    f.save();
    const r = kubo(f);
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/digest mismatch for kubo/);
    expect(fs.existsSync(installed(f, "ipfs"))).toBe(false);
  });

  // L0-WP24j: a .zip download (Kubo on Windows) is extracted by unzip when the host has it, else by
  // Python's zipfile, else by bsdtar; with none of them the script fails closed and installs nothing.
  // The GitHub windows-2022 image 20261207.648 dropped unzip from Git Bash (release-windows run
  // 48520867925: "build-component.sh: line 221: unzip: command not found"). Each case runs the script
  // on a PATH that mirrors the host's minus the named tools.
  // Skipped only on a host without python3, which builds the zip fixture (CI runners have it), #1667.
  describe.skipIf(!has("python3"))("a .zip download without unzip", () => {
    /** The fixture's Kubo archive as a .zip (kubo/ipfs), pinned in place of the tarball. */
    const zipFixture = () => {
      const f = fixture();
      const zip = path.join(f.root, "kubo.zip");
      const r = spawnSync("python3", ["-c", "import sys,zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w') as z: z.write(sys.argv[2], 'kubo/ipfs')", zip, path.join(f.root, "kubo-src", "kubo", "ipfs")]);
      expect(r.status).toBe(0);
      f.kubo.artifacts[HOST].url = `file://${zip}`;
      f.kubo.artifacts[HOST].archive_sha256 = sha256(fs.readFileSync(zip));
      f.save();
      return { ...f, zip };
    };
    /** A PATH dir holding a link to every command on PATH except `without` (first one found wins). */
    const pathWithout = (f, without) => {
      const farm = path.join(f.root, `path-without-${without.join("-")}`);
      fs.mkdirSync(farm);
      for (const dir of [f.bin, ...process.env.PATH.split(path.delimiter)]) {
        let names = [];
        try {
          names = fs.readdirSync(dir);
        } catch {
          continue;
        }
        for (const n of names) {
          if (without.includes(n) || fs.existsSync(path.join(farm, n))) continue;
          try {
            fs.symlinkSync(path.join(dir, n), path.join(farm, n));
          } catch {
            // a name another dir already provided, or an unreadable entry
          }
        }
      }
      return farm;
    };
    const kuboOn = (f, PATH) => runScript(f, "build-component.sh", ["kubo", "--target", HOST, "--out-dir", f.out], { PATH });

    it("extracts with Python's zipfile when unzip is missing", () => {
      const f = zipFixture();
      const r = kuboOn(f, pathWithout(f, ["unzip"]));
      expect(r.status, r.stderr).toBe(0);
      expect(r.stdout).toMatch(/zip: python/);
      expect(fs.readFileSync(installed(f, "ipfs"), "utf8")).toBe("#!/bin/sh\necho kubo\n");
    });

    // Skipped on a host without bsdtar (Linux runners lack it; macOS has it), #1667.
    it.skipIf(!has("bsdtar"))("extracts with bsdtar when unzip and Python are missing", () => {
      const f = zipFixture();
      const r = kuboOn(f, pathWithout(f, ["unzip", "python3", "python"]));
      expect(r.status, r.stderr).toBe(0);
      expect(r.stdout).toMatch(/zip: bsdtar/);
      expect(fs.readFileSync(installed(f, "ipfs"), "utf8")).toBe("#!/bin/sh\necho kubo\n");
    });

    it("fails closed, installing nothing, when no zip tool exists", () => {
      const f = zipFixture();
      const r = kuboOn(f, pathWithout(f, ["unzip", "python3", "python", "bsdtar"]));
      expect(r.status).not.toBe(0);
      expect(r.stderr).toMatch(/no zip extractor/);
      expect(fs.existsSync(installed(f, "ipfs"))).toBe(false);
    });

    it("still refuses a zip whose archive differs from the pin, before extracting", () => {
      const f = zipFixture();
      fs.appendFileSync(f.zip, "x");
      const r = kuboOn(f, pathWithout(f, ["unzip"]));
      expect(r.status).not.toBe(0);
      expect(r.stderr).toMatch(/archive digest mismatch/);
      expect(r.stdout).not.toMatch(/zip: /);
      expect(fs.existsSync(installed(f, "ipfs"))).toBe(false);
    });

    it("refuses a zip that lacks the pinned member", () => {
      const f = zipFixture();
      f.kubo.artifacts[HOST].member = "kubo/not-there";
      f.save();
      const r = kuboOn(f, pathWithout(f, ["unzip"]));
      expect(r.status).not.toBe(0);
      expect(fs.existsSync(installed(f, "ipfs"))).toBe(false);
    });
  });

  // Nested so it shares the block's CAN_RUN guard (git, bash, tar, shasum, curl on the host).
  describe("check-reproducible.sh: two clean builds in two build roots", () => {
  it("fails when the bytes depend on the build root, and names both digests", () => {
    const f = fixture();
    f.cluster.build.reproducible = false; // the recipe off: the build root leaks into the bytes
    f.save();
    fs.mkdirSync(path.join(f.root, "tmp"));
    pathEmbeddingCargo(f);
    const r = checkRepro(f);
    expect(r.status).toBe(1);
    expect(r.stdout + r.stderr).toMatch(/NOT reproducible/);
    expect((r.stdout.match(/\b[0-9a-f]{64}\b/g) || []).length).toBeGreaterThanOrEqual(2);
  });

  it("passes for a reproducible component whose only difference was the build root", () => {
    const f = fixture();
    fs.mkdirSync(path.join(f.root, "tmp"));
    pathEmbeddingCargo(f);
    f.cluster.build.reproducible = true;
    f.save();
    const r = checkRepro(f);
    expect(r.status, r.stdout + r.stderr).toBe(0);
    expect(r.stdout).toMatch(/reproducible: cluster-daemon .* [0-9a-f]{64}/);
  });

  it("removes the build roots it made and installs nothing", () => {
    const f = fixture();
    fs.mkdirSync(path.join(f.root, "tmp"));
    f.cluster.build.reproducible = true;
    f.save();
    expect(checkRepro(f).status).toBe(0);
    expect(fs.readdirSync(path.join(f.root, "tmp"))).toEqual([]);
    expect(fs.existsSync(path.join(f.root, "cb"))).toBe(false);
    expect(fs.existsSync(f.out)).toBe(false);
  });

  it("fails for a component with no cargo build", () => {
    const f = fixture();
    fs.mkdirSync(path.join(f.root, "tmp"));
    const r = runScript(f, "check-reproducible.sh", ["kubo", "--target", HOST], { TMPDIR: path.join(f.root, "tmp") });
    expect(r.status).not.toBe(0);
    expect(r.stderr).toMatch(/only cargo components/);
  });
});
});
