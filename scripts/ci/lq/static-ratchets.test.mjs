// @vitest-environment node
//
// LQ-WP17: scripts/ci/lq/static-ratchets.mjs, the diff and tree checks for Rules 1, 5, 7 and 8
// and the IPC surface. Each case builds a small git repository shaped like citrate-core (the
// crate roots, the per-lane command lists and ACLs, removed_commands_tests.rs, the baseline),
// commits a base, applies one change, commits a head and runs the CLI the way CI does
// (`check --root <repo> --base <sha> --head HEAD`). Each refusal case checks the exit code and
// the rule and path it cites, so a missing script cannot pass one. The clean cases prove the same
// change is accepted where the rule allows it (tests, the sim allowlist, a grandfathered name).
import { afterEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT = path.join(here, "static-ratchets.mjs");
const DENY = "#![cfg_attr(not(test), deny(clippy::unwrap_used))]";

const tmp = [];
afterEach(() => {
  for (const d of tmp.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

function git(dir, ...args) {
  const r = spawnSync("git", args, { cwd: dir, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout.trim();
}

function write(dir, rel, text) {
  const p = path.join(dir, rel);
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, text);
}

function lane(paths) {
  return [
    "#[macro_export]",
    "macro_rules! v60_commands_l0 {",
    "    ($($rest:ident)* [$($acc:tt)*]) => {",
    "        $crate::v60_commands_next!($($rest)* [$($acc)*",
    ...paths.map((p) => `            ${p},`),
    "        ])",
    "    };",
    "}",
    "",
  ].join("\n");
}

function acl(names) {
  return [
    "[[permission]]",
    'identifier = "l0-commands"',
    "commands.allow = [",
    ...names.map((n) => `  "${n}",`),
    "]",
    "",
  ].join("\n");
}

const BASE_FILES = {
  "Cargo.toml": '[workspace]\nmembers = ["src-tauri", "kit", "templates/renderer", "components", "crates/*"]\n',
  "src-tauri/src/lib.rs": `${DENY}\nmod config;\nmod commands;\n`,
  "src-tauri/src/main.rs": `${DENY}\nfn main() {}\n`,
  "kit/src/lib.rs": `//! kit\n${DENY}\npub fn kit() {}\n`,
  "components/src/lib.rs": `${DENY}\npub fn c() {}\n`,
  "templates/renderer/src/lib.rs": `${DENY}\npub fn r() {}\n`,
  "crates/old-crate/src/lib.rs": "pub fn legacy() {}\n",
  "crates/old-crate/Cargo.toml": '[package]\nname = "old-crate"\n',
  "src-tauri/src/commands/mod.rs": "mod l0;\n",
  "src-tauri/src/commands/l0.rs": lane(["config::config_read", "config::legacy_read"]),
  "src-tauri/permissions/l0-commands.toml": acl(["config_read", "legacy_read"]),
  "src-tauri/src/removed_commands_tests.rs": 'const REMOVED: [&str; 1] = [\n    "custody_put",\n];\n',
  "src-tauri/src/config.rs": [
    "/// Reads the config.",
    "/// Data source: the app config file on disk (config.toml).",
    "#[tauri::command]",
    "pub fn config_read() -> Result<String, String> {",
    '    let v = std::env::var("X").expect("x set");',
    "    Ok(v)",
    "}",
    "",
    "#[tauri::command]",
    "pub fn legacy_read() -> String {",
    "    String::new()",
    "}",
    "",
  ].join("\n"),
  "src-tauri/src/config_tests.rs": "#[test]\nfn t() {}\n",
  "src/shell/agentHeader.tsx": "export function AgentHeader() {\n  return null;\n}\n",
  "src/bridge/index.ts": 'import { createSimBridge } from "./sim";\nexport const b = createSimBridge;\n',
  "src/bridge/sim/index.ts": "export function createSimBridge() {\n  return {};\n}\n",
  "src/bridge/tauri/index.ts": "export function createTauriBridge() {\n  return {};\n}\n",
  "docs/existing.md": "no frontmatter, untouched\n",
  "scripts/ci/lq/static-ratchets.baseline.json": JSON.stringify(
    {
      version: 1,
      rule7_grandfathered_commands: ["legacy_read"],
      rule8_grandfathered_crate_roots: ["crates/old-crate/src/lib.rs"],
    },
    null,
    2,
  ),
};

// A repository at base, and its base sha. `change(dir)` edits the work tree; the head is then
// committed and the CLI runs on base..HEAD.
function repoWith(change, baseChange = () => {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "lq-static-"));
  tmp.push(dir);
  git(dir, "init", "-q", "-b", "main");
  git(dir, "config", "user.email", "t@example.invalid");
  git(dir, "config", "user.name", "t");
  git(dir, "config", "commit.gpgsign", "false");
  for (const [rel, text] of Object.entries(BASE_FILES)) write(dir, rel, text);
  baseChange(dir);
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "base");
  const base = git(dir, "rev-parse", "HEAD");
  change(dir);
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "--allow-empty", "-m", "head");
  return { dir, base };
}

function check(change, baseChange) {
  const { dir, base } = repoWith(change, baseChange);
  const r = spawnSync("node", [SCRIPT, "check", "--root", dir, "--base", base, "--head", "HEAD"], {
    encoding: "utf8",
    env: { ...process.env, GITHUB_ACTIONS: "" },
  });
  return { code: r.status, out: `${r.stdout}\n${r.stderr}` };
}

function edit(dir, rel, fn) {
  const p = path.join(dir, rel);
  fs.writeFileSync(p, fn(fs.readFileSync(p, "utf8")));
}

describe("static-ratchets: a clean change passes", () => {
  it("passes a change that touches nothing the rules read", () => {
    const r = check((d) => write(d, "src/shell/other.ts", "export const x = 1;\n"));
    expect(r.out).toMatch(/static ratchets: pass/);
    expect(r.code).toBe(0);
  });
});

describe("static-ratchets: Rule 1 (no TODOs, mocks or stubs in production paths)", () => {
  it('fails a "// TODO wire later" added in src/shell/agentHeader.tsx, citing Rule 1 and the line', () => {
    const r = check((d) =>
      edit(d, "src/shell/agentHeader.tsx", (s) => s.replace("  return null;", "  // TODO wire later\n  return null;")),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1/);
    expect(r.out).toMatch(/src\/shell\/agentHeader\.tsx:2/);
    expect(r.out).toMatch(/TODO wire later/);
  });

  it("fails FIXME and XXX markers the same way", () => {
    const r = check((d) => write(d, "src/shell/other.ts", "// FIXME later\nexport const x = 1; // XXX\n"));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/src\/shell\/other\.ts:1/);
    expect(r.out).toMatch(/src\/shell\/other\.ts:2/);
  });

  it("fails todo!( and unimplemented!( in a production Rust file", () => {
    const r = check((d) =>
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\npub fn later() -> u8 {\n    todo!()\n}\npub fn never() {\n    unimplemented!("x")\n}\n`),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:15/);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:18/);
  });

  it("passes the same markers in a *_tests.rs file, a #[cfg(test)] module and a *.test.ts file", () => {
    const r = check((d) => {
      edit(d, "src-tauri/src/config_tests.rs", (s) => `${s}// TODO more cases\nfn later() { todo!() }\nfn mock_reply() {}\n`);
      edit(
        d,
        "src-tauri/src/config.rs",
        (s) => `${s}\n#[cfg(test)]\nmod tests {\n    // TODO: a fixture\n    fn fake_node() {\n        unimplemented!()\n    }\n}\n`,
      );
      write(d, "src/shell/agentHeader.test.tsx", "// TODO\nconst mockBridge = {};\n");
    });
    expect(r.out).not.toMatch(/Rule 1/);
    expect(r.code).toBe(0);
  });

  it("treats the file of a #[cfg(test)] mod declaration as test code, for Rule 1 and the expect count", () => {
    const r = check((d) => {
      edit(d, "src-tauri/src/lib.rs", (s) => `${s}#[cfg(test)]\nmod scan_tripwire;\n#[cfg(test)]\n#[path = "probe/odd.rs"]\nmod odd;\n`);
      write(d, "src-tauri/src/scan_tripwire.rs", '// TODO more\nfn f() { std::fs::read("x").expect("read"); }\n');
      write(d, "src-tauri/src/probe/odd.rs", "fn mock_probe() { todo!() }\n");
    });
    expect(r.out).not.toMatch(/Rule [18]/);
    expect(r.code).toBe(0);
  });

  it("treats a test-named file that a production mod declaration loads as production", () => {
    const r = check((d) => {
      edit(d, "src-tauri/src/lib.rs", (s) => `${s}mod helper_tests;\n#[path = "real_tests.rs"]\nmod real;\n`);
      write(d, "src-tauri/src/helper_tests.rs", "pub fn h() {} // TODO\n");
      write(d, "src-tauri/src/real_tests.rs", 'pub fn r() -> u8 {\n    "1".parse().expect("n")\n}\n');
    });
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/helper_tests\.rs:1/);
    expect(r.out).toMatch(/Rule 8.*src-tauri.*1 -> 2/);
  });

  it("does not treat a commented-out #[cfg(test)] mod declaration as one", () => {
    const r = check((d) => {
      edit(d, "src-tauri/src/lib.rs", (s) => `${s}// #[cfg(test)] mod later;\nmod later;\n`);
      write(d, "src-tauri/src/later.rs", "pub fn f() {} // TODO\n");
    });
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/later\.rs:1/);
  });

  it("fails a production line after a #[cfg(test)] module closes", () => {
    const r = check((d) =>
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\n#[cfg(test)]\nmod tests {\n    fn a() { let _ = "{"; }\n}\n\npub fn after() {} // TODO\n`),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:19/);
  });

  it("fails a new production file named mock, stub or fake", () => {
    const r = check((d) => write(d, "src/shell/mockClient.ts", "export const client = 1;\n"));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src\/shell\/mockClient\.ts/);
  });

  it("fails a new production identifier with mock, stub or fake in it", () => {
    const r = check((d) => {
      write(d, "src/shell/other.ts", "export const fakeReply = 1;\nimport { stubBridge } from \"./x\";\n");
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\npub fn stub_status() {}\n`);
    });
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src\/shell\/other\.ts:1.*fakeReply/);
    expect(r.out).toMatch(/Rule 1.*src\/shell\/other\.ts:2.*stubBridge/);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:14.*stub_status/);
  });

  it("passes the words inside a string, a comment or JSX text that is not a TODO marker", () => {
    const r = check((d) => {
      write(d, "src/shell/other.ts", 'export const msg = "never a fake reply";\n// a mock is never served here\n');
      write(d, "src/shell/Note.tsx", "export function Note() {\n  return <p>Core never shows a fake balance.</p>;\n}\n");
    });
    expect(r.out).not.toMatch(/Rule 1/);
    expect(r.code).toBe(0);
  });

  it("allowlists mock, stub and fake identifiers and files in the web-dev sim, but not TODOs", () => {
    const ok = check((d) => write(d, "src/bridge/sim/fakeWallet.ts", "export const fakeWallet = 1;\n"));
    expect(ok.code).toBe(0);
    const bad = check((d) => write(d, "src/bridge/sim/other.ts", "export const x = 1; // TODO\n"));
    expect(bad.code).toBe(1);
    expect(bad.out).toMatch(/Rule 1.*src\/bridge\/sim\/other\.ts:1/);
  });

  it("refuses a Tauri bridge file that imports the sim (sim_bridge_is_unreachable_in_tauri_builds)", () => {
    const r = check((d) =>
      write(d, "src/bridge/tauri/models.ts", 'import { createSimBridge } from "../sim";\nexport const m = createSimBridge;\n'),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/sim bridge.*src\/bridge\/tauri\/models\.ts:1/);
  });

  it("requires src/bridge/index.ts to return the Tauri bridge before it builds the sim one", () => {
    const shaped = (body) =>
      `import { BRIDGE_MODE } from "./mode";\nimport { createSimBridge } from "./sim";\nfunction assemble() {\n${body}}\n`;
    const ok = check((d) =>
      write(d, "src/bridge/index.ts", shaped('  if (BRIDGE_MODE === "tauri") {\n    return { mode: BRIDGE_MODE };\n  }\n  return createSimBridge();\n')),
    );
    expect(ok.out).not.toMatch(/sim bridge/);
    expect(ok.code).toBe(0);
    const bad = check((d) =>
      write(d, "src/bridge/index.ts", shaped('  const sim = createSimBridge();\n  if (BRIDGE_MODE === "tauri") {\n    return { mode: BRIDGE_MODE };\n  }\n  return sim;\n')),
    );
    expect(bad.code).toBe(1);
    expect(bad.out).toMatch(/sim bridge.*src\/bridge\/index\.ts:4/);
    const noReturn = check((d) =>
      write(d, "src/bridge/index.ts", shaped('  if (BRIDGE_MODE === "tauri") {\n    log();\n  }\n  return createSimBridge();\n')),
    );
    expect(noReturn.code).toBe(1);
  });

  it("refuses a template-literal dynamic import of the sim", () => {
    const r = check((d) => write(d, "src/shell/lazySim.ts", "export const load = () => import(`../bridge/sim`);\n"));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/sim bridge.*src\/shell\/lazySim\.ts:1/);
  });

  it("does not end a file's diff at an added line that starts with '++ ' (review #967)", () => {
    const r = check((d) =>
      edit(d, "src/shell/agentHeader.tsx", (s) =>
        s.replace("  return null;", "  let probeI = 0;\n  probeI++;\n++ probeI;\n// TODO wire later\nexport const mockThing = 1;\n  return null;"),
      ),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*agentHeader\.tsx:5.*TODO/);
    expect(r.out).toMatch(/Rule 1.*agentHeader\.tsx:6.*mockThing/);
  });

  it("does not end a file's diff at a removed line that starts with '-- '", () => {
    const r = check(
      (d) => edit(d, "src/shell/agentHeader.tsx", (s) => s.replace("-- x;\n", "").replace("  return null;", "  // TODO wire later\n  return null;")),
      (d) => edit(d, "src/shell/agentHeader.tsx", (s) => s.replace("  return null;", "  let x = 1;\n-- x;\n  return null;")),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*agentHeader\.tsx:\d+.*TODO wire later/);
  });

  it("reads the path of a file whose name has a space or a quote in it", () => {
    const space = check((d) => write(d, "src/shell/with space.ts", "export const a = 1; // TODO wire later\n"));
    expect(space.code).toBe(1);
    expect(space.out).toMatch(/Rule 1: src\/shell\/with space\.ts:1/);
    const quote = check((d) => write(d, 'src/shell/odd"name.ts', "export const a = 1; // FIXME\n"));
    expect(quote.code).toBe(1);
    expect(quote.out).toMatch(/Rule 1: src\/shell\/odd"name\.ts:1/);
    const tsx = check((d) => write(d, "src/shell/a b/view.tsx", "export const mockView = 1;\n"));
    expect(tsx.code).toBe(1);
    expect(tsx.out).toMatch(/Rule 1: src\/shell\/a b\/view\.tsx:1.*mockView/);
  });

  it("keeps a Rust string literal with a newline in it as a string (no false #[cfg(test)] item)", () => {
    const r = check((d) =>
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\npub const S: &str = "one\n#[cfg(test)] mod m {\ntwo";\npub fn after() {} // TODO wire later\n`),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*TODO wire later/);
  });

  it("refuses a production file outside the bridge composition that imports the sim", () => {
    const r = check((d) => write(d, "src/shell/useSim.ts", 'import { createSimBridge } from "../bridge/sim/index";\nexport const s = createSimBridge;\n'));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/sim bridge.*src\/shell\/useSim\.ts:1/);
  });
});

describe("static-ratchets: Rule 8 (unwrap deny on every crate root, expect never up)", () => {
  it("fails when a listed crate root loses deny(clippy::unwrap_used)", () => {
    const r = check((d) => edit(d, "kit/src/lib.rs", (s) => s.replace(`${DENY}\n`, "")));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 8.*kit\/src\/lib\.rs/);
  });

  it("does not accept the attribute inside a comment", () => {
    const r = check((d) => edit(d, "kit/src/lib.rs", (s) => s.replace(DENY, `// ${DENY}`)));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 8.*kit\/src\/lib\.rs/);
  });

  it("fails a new crate root without it, passes one with it, and keeps a grandfathered root", () => {
    const crate = (d, lib) => {
      write(d, "crates/new-crate/Cargo.toml", '[package]\nname = "new-crate"\n');
      write(d, "crates/new-crate/src/lib.rs", lib);
    };
    const bad = check((d) => crate(d, "pub fn n() {}\n"));
    expect(bad.code).toBe(1);
    expect(bad.out).toMatch(/Rule 8.*crates\/new-crate\/src\/lib\.rs/);
    expect(bad.out).not.toMatch(/Rule 8.*old-crate/);
    const ok = check((d) => crate(d, `${DENY}\npub fn n() {}\n`));
    expect(ok.code).toBe(0);
  });

  it("fails an added lint attribute that lifts the unwrap deny, outside tests only", () => {
    const bad = check((d) =>
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\n#[allow(clippy::unwrap_used)]\npub fn p() -> u8 {\n    0\n}\n`),
    );
    expect(bad.code).toBe(1);
    expect(bad.out).toMatch(/Rule 8.*src-tauri\/src\/config\.rs:14.*lifts the unwrap deny/);
    const root = check((d) => edit(d, "kit/src/lib.rs", (s) => `${s}#![expect(clippy::unwrap_used)]\n`));
    expect(root.code).toBe(1);
    expect(root.out).toMatch(/Rule 8.*kit\/src\/lib\.rs:4/);
    const ok = check((d) => edit(d, "src-tauri/src/config_tests.rs", (s) => `${s}#[allow(clippy::unwrap_used)]\nfn u() {}\n`));
    expect(ok.code).toBe(0);
  });

  it("fails a lifted unwrap deny in templates/renderer/src and in a crates/* member (review #967)", () => {
    const lift = "#[allow(clippy::unwrap_used)]\npub fn u() -> u8 {\n    \"1\".parse().unwrap()\n}\n";
    const renderer = check((d) => edit(d, "templates/renderer/src/lib.rs", (s) => `${s}${lift}`));
    expect(renderer.code).toBe(1);
    expect(renderer.out).toMatch(/Rule 8.*templates\/renderer\/src\/lib\.rs:3.*lifts the unwrap deny/);
    const member = check((d) => edit(d, "crates/old-crate/src/lib.rs", (s) => `${s}${lift}`));
    expect(member.code).toBe(1);
    expect(member.out).toMatch(/Rule 8.*crates\/old-crate\/src\/lib\.rs:2.*lifts the unwrap deny/);
    const nested = check((d) => write(d, "crates/old-crate/src/deep/mod.rs", `#![allow(clippy::restriction)]\npub fn d() {}\n`));
    expect(nested.code).toBe(1);
    expect(nested.out).toMatch(/Rule 8.*crates\/old-crate\/src\/deep\/mod\.rs:1/);
  });

  it("fails a lifted unwrap deny written with spaces or split over lines", () => {
    const spaced = check((d) => edit(d, "src-tauri/src/config.rs", (s) => `${s}\n#[allow(clippy :: unwrap_used)]\npub fn p() {}\n`));
    expect(spaced.code).toBe(1);
    expect(spaced.out).toMatch(/Rule 8.*src-tauri\/src\/config\.rs:14.*lifts the unwrap deny/);
    const split = check((d) => edit(d, "kit/src/lib.rs", (s) => `${s}#[allow(\n    dead_code,\n    clippy::unwrap_used\n)]\npub fn q() {}\n`));
    expect(split.code).toBe(1);
    expect(split.out).toMatch(/Rule 8.*kit\/src\/lib\.rs:\d+.*lifts the unwrap deny/);
  });

  it("passes a lifted unwrap deny in a crates/* member's tests/ directory or #[cfg(test)] module", () => {
    const r = check((d) => {
      write(d, "crates/old-crate/tests/it.rs", "#![allow(clippy::unwrap_used)]\n#[test]\nfn t() {}\n");
      edit(d, "crates/old-crate/src/lib.rs", (s) => `${s}#[cfg(test)]\nmod tests {\n    #![allow(clippy::unwrap_used)]\n}\n`);
    });
    expect(r.out).not.toMatch(/lifts the unwrap deny/);
    expect(r.code).toBe(0);
  });

  it("fails a new production .expect( and names the crate and the counts", () => {
    const r = check((d) =>
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\npub fn port() -> u16 {\n    "1".parse().expect("a port")\n}\n`),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 8.*src-tauri.*expect.*1 -> 2/);
  });

  it("passes a new .expect( in tests, and passes removing one", () => {
    const r = check((d) => {
      edit(d, "src-tauri/src/config_tests.rs", (s) => `${s}fn u() { "1".parse::<u8>().expect("n"); }\n`);
      edit(d, "src-tauri/src/config.rs", (s) => s.replace('.expect("x set")', '.unwrap_or_default()'));
    });
    expect(r.out).not.toMatch(/Rule 8/);
    expect(r.code).toBe(0);
  });
});

describe("static-ratchets: Rule 5 (frontmatter on added or changed docs)", () => {
  it("fails an added docs/ .md with no frontmatter", () => {
    const r = check((d) => write(d, "docs/new.md", "# New\n"));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 5.*docs\/new\.md/);
  });

  it("names the missing key", () => {
    const r = check((d) =>
      write(d, ".agentile/notes.md", "---\ncreated: 2026-11-28T00:00:00Z\nbranch: b\nauthor: a\n---\n# N\n"),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 5.*\.agentile\/notes\.md.*status/);
  });

  it("fails a changed docs/ file that still has none, and passes one with all four keys", () => {
    const bad = check((d) => edit(d, "docs/existing.md", (s) => `${s}more\n`));
    expect(bad.code).toBe(1);
    expect(bad.out).toMatch(/Rule 5.*docs\/existing\.md/);
    const ok = check((d) =>
      write(d, "docs/new.md", "---\ncreated: 2026-11-28T00:00:00Z\nbranch: feat/x\nauthor: LQ\nstatus: active\n---\n# New\n"),
    );
    expect(ok.code).toBe(0);
  });

  it("does not read .md files outside docs/ and .agentile/", () => {
    const r = check((d) => write(d, "README2.md", "# readme\n"));
    expect(r.code).toBe(0);
  });
});

describe("static-ratchets: Rule 7 (data source line) and the IPC surface", () => {
  const addCommand = (dir, docLine, inAcl = true) => {
    edit(dir, "src-tauri/src/commands/l0.rs", (s) => s.replace("config::legacy_read,", "config::legacy_read,\n            config::config_size,"));
    if (inAcl) edit(dir, "src-tauri/permissions/l0-commands.toml", (s) => s.replace('"legacy_read",', '"legacy_read",\n  "config_size",'));
    edit(dir, "src-tauri/src/config.rs", (s) => `${s}\n${docLine}#[tauri::command]\npub async fn config_size() -> u64 {\n    0\n}\n`);
  };

  it("fails a new command whose function has no /// Data source: line", () => {
    const r = check((d) => addCommand(d, "/// Size of the config.\n"));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 7.*config_size/);
  });

  it("passes a new command with the data source line and its ACL entry", () => {
    const r = check((d) => addCommand(d, "/// Size of the config.\n/// Data source: the config file's metadata (fs::metadata).\n"));
    expect(r.out).not.toMatch(/Rule 7|IPC/);
    expect(r.code).toBe(0);
  });

  it("fails a new command that is not in the ACL", () => {
    const r = check((d) => addCommand(d, "/// Data source: the config file's metadata.\n", false));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/IPC.*config_size.*ACL/);
  });

  it("fails when a non-grandfathered command loses its data source line, and keeps a grandfathered one", () => {
    const r = check((d) => edit(d, "src-tauri/src/config.rs", (s) => s.replace("/// Data source: the app config file on disk (config.toml).\n", "")));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 7.*config_read/);
    expect(r.out).not.toMatch(/Rule 7.*legacy_read/);
  });

  it("reads a bare (no module path) entry in a lane list as a registered command", () => {
    const r = check((d) => {
      edit(d, "src-tauri/src/commands/l0.rs", (s) => s.replace("config::legacy_read,", "config::legacy_read,\n            config_size,"));
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\n#[tauri::command]\npub fn config_size() -> u64 {\n    0\n}\n`);
    });
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/IPC.*config_size.*ACL/);
    expect(r.out).toMatch(/Rule 7.*config_size/);
  });

  it("fails a removed command that is not added to REMOVED in removed_commands_tests.rs", () => {
    const remove = (d) => {
      edit(d, "src-tauri/src/commands/l0.rs", (s) => s.replace("            config::legacy_read,\n", ""));
      edit(d, "src-tauri/permissions/l0-commands.toml", (s) => s.replace('  "legacy_read",\n', ""));
    };
    const bad = check(remove);
    expect(bad.code).toBe(1);
    expect(bad.out).toMatch(/IPC.*legacy_read.*REMOVED/);
    const ok = check((d) => {
      remove(d);
      write(d, "src-tauri/src/removed_commands_tests.rs", 'const REMOVED: [&str; 2] = [\n    "custody_put",\n    "legacy_read",\n];\n');
    });
    expect(ok.out).not.toMatch(/IPC/);
    expect(ok.code).toBe(0);
  });
});

describe("static-ratchets: the baseline and the CLI", () => {
  it("warns, and does not refuse, a tree finding the base already has", () => {
    const r = check(
      (d) => write(d, "src/shell/other.ts", "export const x = 1;\n"),
      (d) => {
        edit(d, "src-tauri/src/config.rs", (s) => s.replace("/// Data source: the app config file on disk (config.toml).\n", ""));
        write(d, "crates/new-crate/Cargo.toml", '[package]\nname = "new-crate"\n');
        write(d, "crates/new-crate/src/lib.rs", "pub fn n() {}\n");
      },
    );
    expect(r.out).toMatch(/warning \(already at the base, not this change\): Rule 7: .*config_read/);
    expect(r.out).toMatch(/warning \(already at the base, not this change\): Rule 8: crates\/new-crate/);
    expect(r.code).toBe(0);
  });

  it("refuses a PR that grows a grandfathered list", () => {
    const r = check((d) =>
      edit(d, "scripts/ci/lq/static-ratchets.baseline.json", (s) =>
        s.replace('"legacy_read"', '"legacy_read",\n    "config_size"'),
      ),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/baseline.*config_size/);
  });

  it("refuses a PR that deletes the baseline", () => {
    const r = check((d) => fs.rmSync(path.join(d, "scripts/ci/lq/static-ratchets.baseline.json")));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/baseline: scripts\/ci\/lq\/static-ratchets\.baseline\.json: the baseline is deleted/);
  });

  it("fails closed when a diff path cannot be matched to a changed file", async () => {
    const mod = await import(SCRIPT);
    expect(mod.parseDiffPath('"b/src/a\\tb.ts"')).toBe("src/a\tb.ts");
    expect(mod.parseDiffPath("b/src/with space.ts\t")).toBe("src/with space.ts");
    expect(mod.parseDiffPath("/dev/null")).toBe(null);
    expect(() => mod.parseDiffPath('"b/unterminated')).toThrow();
  });

  it("exits 2 on a usage error and on an unknown base", () => {
    expect(spawnSync("node", [SCRIPT, "check"], { encoding: "utf8" }).status).toBe(2);
    const { dir } = repoWith(() => {});
    expect(spawnSync("node", [SCRIPT, "check", "--root", dir, "--base", "nope"], { encoding: "utf8" }).status).toBe(2);
  });

  it("--self-test finds every seeded violation (the revert check)", () => {
    const r = spawnSync("node", [SCRIPT, "--self-test"], { encoding: "utf8" });
    expect(r.stdout).toMatch(/self-test: ok/);
    expect(r.status).toBe(0);
  });

  it("measure prints the inventory of a tree", () => {
    const { dir } = repoWith(() => {});
    const r = spawnSync("node", [SCRIPT, "measure", "--root", dir, "--rev", "HEAD"], { encoding: "utf8" });
    expect(r.status).toBe(0);
    const m = JSON.parse(r.stdout);
    expect(m.commands).toEqual(["config_read", "legacy_read"]);
    expect(m.expect_used["src-tauri"]).toBe(1);
    expect(m.commands_without_data_source).toEqual(["legacy_read"]);
    expect(m.crate_roots_without_deny).toEqual(["crates/old-crate/src/lib.rs"]);
  });
});

describe("static-ratchets: an inner #![cfg(test)] marks only what it applies to (lead decision, #967)", () => {
  const PROBE = [
    "",
    "pub fn later() {} // TODO wire later",
    "pub fn probe_unfinished() { todo!() }",
    "#[allow(clippy::unwrap_used)]",
    "pub fn probe_mock_parse() -> u8 {",
    '    "1".parse().expect("n")',
    "}",
    "",
  ].join("\n");
  const SHIELD = "mod probe_shield {\n    #![cfg(test)]\n}\n";

  it("refuses production code in a file whose nested module carries #![cfg(test)]", () => {
    const r = check((d) => edit(d, "src-tauri/src/config.rs", (s) => `${s}${PROBE}${SHIELD}`));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*TODO marker added/);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*todo!\( added/);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*probe_mock_parse/);
    expect(r.out).toMatch(/Rule 8.*src-tauri\/src\/config\.rs:\d+/);
    expect(r.out).toMatch(/Rule 8.*src-tauri.*1 -> 2/);
  });

  it("refuses the same probe when the shield module comes first", () => {
    const r = check((d) => edit(d, "src-tauri/src/config.rs", (s) => `${SHIELD}${s}${PROBE}`));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*TODO marker added/);
    expect(r.out).toMatch(/Rule 8.*src-tauri.*1 -> 2/);
  });

  it("refuses a crate root whose deny is shielded by a nested #![cfg(test)]", () => {
    const r = check((d) =>
      edit(d, "templates/renderer/src/lib.rs", (s) => `${s}mod probe_shield {\n    #![cfg(test)]\n}\n#[allow(clippy::unwrap_used)]\npub fn p() -> u8 { "1".parse().unwrap() }\n`),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 8.*templates\/renderer\/src\/lib\.rs:\d+/);
  });

  it("treats the body of a module with an inner #![cfg(test)] as test code", () => {
    const r = check((d) =>
      edit(d, "src-tauri/src/config.rs", (s) => `${s}\nmod fixtures {\n    #![cfg(test)]\n    // TODO more fixtures\n    fn mock_node() { todo!() }\n}\n`),
    );
    expect(r.out).not.toMatch(/Rule [18]/);
    expect(r.code).toBe(0);
  });

  it("still treats a file whose own inner attributes include #![cfg(test)] as test code", () => {
    const r = check((d) => {
      edit(d, "src-tauri/src/lib.rs", (s) => `${s}mod probe_only;\n`);
      write(d, "src-tauri/src/probe_only.rs", "//! Test helpers.\n#![allow(dead_code)]\n#![cfg(test)]\n// TODO more\nfn mock_x() { todo!() }\n");
    });
    expect(r.out).not.toMatch(/Rule [18]/);
    expect(r.code).toBe(0);
  });

  it("rustTestLines: a nested inner #![cfg(test)] marks only its module's lines", async () => {
    const mod = await import(SCRIPT);
    const code = "pub fn a() {}\nmod m {\n    #![cfg(test)]\n    fn b() {}\n}\npub fn c() {}\n";
    const t = mod.rustTestLines(code);
    expect([...t].sort((x, y) => x - y)).toEqual([2, 3, 4, 5]);
    expect(mod.rustTestLines("fn f() {\n    #![cfg(test)]\n}\npub fn g() {}\n").size).toBe(0);
    expect(mod.rustTestLines("#![deny(warnings)]\n\n#![cfg(test)]\nfn x() {}").size).toBe(4);
  });
});

describe("static-ratchets: an outer #[cfg(test)] on a field, variant or arm marks only that (lead decision, #967)", () => {
  const AFTER = "// TODO wire later\npub fn probe_mock_parse() -> u32 {\n    todo!()\n}\n";

  it("refuses production code after a struct whose field carries #[cfg(test)]", () => {
    const r = check((d) => edit(d, "src-tauri/src/config.rs", (s) => `${s}\npub struct Pq {\n    #[cfg(test)]\n    a: u8,\n}\n${AFTER}`));
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*TODO marker added/);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*todo!\( added/);
    expect(r.out).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*probe_mock_parse/);
  });

  it("refuses production code after a last field with no trailing comma, a tuple field, a variant or a match arm", () => {
    for (const shape of [
      "pub struct Pq {\n    b: u8,\n    #[cfg(test)]\n    a: u8\n}\n",
      "pub struct Tp(#[cfg(test)] u8, u16);\n",
      "pub enum Ev {\n    #[cfg(test)]\n    A,\n    B,\n}\n",
      "pub fn arm(x: u8) -> u8 {\n    match x {\n        #[cfg(test)]\n        0 => 1,\n        _ => 2,\n    }\n}\n",
    ]) {
      const r = check((d) => edit(d, "src-tauri/src/config.rs", (s) => `${s}\n${shape}${AFTER}`));
      expect(r.code, shape).toBe(1);
      expect(r.out, shape).toMatch(/Rule 1.*src-tauri\/src\/config\.rs:\d+.*TODO marker added/);
    }
  });

  it("still treats a #[cfg(test)] fn or impl with commas in its signature as test code", () => {
    const r = check((d) =>
      edit(
        d,
        "src-tauri/src/config.rs",
        (s) =>
          `${s}\n#[cfg(test)]\nfn helper(a: u8, b: u8) -> Result<(u8, u8), String> {\n    // TODO more\n    Ok((a, b))\n}\n#[cfg(test)]\nimpl<A, B> From<(A, B)> for Box<u8> {\n    fn from(_: (A, B)) -> Self { let mock_x = 1; todo!() }\n}\n`,
      ),
    );
    expect(r.out).not.toMatch(/Rule [18]/);
    expect(r.code).toBe(0);
  });
});

// LQ-WP17b: the cargo override rule (scripts/ci/lq/cargo-overrides.mjs) is one of the tree checks.
describe("static-ratchets: locked builds (cargo-overrides)", () => {
  const job = (body) => `name: x\non: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ${body}\n`;
  it("refuses a workflow that adds RUSTFLAGS or an unlocked cargo build", () => {
    for (const body of ["RUSTFLAGS=-Cdebuginfo=2 cargo build --locked", "cargo build --release"]) {
      const r = check((d) => write(d, ".github/workflows/x.yml", job(body)));
      expect(r.code, r.out).toBe(1);
      expect(r.out).toMatch(/locked builds.*\.github\/workflows\/x\.yml:7/);
    }
  });
  it("passes a locked build, and a finding the base already has is a warning", () => {
    expect(check((d) => write(d, ".github/workflows/x.yml", job("cargo build --locked"))).code).toBe(0);
    const r = check((d) => write(d, "docs/y.txt", "y\n"), (d) => write(d, ".github/workflows/x.yml", job("cargo build")));
    expect(r.code, r.out).toBe(0);
    expect(r.out).toMatch(/locked builds/);
  });
});
