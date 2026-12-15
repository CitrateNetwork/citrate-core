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

// Review of #1059: every one of these got an unlocked or overridden build through with no finding.
describe("review bypasses are refused", () => {
  it.each([
    ["a double-quoted run scalar", 'name: x\njobs:\n  a:\n    steps:\n      - run: "cargo build --release"\n'],
    ["a single-quoted run scalar", "name: x\njobs:\n  a:\n    steps:\n      - run: 'cargo build --release'\n"],
    ["cargo b", wf("cargo b --release")],
    ["cargo t", wf("cargo t")],
    ["cargo r", wf("cargo r")],
    ["cargo update before a locked build", wf("cargo update && cargo build --locked")],
    ["cargo generate-lockfile", wf("cargo generate-lockfile && cargo build --locked")],
    ["cargo add", wf("cargo add serde && cargo build --locked")],
    ["rm Cargo.lock", wf("rm Cargo.lock && cargo build --release --locked")],
    ["a write over Cargo.lock", wf("cp /tmp/x Cargo.lock && cargo build --locked")],
    ["a trailing comment naming --locked", wf("cargo build --release # --locked")],
    ["a tauri trailing comment", wf("npx tauri build # -- --locked")],
    ["a quoted env key", wf("cargo build --locked", '    env:\n      "RUSTFLAGS": -Cx\n')],
    ["an env flow map", wf("cargo build --locked", "    env: {RUSTFLAGS: -Cx}\n")],
    ["RUSTFLAGS+=", wf("RUSTFLAGS+=' -Cx'\ncargo build --locked")],
    ["PowerShell SetEnvironmentVariable", wf("[Environment]::SetEnvironmentVariable('RUSTFLAGS', '-Cx')")],
    ["PowerShell Set-Item env:", wf("Set-Item -Path env:RUSTC_WRAPPER -Value x")],
    ["PowerShell New-Item Env:", wf("New-Item -Path Env:\\RUSTFLAGS -Value x")],
    ["a lowercase PowerShell name", wf("$env:rustflags = '-Cx'")],
    ["a flow-map step", "name: x\njobs:\n  a:\n    steps:\n      - { name: b, run: cargo build }\n"],
    ["a quoted run key", 'name: x\njobs:\n  a:\n    steps:\n      - "run": cargo build\n'],
    ["sudo cargo", wf("sudo cargo build")],
    ["nice cargo", wf("nice -n 5 cargo build")],
    ["a path-qualified cargo", wf("~/.cargo/bin/cargo build")],
    ["an absolute cargo", wf("/usr/bin/cargo build")],
    ["rustup run", wf("rustup run stable cargo build")],
    ["bash -c", wf("bash -c 'cargo build --release'")],
    ["npm run tauri -- build", wf("npm run tauri -- build")],
    ["npx @tauri-apps/cli build", wf("npx @tauri-apps/cli build")],
  ])("%s", (_, text) => {
    expect(at(text).length, text).toBeGreaterThan(0);
  });
  it.each([
    ["a locked build in a quoted scalar", 'name: x\njobs:\n  a:\n    steps:\n      - run: "cargo build --release --locked"\n'],
    ["a comment after a locked build", wf("cargo build --locked # release")],
    ["bash -c with a locked build", wf("bash -c 'cargo build --locked'")],
    ["npm run tauri -- build -- --locked", wf("npm run tauri -- build -- --locked")],
    ["reading Cargo.lock", wf("sha256sum Cargo.lock")],
  ])("%s passes", (_, text) => {
    expect(at(text)).toEqual([]);
  });
});

// Review round 2 of #1059: the scan is fail closed. Every cargo or tauri word on a command line is
// judged, inside quotes, $(...), eval and bash -c bodies too, whatever precedes it.
describe("review round 2: any cargo or tauri word on a command line is judged", () => {
  it.each([
    ["if cargo build", wf("if cargo build --release; then echo ok; fi")],
    ["for ... do cargo build", wf("for i in 1; do cargo build --release; done")],
    ["! cargo build", wf("! cargo build --release")],
    ["{ cargo build; }", wf("{ cargo build --release; }")],
    ["timeout 600 cargo build", wf("timeout 600 cargo build --release")],
    ["time -p cargo build", wf("time -p cargo build")],
    ["bash -lc", wf('bash -lc "cargo build --release"')],
    ["bash -ec", wf('bash -ec "cargo build --release"')],
    ["eval", wf('eval "cargo build --release"')],
    ["a substitution in double quotes", wf('echo "$(cargo build --release)"')],
    ["piped to bash", wf('echo "cargo build" | bash')],
    ["PowerShell & cargo", wf("& cargo build --release")],
    ["PowerShell & \"cargo\"", wf('& "cargo" build')],
    ["cargo.exe", wf("cargo.exe build")],
    ["cargo nextest", wf("cargo nextest run")],
    ["cargo llvm-cov", wf("cargo llvm-cov")],
    ["cargo metadata before a locked build", wf("cargo metadata --format-version 1 && cargo build --locked")],
    ["cargo tree", wf("cargo tree")],
    ["git checkout onto Cargo.lock", wf("git checkout other -- Cargo.lock")],
    ["curl -o Cargo.lock", wf("curl -sL -o Cargo.lock https://x")],
    ["a lowercase YAML env key", wf("cargo build --locked", "    env:\n      rustflags: -Cx\n")],
    ["npx @tauri-apps/cli@2 build", wf("npx --yes @tauri-apps/cli@2 build")],
    ["a message piped into a shell", wf("echo 'cargo build --release' | sh")],
  ])("%s is refused", (_, text) => {
    expect(at(text).length, text).toBeGreaterThan(0);
  });
  it.each([
    ["echo naming RUSTC: in a message", wf('echo "RUSTC: $(rustc -V)"')],
    ["a message naming cargo fetch", wf('echo "a git credential is on disk after cargo fetch; refusing" >&2')],
    ["cargo metadata --no-deps", wf("cargo metadata --no-deps --format-version 1")],
    ["a path filter naming Cargo.lock", 'on:\n  pull_request:\n    paths:\n      - "Cargo.lock"\n'],
    ["timeout with a locked build", wf("timeout 600 cargo build --release --locked")],
    ["a tauri --config JSON before -- --locked", wf("npx tauri build --config '{\"bundle\":{\"createUpdaterArtifacts\":false}}' -- --locked")],
  ])("%s passes", (_, text) => {
    expect(at(text), text).toEqual([]);
  });
});

// Review round 3 of #1059.
describe("review round 3", () => {
  it.each([
    ["a lone & runs two commands", wf("cargo build --release & cargo test --locked")],
    ["a later --locked on another command does not count", wf("cargo build --release & echo --locked")],
    ["a later --locked after another cargo word does not count", wf("cargo build --release; cargo test --locked")],
    ["echo redirected onto Cargo.lock", wf('echo "" > Cargo.lock && cargo build --locked')],
    ["printf redirected onto a nested Cargo.lock", wf("printf x > src-tauri/Cargo.lock")],
  ])("%s is refused", (_, text) => {
    expect(at(text).length, text).toBeGreaterThan(0);
  });
  it("copying the lock out is not a write", () => {
    expect(at(wf('cp Cargo.lock "$RUNNER_TEMP/"'))).toEqual([]);
    expect(at(wf("cp /tmp/x Cargo.lock")).length).toBeGreaterThan(0);
  });
  it.each([["RUSTC_WRAPPER: x", "RUSTC_WRAPPER"], ["RUSTC_BOOTSTRAP=1 cargo build --locked", "RUSTC_BOOTSTRAP"]])("%s names %s", (line, name) => {
    const f = at(wf("true", `    env: {${line.includes(":") ? line : "X: y"}}\n`).replace("true", line.includes(":") ? "true" : line));
    expect(f.map((x) => x.msg).join("\n")).toContain(`sets ${name},`);
  });
});

// Review round 4 of #1059 (pool): unknown subcommands and quote joins.
describe("review round 4: every cargo invocation is locked unless it is read-only", () => {
  it.each([
    ["cargo auditable build", wf("cargo auditable build --release")],
    ["cargo hack build", wf("cargo hack build")],
    ["cargo zigbuild", wf("cargo zigbuild --release")],
    ["cargo xtask dist", wf("cargo xtask dist")],
    ["cargo tarpaulin", wf("cargo tarpaulin")],
    ["xargs cargo with no visible subcommand", wf("echo build | xargs cargo")],
    ["ca''rgo", wf("ca''rgo build --release")],
    ['ca""rgo', wf('ca""rgo build --release')],
    ["c\\argo", wf("c\\argo build --release")],
    ["printf -v RUSTFLAGS", wf("printf -v RUSTFLAGS %s -Cx; export RUSTFLAGS")],
    ["read RUSTFLAGS", wf("read RUSTFLAGS <<< -Cx")],
    ["a bare export of a listed name", wf("export RUSTFLAGS")],
    ["declare -x of a listed name", wf("declare -x RUSTC_WRAPPER")],
    ["perl -pi on Cargo.lock", wf("perl -pi -e 's/a/b/' Cargo.lock")],
    ["python writing Cargo.lock", wf(`python3 -c "open('Cargo.lock','w')"`)],
  ])("%s is refused", (_, text) => {
    expect(at(text).length, text).toBeGreaterThan(0);
  });
  it.each([
    ["cargo fmt", wf("cargo fmt --all -- --check")],
    ["cargo --version", wf("cargo --version")],
    ["cargo -V", wf("cargo -V")],
    ["cargo --list", wf("cargo --list")],
    ["cargo help", wf("cargo help build")],
    ["cargo locate-project", wf("cargo locate-project")],
    ["cargo audit", wf("cargo audit --ignore RUSTSEC-2025-0055")],
    ["cargo deny", wf("cargo deny check")],
    ["cargo metadata --no-deps", wf("cargo metadata --no-deps --format-version 1")],
    ["cargo auditable build --locked", wf("cargo auditable build --release --locked")],
    ["quoted args stay args", wf('cargo build --locked --features "a b"')],
  ])("%s passes", (_, text) => {
    expect(at(text), text).toEqual([]);
  });
});

// Round 4 follow-up: a multi-line single-quoted script body handed to node/python/jq/awk is data,
// so its identifiers are not commands; a body handed to a shell is still read.
describe("multi-line script bodies", () => {
  const block = (lines) => `name: x\njobs:\n  a:\n    steps:\n      - run: |\n${lines.map((l) => `          ${l}`).join("\n")}\n`;
  it("an inline node script that names cargo is data", () => {
    expect(at(block(["node -e '", "  const cargo = {};", "  // cargo with no filter: refuse it", "'", "echo done"]))).toEqual([]);
  });
  it("a multi-line bash -c body is still read", () => {
    expect(at(block(["bash -c '", "  cargo build --release", "'"])).length).toBeGreaterThan(0);
  });
  it("the quote state ends with the run block (a stray quote in a step name cannot hide a later build)", () => {
    const text = "name: x\njobs:\n  a:\n    steps:\n      - name: it's\n        run: |\n          node -e '\n          '\n      - run: cargo build --release\n";
    expect(at(text).length).toBeGreaterThan(0);
  });
  it("after the body closes, the rest of the block is read again", () => {
    expect(at(block(["node -e '", "  x()", "'", "cargo build --release"])).length).toBeGreaterThan(0);
  });
});

describe("script bodies still refuse what they could do", () => {
  const block = (lines) => `name: x\njobs:\n  a:\n    steps:\n      - run: |\n${lines.map((l) => `          ${l}`).join("\n")}\n`;
  it.each([
    ["a node body that runs cargo", ["node -e '", '  require("child_process").execSync("cargo build --release");', "'"]],
    ["a python body that runs cargo", ["python3 -c '", "import subprocess; subprocess.run([\"cargo\", \"build\"])", "'"]],
    ["a node body that names Cargo.lock", ["node -e '", '  require("fs").writeFileSync("Cargo.lock", "")', "'"]],
  ])("%s is refused", (_, lines) => {
    expect(at(block(lines)).length).toBeGreaterThan(0);
  });
});

// Review round 5 of #1059: the script-body scan follows the shell's quoting, and a command word made
// by expansion (brace, ANSI-C, a variable) is refused.
describe("review round 5", () => {
  const block = (lines) => `name: x\njobs:\n  a:\n    steps:\n      - run: |\n${lines.map((l) => `          ${l}`).join("\n")}\n`;
  it.each([
    ["an apostrophe in a full-line comment", ["# see node 'docs", "cargo build --release", "# end'"]],
    ["an apostrophe in a comment tail", ["echo hi # node's cache", "cargo build --release", "echo \"'\""]],
    ["an apostrophe inside double quotes", ["echo \"node '\"", "cargo build --release", "echo \"'\""]],
    ["an apostrophe inside a heredoc body", ["cat <<EOF", "node '", "EOF", "cargo build --release", "echo \"'\""]],
    ["an interpreter word in an earlier command", ["node a.js; echo '", "cargo build --release", "'"]],
    ["a body that never closes", ["node -e '", "cargo build --release"]],
    ["a body whose closing line runs another command", ["node -e '", "  x()", "'; cargo build --release"]],
    ["a one-line body after a build on the same line", ["cargo build --release && node -e 'x'"]],
    ["a heredoc body (judged as shell)", ["bash <<'EOF'", "cargo build --release", "EOF"]],
  ])("%s does not hide the build", (_, lines) => {
    expect(at(block(lines)).length, lines.join("\n")).toBeGreaterThan(0);
  });
  it.each([
    ["brace expansion {cargo,}", wf("{cargo,} build --release")],
    ["brace expansion {c,}argo", wf("{c,}argo build --release")],
    ["brace expansion {tauri,x} build", wf("npx {tauri,x} build")],
    ["ANSI-C $'\\x63argo'", wf("$'\\x63argo' build --release")],
    ["ANSI-C octal $'\\143argo'", wf("$'\\143argo' build --release")],
    ['a locale string $"cargo"', wf('$"cargo" build --release')],
    ["a variable holding cargo", wf("C=cargo; $C build --release")],
    ["cargo audit fix", wf("cargo audit fix")],
  ])("%s is refused", (_, text) => {
    expect(at(text).length, text).toBeGreaterThan(0);
  });
  it.each([
    ["a node body still is data", block(["node -e '", "  const cargo = {};", "'", "echo done"])],
    ["a heredoc that only prints", block(["cat <<EOF", "hello", "EOF"])],
    ["a brace expansion of paths", wf("cp a/{x,y}.txt out/")],
    ["an ANSI-C string as an argument", wf("cargo build --locked --features $'a b'")],
    ["cargo audit", wf("cargo audit --deny warnings")],
  ])("%s passes", (_, text) => {
    expect(at(text), text).toEqual([]);
  });
});

describe("the RUSTSEC-2026-0620 text guard can read this script", () => {
  it("cargo-overrides.mjs never spells the rustc bootstrap variable as one word", async () => {
    const fs = await import("node:fs");
    const src = fs.readFileSync(new URL("./cargo-overrides.mjs", import.meta.url), "utf8");
    expect(src.includes(["RUSTC", "BOOTSTRAP"].join("_"))).toBe(false);
  });
  it("the env rule still refuses it", () => {
    expect(at(wf(`${["RUSTC", "BOOTSTRAP"].join("_")}=1 cargo build --locked`)).length).toBeGreaterThan(0);
  });
});

// Review round 6 of #1059: a sequence brace expansion makes the command word too; text piped into a
// shell is decoded as printf %b would.
describe("review round 6", () => {
  it.each([
    ["c{a..a}rgo", wf("c{a..a}rgo build --release")],
    ["{c..c}argo", wf("{c..c}argo build --release")],
    ["t{a..a}uri", wf("npx t{a..a}uri build")],
    ["a stepped sequence", wf("c{a..a..1}rgo build --release")],
    ["printf %b piped into bash", wf("printf '%b' 'c\\x61rgo build --release' | bash")],
    ["octal piped into sh", wf("printf '%b' '\\143argo build' | sh")],
  ])("%s is refused", (_, text) => {
    expect(at(text).length, text).toBeGreaterThan(0);
  });
  it.each([
    ["a numeric sequence of file names", wf("touch part{1..3}.txt")],
    ["a locked build next to a sequence", wf("cargo build --locked -p crate{1..2}")],
  ])("%s passes", (_, text) => {
    expect(at(text), text).toEqual([]);
  });
  it("run-time assembly stays a documented edge (X=car; Y=go; $X$Y build)", () => {
    expect(at(wf("X=car; Y=go; $X$Y build --release"))).toEqual([]);
  });
});

// Reviewer-H round 7: text that reaches a shell must not be dismissed as a message.
describe("review round 7: generated shell input fails closed", () => {
  it.each([
    ["script written then executed", "echo 'cargo build --release' > b.sh && bash b.sh"],
    ["tee writes a script then executes it", "echo 'cargo build --release' | tee b.sh; sh b.sh"],
    ["printf percent-s assembly", "printf 'ca%sgo build --release' r | bash"],
    ["base64 decode into bash", "echo Y2FyZ28gYnVpbGQgLS1yZWxlYXNl | base64 -d | bash"],
    ["base64 decode into sh", "echo Y2FyZ28gYnVpbGQgLS1yZWxlYXNl | base64 --decode | sh -s"],
    ["xargs invokes a shell", "echo cargo build --release | xargs -I{} sh -c '{}'"],
    ["rev feeds a shell", "rev <<< 'esaeler-- dliub ograc' | bash"],
  ])("%s is refused", (_, command) => {
    expect(at(wf(command)).length, command).toBeGreaterThan(0);
  });
  it("refuses a script file written and executed later in the same run block", () => {
    const text = "name: x\njobs:\n  a:\n    steps:\n      - run: |\n          printf '%s' 'true' > b.sh\n          bash b.sh\n";
    expect(at(text).length).toBeGreaterThan(0);
  });
  it("refuses a script file written in one step and executed in a later step", () => {
    const text = "name: x\njobs:\n  a:\n    steps:\n      - run: |\n          printf '%s' 'true' > b.sh\n      - run: |\n          bash b.sh\n";
    expect(at(text).some((f) => f.msg.includes("script written"))).toBe(true);
  });
  it("does not carry a generated file into another job", () => {
    const text = "name: x\njobs:\n  a:\n    steps:\n      - run: |\n          printf '%s' 'true' > b.sh\n  b:\n    steps:\n      - run: |\n          bash b.sh\n";
    expect(at(text)).toEqual([]);
  });
  it("allows a checked-in shell script when no step writes it", () => {
    const text = "name: x\njobs:\n  a:\n    steps:\n      - run: |\n          echo ready\n      - run: |\n          bash scripts/ci/checked-in.sh\n";
    expect(at(text)).toEqual([]);
  });
  it.each([
    ["to stderr", 'echo "a git credential is on disk after cargo fetch; refusing" >&2'],
    ["to stderr, descriptor named", 'echo "cargo build --release would run here" 1>&2'],
  ])("a message redirected onto an open descriptor (%s) is still a message", (_, command) => {
    expect(at(wf(command)), command).toEqual([]);
  });
  it.each([
    ["a file", "echo 'cargo build --release' > b.sh"],
    ["a file named like a descriptor", "echo 'cargo build --release' >&2.sh"],
    ["stderr joined to a pipe into a shell", "echo 'cargo build --release' 2>&1 | bash"],
  ])("a message redirected to %s is judged", (_, command) => {
    expect(at(wf(command)).length, command).toBeGreaterThan(0);
  });
  it("refuses an encoded script written to a variable path then executed", () => {
    const text = "name: x\njobs:\n  a:\n    steps:\n      - run: |\n          echo dHJ1ZQ== | base64 -d > \"$RUNNER_TEMP/b.sh\"\n          bash \"$RUNNER_TEMP/b.sh\"\n";
    expect(at(text).length).toBeGreaterThan(0);
  });
});

// LQ-WP22c (review of #1059 at 8054f953, follow-up): more spellings of "run text a step wrote, or
// text made at run time, as a script" are refused; a message onto stdout or stderr stays a message.
describe("review round 8: written or generated scripts reach a shell in more spellings", () => {
  const twoLines = (write, run) => `name: x\njobs:\n  a:\n    steps:\n      - run: |\n          ${write}\n          ${run}\n`;
  it.each([
    ["a shell flag before the file", "bash -e b.sh"],
    ["several shell flags", "sh -x -e b.sh"],
    ["source", "source b.sh"],
    ["the dot command", ". b.sh"],
    ["a path prefix", 'chmod +x b.sh && "$PWD/b.sh"'],
    ["a directory variable", '"$GITHUB_WORKSPACE/b.sh"'],
  ])("a written script run with %s is refused", (_, run) => {
    const text = twoLines("printf 'ca%sgo build --release\\n' r > b.sh", run);
    expect(at(text).some((f) => f.msg.includes("script written")), run).toBe(true);
  });
  it("a written script read (not run) is not refused", () => {
    expect(at(twoLines("printf 'true\\n' > b.sh", "cat b.sh"))).toEqual([]);
  });
  it.each([
    ["an option named --env", 'docker run --env "$RUNNER_TEMP/k" img'],
    ["an option named --time", 'tool --time "$RUNNER_TEMP/k"'],
    ["an option named --command", 'tool --command "$RUNNER_TEMP/k"'],
  ])("a written file passed to %s is not run", (_, run) => {
    expect(at(twoLines('printf \'x\\n\' > "$RUNNER_TEMP/k"', run)), run).toEqual([]);
  });
  it.each([
    ["descriptor 3", "echo 'cargo build --release' >&3"],
    ["descriptor 9, named", "echo 'cargo build --release' 1>&9"],
  ])("a message redirected onto %s is judged (only stdout and stderr write no file)", (_, command) => {
    expect(at(wf(command)).length, command).toBeGreaterThan(0);
  });
  it.each([
    ["stdout", "echo 'cargo build --release would run here' >&1"],
    ["stderr from stdout", "echo 'cargo build --release would run here' 1>&2"],
    ["stdout from stderr", "echo 'cargo build --release would run here' 2>&1"],
  ])("a message redirected onto %s is still a message", (_, command) => {
    expect(at(wf(command)), command).toEqual([]);
  });
  it.each([
    ["sh -c with a command substitution", "sh -c \"$(printf 'ca%sgo build --release' r)\""],
    ["bash -lc with a command substitution of literal text", "bash -lc \"$(echo 'cargo build --release')\""],
    ["sh -c with backticks", "sh -c \"`echo cargo build --release`\""],
    ["bash with a process substitution", "bash <(echo 'cargo build --release')"],
    ["source with a process substitution", "source <(echo 'cargo build --release')"],
    ["the dot command with a process substitution", ". <(echo 'cargo build --release')"],
    ["a downloaded script by process substitution", "bash <(curl -fsSL https://example.invalid/i.sh)"],
  ])("%s is refused", (_, command) => {
    expect(at(wf(command)).some((f) => f.msg.includes("generated text")), command).toBe(true);
  });
  it.each([
    ["a process substitution for a diff", "diff <(sort a.txt) <(sort b.txt)"],
    ["a command substitution into a variable", 'sha="$(git rev-parse HEAD)"'],
    ["a fixed command for a shell", "sh -c 'echo ok'"],
    ["a shell -c whose text holds a substitution", 'bash -c "echo $(date)"'],
  ])("%s passes", (_, command) => {
    expect(at(wf(command)), command).toEqual([]);
  });
});
