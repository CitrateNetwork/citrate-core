// @vitest-environment node
//
// created: 2026-11-29 | branch: feat/v60-lq-wp17b-cargo-overrides
// author: Larry Klosowski (LQ lane, LQ-WP17b; Claude Opus 5.5)
// status: active
//
// LQ-WP17b: scripts/ci/lq/cargo-overrides.mjs, a tree rule of lq / ratchet's static part. A workflow
// builds Rust exactly as Cargo.lock and the checked-in cargo config say: every cargo build-type
// command and every `tauri build` is --locked (or --frozen), and no workflow passes cargo --config,
// -Z, a runner swap, a build-changing env override or a .cargo/config write.
import { describe, expect, it } from "vitest";
import { cargoFindings, selfTest } from "./cargo-overrides.mjs";

const wf = (run, extra = "") => `name: x\non: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n${extra}    steps:\n      - run: |\n          ${run.split("\n").join("\n          ")}\n`;
const at = (text, file = ".github/workflows/x.yml") => cargoFindings([{ path: file, text }]);

describe("every cargo build and tauri build is locked", () => {
  it.each([
    "cargo build --release -p citrate-node",
    "cargo test --workspace",
    "cargo clippy --all-targets -- -D warnings",
    "cargo install cargo-audit",
    "cargo run --bin x",
    "cargo check",
    "npx tauri build --target x86_64-unknown-linux-gnu",
    "npx tauri build --config a.json -- --release",
    "npx tauri build \\\n  --config a.json",
  ])("%j is refused", (cmd) => {
    const f = at(wf(cmd));
    expect(f.length, cmd).toBeGreaterThan(0);
    expect(f[0].msg).toMatch(/--locked/);
  });
  it.each([
    "cargo build --release --locked -p citrate-node",
    "cargo test --workspace --frozen",
    "cargo clippy --workspace --all-targets --locked -- -D warnings",
    "cargo fmt --all -- --check",
    "cargo audit --ignore RUSTSEC-2025-0055",
    "npx tauri build --target x --config a.json -- --locked",
    "npx tauri build --no-sign \\\n  --config a.json \\\n  --config '{\"bundle\":{}}' -- --locked",
    "cmake --build b --config Release",
    "echo 'cargo build is in a message only'",
  ])("%j passes", (cmd) => {
    expect(at(wf(cmd))).toEqual([]);
  });
  it("--locked inside tauri's own args (before --) does not count for cargo", () => {
    expect(at(wf("npx tauri build --locked"))[0].msg).toMatch(/after `--`/);
  });
});

describe("no cargo config, toolchain or runner override", () => {
  it.each([
    ["cargo build --locked --config 'profile.release.debug=true'", /--config/],
    ["cargo --config net.offline=true build --locked", /--config/],
    ["npx tauri build -- --locked --config patch.x.y=1", /--config/],
    ["cargo build --locked -Zbuild-std", /-Z/],
    ["npx tauri build --runner cross -- --locked", /runner/],
    ["npx tauri build -r cross -- --locked", /runner/],
    ["npx tauri build --config '{\"build\":{\"runner\":\"x\"}}' -- --locked", /runner/],
  ])("%j is refused", (cmd, want) => {
    const f = at(wf(cmd));
    expect(f.map((x) => x.msg).join("\n"), cmd).toMatch(want);
  });
});

describe("no build-changing env override or .cargo/config write", () => {
  it.each([
    ["a job env key", wf("cargo build --locked", "    env:\n      RUSTFLAGS: -C debuginfo=2\n")],
    ["a step export", wf("export CARGO_PROFILE_RELEASE_LTO=false\ncargo build --locked")],
    ["an inline assignment", wf("CARGO_BUILD_TARGET=x cargo build --locked")],
    ["a GITHUB_ENV write", wf('echo "RUSTC_WRAPPER=sccache" >> "$GITHUB_ENV"')],
    ["a PowerShell assignment", wf("$env:CARGO_ENCODED_RUSTFLAGS = 'x'")],
    ["a target linker", wf("export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=evil")],
    ["a source replacement", wf("export CARGO_SOURCE_CRATES_IO_REPLACE_WITH=mirror")],
    ["a registry", wf("export CARGO_REGISTRIES_X_INDEX=https://x")],
    ["CARGO_HOME", wf("export CARGO_HOME=/tmp/h")],
    ["RUSTC_BOOTSTRAP", wf("RUSTC_BOOTSTRAP=1 cargo build --locked")],
    ["a .cargo/config write", wf("printf '[build]\\n' > .cargo/config.toml")],
    ["a ~/.cargo/config write", wf("cat >> ~/.cargo/config <<X\nX")],
  ])("%s is refused", (_, text) => {
    expect(at(text).length).toBeGreaterThan(0);
  });
  it.each([
    ["CARGO_NET_GIT_FETCH_WITH_CLI", wf("cargo build --locked", "    env:\n      CARGO_NET_GIT_FETCH_WITH_CLI: \"true\"\n")],
    ["CARGO_TERM_COLOR", wf("cargo build --locked", "    env:\n      CARGO_TERM_COLOR: never\n")],
    ["CARGO_TARGET_DIR", wf("cargo build --locked", "    env:\n      CARGO_TARGET_DIR: ${{ github.workspace }}/target\n")],
    ["CARGO_INCREMENTAL", wf("cargo build --locked", "    env:\n      CARGO_INCREMENTAL: \"0\"\n")],
    ["a pinned toolchain (no rust-toolchain.toml; the toolchain action picks it)", wf("cargo +1.98.1 build --locked", "    env:\n      RUSTUP_TOOLCHAIN: \"1.98.1\"\n")],
    ["reading CARGO_HOME", wf('cargo_home="${CARGO_HOME:-$HOME/.cargo}"\nls "$CARGO_HOME"')],
    ["a comment naming RUSTFLAGS", "# RUSTFLAGS: never set here\n" + wf("cargo build --locked")],
  ])("%s passes", (_, text) => {
    expect(at(text)).toEqual([]);
  });
});

describe("scope and report", () => {
  it("reads .yml and .yaml workflows only, and names the file and line", () => {
    expect(at("cargo build\n", "docs/x.md")).toEqual([]);
    const f = at(wf("cargo build"), ".github/workflows/y.yaml");
    expect(f[0].file).toBe(".github/workflows/y.yaml");
    expect(f[0].line).toBe(8);
  });
  it("--self-test passes", () => {
    expect(selfTest().failures).toEqual([]);
  });
});
