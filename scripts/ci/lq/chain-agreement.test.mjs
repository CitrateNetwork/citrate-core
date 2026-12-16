// @vitest-environment node
//
// LQ-WP07: the r1007 block-hash agreement check (scripts/ci/lq/chain-agreement.mjs, check
// `lq / chain-agreement`). The verdicts here have the shape scripts/e2e/cold-sync.py writes in its
// bounded anchored-prefix mode (sync.by_number), taken from cold-sync.yml run 45471958218.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { R1007, checkLaunchConstants, checkReference, compare, plan, referenceOf, summarize, wrongGenesis } from "./chain-agreement.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.join(here, "..", "..", "..");
const SCRIPT = path.join(here, "chain-agreement.mjs");

const SHA = "809fa547ac9180805b2802cd69c1dde386949f97f783d3a390529bcdfbcdf03a";
const FP = "0xa2f16115438794f0410b187c99a14e34";
const REV = "68434069de707e8454a1313a1f2e20ba449300f5";
const h = (n) => "0x" + n.toString(16).padStart(64, "a");
const RULES = ["profile", "launch", "node_binary", "endpoint_identity", "local_genesis", "node_chain_id",
  "fingerprint", "reaches_target", "agrees", "not_wedged", "peers", "at_rest", "node_alive", "cleanup"];

function verdict({ heights = [0, 1000, 2000, 3000, 4000, 5000, 5342], hash = (x) => (x === 0 ? R1007.genesisHash : h(x)), sha = SHA, fp = FP, chainId = R1007.chainId, genesis = R1007.genesisHash, status = {} } = {}) {
  const by = heights.map((height) => ({ height, node: hash(height), network: hash(height) }));
  const rules = RULES.map((rule) => ({ rule, status: status[rule] ?? "ok", detail: "" }));
  const fails = rules.filter((r) => r.status === "FAIL");
  return {
    tool: "cold-sync", verdict: fails.length ? "FAIL" : "PASS", reasons: fails.map((r) => r.rule), rules,
    profile: { name: "r1007", chainId, genesisHash: genesis },
    node: { sha256: sha, local_genesis: genesis, consensus_fingerprint: fp },
    sync: { mode: "bounded", anchor: { height: heights.at(-1), hash: hash(heights.at(-1)) }, mismatches: [], by_number: by },
  };
}
// The wrong-genesis profile's block 0 (last hex digit flipped, as wrongGenesis writes it).
const WRONG = R1007.genesisHash.slice(0, -1) + "0";
// The details cold-sync.py writes when the endpoint and the node each serve block 0 and it is not
// the (wrong) profile's: the observed mismatch, not a transport error or an early exit.
const NEG_DETAIL = {
  endpoint_identity: `https://rpc.citrate.ai block 0 is ${R1007.genesisHash}, the profile genesis is ${WRONG}`,
  local_genesis: `the node's block 0 is ${R1007.genesisHash}, the profile genesis is ${WRONG}: wrong chain, refused and stopped`,
};
function negative(over = {}, detail = {}) {
  const st = { endpoint_identity: "FAIL", local_genesis: "FAIL", reaches_target: "skip", ...over };
  const d = { ...NEG_DETAIL, ...detail };
  const rules = RULES.map((rule) => ({ rule, status: st[rule] ?? "ok", detail: d[rule] ?? "" }));
  return { verdict: rules.some((r) => r.status === "FAIL") ? "FAIL" : "PASS", rules };
}
// The reference network (the base branch's active profile); these fixtures model r1007 as it was.
const opts = (o = {}) => ({ arch: "aarch64", rev: REV, expectSha256: SHA, expectFingerprint: FP, reference: R1007, ...o });
const summary = (arch, v = verdict()) => summarize(v, negative(), opts({ arch }));

describe("summarize (agreement-<arch>.json)", () => {
  it("a passing bounded run is recorded as agreement to its anchor height, not as a complete sync", () => {
    const s = summary("x86_64");
    expect(s.height).toBe(5342);
    expect(s.label).toBe("agreement to height 5342");
    expect(s.sampled.map((x) => x.height)).toEqual([0, 1000, 2000, 3000, 4000, 5000, 5342]);
    expect(s.chainId).toBe(40204);
    expect(s.genesisHash).toBe(R1007.genesisHash);
  });

  it("agreement summary refuses a run with fewer than 3 sampled heights", () => {
    expect(() => summarize(verdict({ heights: [0, 5342] }), negative(), opts())).toThrow(/fewer than 3 sampled heights/);
  });

  it("the evidence writer refuses a dirty binary (bytes other than the pin)", () => {
    expect(() => summarize(verdict({ sha: "0".repeat(63) + "1" }), negative(), opts())).toThrow(/not the pinned/);
  });

  it("refuses a node that reports another consensus fingerprint", () => {
    expect(() => summarize(verdict({ fp: "0x2b0f96ee2bb3ff72d69370dc19a7ffd4" }), negative(), opts())).toThrow(/fingerprint/);
  });

  it("refuses a run whose block 0 is not the r1007 genesis, even when the profile agrees with it", () => {
    const g = "0x" + "1".repeat(64);
    expect(() => summarize(verdict({ genesis: g, hash: (x) => (x === 0 ? g : h(x)) }), negative(), opts())).toThrow(/genesis/);
  });

  it("refuses a run on another chain id", () => {
    expect(() => summarize(verdict({ chainId: 40205 }), negative(), opts())).toThrow(/chain id/);
  });

  it("refuses a verdict that is not PASS", () => {
    expect(() => summarize(verdict({ status: { not_wedged: "FAIL" } }), negative(), opts())).toThrow(/not PASS/);
  });

  it("refuses a sampled height where the node and the network differ", () => {
    const v = verdict();
    v.sync.by_number[3].network = h(999999);
    expect(() => summarize(v, negative(), opts())).toThrow(/height 3000/);
  });

  it("refuses when the wrong-genesis case was not refused by both the endpoint and the node", () => {
    expect(() => summarize(verdict(), negative({ local_genesis: "ok" }), opts())).toThrow(/wrong genesis/);
    expect(() => summarize(verdict(), null, opts())).toThrow(/wrong genesis/);
  });
});

describe("compare (cross-arch)", () => {
  it("two arches that agree at every common sampled height pass", () => {
    const r = compare([summary("x86_64"), summary("aarch64", verdict({ heights: [0, 1000, 2000, 3000, 4000, 5000, 5400] }))]);
    expect(r.common_heights).toEqual([0, 1000, 2000, 3000, 4000, 5000]);
    expect(r.label).toMatch(/x86_64 and aarch64 report the same block hash at 6 common sampled heights/);
  });

  it("cross-arch compare fails on one differing hash", () => {
    const b = summary("aarch64");
    b.sampled[2] = { height: 2000, hash: h(424242) };
    expect(() => compare([summary("x86_64"), b])).toThrow(/height 2000/);
  });

  it("refuses a single arch, a repeated arch, or a different rev", () => {
    expect(() => compare([summary("x86_64")])).toThrow(/two arches/);
    expect(() => compare([summary("x86_64"), summary("x86_64")])).toThrow(/two arches/);
    const b = summary("aarch64");
    b.rev = "72c8e029b958c0ffee00000000000000000000aa";
    expect(() => compare([summary("x86_64"), b])).toThrow(/rev/);
  });

  it("refuses fewer than 3 common heights", () => {
    const b = summary("aarch64", verdict({ heights: [0, 1500, 2500, 3500, 5500] }));
    expect(() => compare([summary("x86_64"), b])).toThrow(/fewer than 3 common/);
  });

  it("refuses a summary that was not written by summarize (schema)", () => {
    const b = summary("aarch64");
    delete b.sampled;
    expect(() => compare([summary("x86_64"), b])).toThrow(/sampled/);
  });
});

describe("plan and wrong-genesis on this tree", () => {
  it("plan names the pinned runtime-deps asset, its pin and the cut's fingerprint", () => {
    for (const arch of ["x86_64", "aarch64"]) {
      const p = plan(repo, arch);
      expect(p.asset).toMatch(new RegExp(`^citrate-${arch}-unknown-linux-gnu-[0-9a-f]{12}$`));
      expect(p.sha256).toMatch(/^[0-9a-f]{64}$/);
      expect(p.fingerprint).toMatch(/^0x[0-9a-f]{32}$/);
    }
  });

  it("plan refuses an arch it has no runner for", () => {
    expect(() => plan(repo, "riscv64")).toThrow(/arch/);
  });

  it("wrong-genesis flips the genesis of the profile and its address book", () => {
    const out = fs.mkdtempSync(path.join(os.tmpdir(), "lq-agree-"));
    try {
      wrongGenesis(repo, path.join(repo, "src-tauri/network/profiles.json"), null, out);
      const p = JSON.parse(fs.readFileSync(path.join(out, "wrong-profile.json"), "utf8"));
      const b = JSON.parse(fs.readFileSync(path.join(out, "wrong-book.json"), "utf8"));
      expect(p.genesisHash).not.toBe(R1007.genesisHash);
      expect(p.genesisHash).toHaveLength(66);
      expect(b.genesisHash).toBe(p.genesisHash);
    } finally {
      fs.rmSync(out, { recursive: true, force: true });
    }
  });

  it("the CLI exits 1 on a refusal and 2 on a usage error", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "lq-agree-"));
    try {
      fs.writeFileSync(path.join(dir, "v.json"), JSON.stringify(verdict({ heights: [0, 5342] })));
      fs.writeFileSync(path.join(dir, "n.json"), JSON.stringify(negative()));
      // The reference these fixtures model (r1007 as the active, unretired profile).
      fs.writeFileSync(path.join(dir, "ref.json"), JSON.stringify({ active: "r1007", profiles: { r1007: { ...R1007 } } }));
      const r = spawnSync(process.execPath, [SCRIPT, "summarize", "--verdict", path.join(dir, "v.json"), "--negative", path.join(dir, "n.json"),
        "--arch", "aarch64", "--rev", REV, "--expect-sha256", SHA, "--expect-fingerprint", FP, "--reference", path.join(dir, "ref.json"), "--out", path.join(dir, "s.json")], { encoding: "utf8" });
      expect(r.stderr).toMatch(/sampled heights/);
      expect(r.status).toBe(1);
      expect(fs.existsSync(path.join(dir, "s.json"))).toBe(false);
      expect(spawnSync(process.execPath, [SCRIPT, "nonsense"], { encoding: "utf8" }).status).toBe(2);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

// Review fix (P1): a no-op run (not a chain-touch PR) must never be a SUCCESS of the verdict job,
// or adding the chain-touch label later would let lq / chain-touch accept that earlier no-op run as
// agreement on the same head. The no-op path is skipped; only a real run can succeed.
describe("lq-chain-agreement.yml: the no-op path is skipped, never green", () => {
  const wf = fs.readFileSync(path.join(here, "..", "..", "..", ".github", "workflows", "lq-chain-agreement.yml"), "utf8");
  const code = wf.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
  const verdict = code.slice(code.indexOf("\n  chain-agreement:"));

  it("the verdict job runs only on a real run or a failed scope", () => {
    const m = verdict.match(/\n    if: \$\{\{ (.*) \}\}\n/);
    expect(m, "job-level if").toBeTruthy();
    expect(m[1]).toContain("!cancelled()");
    expect(m[1]).toContain("needs.scope.outputs.run == 'true'");
    expect(m[1]).toContain("needs.scope.result != 'success'");
  });

  it("no step reports success on the no-op path", () => {
    expect(verdict).not.toMatch(/SKIP=1|env\.SKIP/);
    expect(verdict).not.toMatch(/not run: \$WHY"\s*\n\s*exit 0/);
    expect(verdict).toMatch(/\[ "\$RUN" = true \] \|\| \{ echo "::error[^\n]*exit 1; \}/);
  });
});

// Review fix (P1): the reference RPC and the bootnodes come from the PR's profile, so a profile that
// points both legs at another network with r1007's chain id and genesis would make agreement on that
// network count as r1007 evidence. The head's r1007 reference must equal the base branch's.
describe("the r1007 reference endpoint is the base branch's", () => {
  // The tool references r1007 by design (R1007). Since the TOK1B reroll (go-day F2) the shipped
  // profiles have genesis-2026-12 active and r1007 retired, so the base branch's r1007 profiles are
  // modelled from them: r1007 active and not retired, as main carried them before the reroll.
  const trusted = () => {
    const d = JSON.parse(fs.readFileSync(path.join(repo, "src-tauri/network/profiles.json"), "utf8"));
    d.active = "r1007";
    delete d.profiles.r1007.retired;
    return d;
  };

  it("an unchanged profile passes", () => {
    expect(() => checkReference(trusted(), trusted())).not.toThrow();
  });

  it("a head profile that changes the reference RPC is refused", () => {
    const head = trusted();
    head.profiles[head.active].rpcUrl = "https://rpc.example.invalid";
    expect(() => checkReference(head, trusted())).toThrow(/rpcUrl/);
  });

  it("a head profile that changes, adds or drops a bootnode is refused", () => {
    const add = trusted();
    add.profiles[add.active].bootnodes = [...add.profiles[add.active].bootnodes, "noise_00@boot9.example.invalid:30303"];
    expect(() => checkReference(add, trusted())).toThrow(/bootnodes/);
    const drop = trusted();
    drop.profiles[drop.active].bootnodes = drop.profiles[drop.active].bootnodes.slice(1);
    expect(() => checkReference(drop, trusted())).toThrow(/bootnodes/);
  });

  it("a head that switches the active profile is refused", () => {
    const head = trusted();
    head.active = "elsewhere";
    head.profiles.elsewhere = { ...head.profiles[trusted().active] };
    expect(() => checkReference(head, trusted())).toThrow(/active/);
  });

  it("the plan CLI needs --reference (the base branch's profiles)", () => {
    const r = spawnSync(process.execPath, [SCRIPT, "plan", "--root", repo, "--arch", "x86_64"], { encoding: "utf8" });
    expect(r.status).toBe(2);
    expect(r.stderr).toMatch(/--reference/);
  });

  // LQ-WP22d: runs now (the name is kept so the test count does not move; the tool takes the
  // reference network from the base branch's active profile, genesis-2026-12 on the shipped tree).
  it("plan succeeds on the shipped tree with the base branch's profiles (skipped: the tool is r1007-only, https://github.com/CitrateNetwork/citrate-core/issues/1695)", () => {
    const ok = spawnSync(process.execPath, [SCRIPT, "plan", "--root", repo, "--arch", "x86_64", "--reference", path.join(repo, "src-tauri/network/profiles.json")], { encoding: "utf8" });
    expect(ok.status, ok.stderr).toBe(0);
    expect(ok.stdout).toMatch(/^asset=citrate-x86_64-unknown-linux-gnu-[0-9a-f]{12}$/m);
  });

  it("the workflow passes the base branch's profiles as the reference", () => {
    const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "lq-chain-agreement.yml"), "utf8");
    const code = wf.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
    expect(code).toMatch(/git show "\$base:src-tauri\/network\/profiles\.json" > "\$T\/src-tauri-base\/network\/profiles\.json"/);
    expect(code).toMatch(/chain-agreement\.mjs" plan [^\n]*--reference "\$T\/src-tauri-base\/network\/profiles\.json"/);
  });
});

// Review fix (P2): the wrong-genesis case counts only when both sides served block 0 and it differed
// from the altered genesis; a transport error or a node that exited early is not a refusal.
describe("the negative control is an observed genesis mismatch", () => {
  it("an unreachable endpoint is not a refusal", () => {
    expect(() => summarize(verdict(), negative({}, { endpoint_identity: "https://rpc.citrate.ai unreachable: timed out" }), opts())).toThrow(/wrong genesis/);
  });

  it("a node that exited or served no block 0 is not a refusal", () => {
    expect(() => summarize(verdict(), negative({}, { local_genesis: "the node exited before serving block 0" }), opts())).toThrow(/wrong genesis/);
    expect(() => summarize(verdict(), negative({}, { local_genesis: "the node served no block 0 within 120s (connection refused)" }), opts())).toThrow(/wrong genesis/);
  });

  it("a mismatch whose observed block 0 is not r1007's is not a refusal", () => {
    const other = "0x" + "2".repeat(64);
    expect(() => summarize(verdict(), negative({}, { endpoint_identity: `https://rpc.citrate.ai block 0 is ${other}, the profile genesis is ${WRONG}` }), opts())).toThrow(/wrong genesis/);
  });

  it("the observed mismatch passes", () => {
    expect(summarize(verdict(), negative(), opts()).negative).toMatch(/wrong genesis refused/);
  });
});

// Review fix (P2): the combined label claims only the highest height compared across arches.
describe("the cross-arch label", () => {
  it("names the highest common verified height, not the lower anchor", () => {
    const r = compare([summary("x86_64"), summary("aarch64", verdict({ heights: [0, 1000, 2000, 3000, 4000, 5000, 5400] }))]);
    expect(r.label).toMatch(/\(agreement to height 5000\)$/);
    expect(r.heights).toEqual({ x86_64: 5342, aarch64: 5400 });
  });
});

// Review fix (P1, round 1): the base's cold-sync.py reads the node launch env from the head's
// src-tauri/src/node.rs (the base's harness, the head's data). plan refuses a node.rs whose launch
// constants are not shaped like the app's (CITRATE_* names, a plain key file name, integer values),
// so a head cannot put PATH, a loader variable or a path into the env of the process that produces
// the agreement evidence. (cold-sync.py is class C, so the check lives here, in the base's copy.)
describe("plan shape-checks the node.rs launch constants", () => {
  const nodeRs = fs.readFileSync(path.join(repo, "src-tauri", "src", "node.rs"), "utf8");
  const swap = (name, value) => nodeRs.replace(new RegExp(`const ${name}: &str = "[^"]*";`), `const ${name}: &str = "${value}";`);

  it("the app's node.rs is accepted", () => {
    expect(checkLaunchConstants(nodeRs).consensus).toEqual([["CITRATE_BLOCK_V2", "1"]]);
  });

  it.each([
    ["NODE_BLOCK_V2_ENV", "LD_PRELOAD"],
    ["NODE_BLOCK_V2_ENV", "PATH"],
    ["NODE_STORAGE_KEY_FILE_ENV", "HOME"],
    ["NODE_VALIDATOR_REGISTRY_ENV", "DYLD_INSERT_LIBRARIES"],
    ["NODE_VALIDATOR_ACTIVATION_HEIGHT_ENV", "CITRATE_METRICS_ADDR"],
    ["NODE_VALIDATOR_REGISTRY_ENV", "CITRATE_BLOCK_V2"],
    ["NODE_BLOCK_V2_VALUE", "/tmp/x.so"],
    ["NODE_VALIDATOR_ACTIVATION_HEIGHT_VALUE", "2000; rm"],
    ["NODE_STORAGE_KEY_FILE", "../../evidence/key"],
  ])("%s = %s is refused", (name, value) => {
    expect(() => checkLaunchConstants(swap(name, value))).toThrow(/node\.rs/);
  });

  it("a node.rs without a constant is refused (fail closed)", () => {
    expect(() => checkLaunchConstants(nodeRs.replace(/const NODE_BLOCK_V2_ENV: &str = "[^"]*";/, ""))).toThrow(/NODE_BLOCK_V2_ENV/);
  });
});

// Independent review (P1 x2, P2): the judging scripts and the r1007 reference are always the default
// branch tip's (never HEAD on a dispatch, never another base branch's on a PR to it); a PR to any
// other base fails the scope; a dispatch cannot bound the run below 5000 blocks; summarize refuses an
// anchor below 5000.
describe("the judge is the default branch, the bound is at least 5000 blocks", () => {
  const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "lq-chain-agreement.yml"), "utf8");
  const code = wf.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
  const scope = code.slice(code.indexOf("\n  scope:"), code.indexOf("\n  leg:"));

  it("the scope job reads the scripts and the reference from the default branch tip, for every event", () => {
    expect(scope).toMatch(/DEFAULT_BRANCH: \$\{\{ github\.event\.repository\.default_branch \}\}/);
    expect(scope).toMatch(/base=\$\(git rev-parse --verify "refs\/remotes\/origin\/\$DEFAULT_BRANCH\^\{commit\}"\)/);
    expect(scope).not.toMatch(/base=HEAD/);
    expect(scope).not.toMatch(/base="\$PR_BASE"/);
  });

  // LQ hardening (#868 P3): a stacked PR (base is not the default branch) is not judged here: the
  // scope reports why and the verdict job is SKIPPED (neutral, never a success that lq / chain-touch
  // could count), instead of a red check on every stacked PR.
  it("a pull_request to another base branch is skipped with a reason, never run and never green", () => {
    expect(scope).toMatch(/PR_BASE_REF: \$\{\{ github\.event\.pull_request\.base\.ref \}\}/);
    expect(scope).not.toMatch(/\[ "\$PR_BASE_REF" = "\$DEFAULT_BRANCH" \] \|\| \{ echo "::error/);
    const m = scope.match(/elif \[ "\$EVENT" = pull_request \] && \[ "\$PR_BASE_REF" != "\$DEFAULT_BRANCH" \]; then\n\s+run=false why="([^"]*)"/);
    expect(m, "stacked-PR branch").toBeTruthy();
    expect(m[1]).toMatch(/stacked/);
    expect(m[1]).not.toMatch(/PR_BASE_REF/);
    // It is decided before the label: a chain-touch label on a stacked PR does not start the legs.
    expect(scope.indexOf('[ "$PR_BASE_REF" != "$DEFAULT_BRANCH" ]; then')).toBeGreaterThan(0);
    expect(scope.indexOf('[ "$PR_BASE_REF" != "$DEFAULT_BRANCH" ]; then')).toBeLessThan(scope.indexOf("label chain-touch"));
  });

  // LQ hardening (#868 P3): no bootstrap fallback to the head's scripts, so it cannot reopen.
  it("the judging scripts never come from the head: missing on the default branch fails the scope", () => {
    expect(scope).not.toMatch(/tar -c "\$\{files\[@\]\}"/);
    expect(scope).not.toMatch(/bootstrap/);
    expect(scope).toMatch(/git cat-file -e "\$base:scripts\/ci\/lq\/chain-agreement\.mjs" 2>\/dev\/null \|\| \{ echo "::error[^\n]*exit 1; \}/);
    expect(scope).toMatch(/git archive "\$base" "\$\{files\[@\]\}" \| tar -x -C "\$T"/);
  });

  it("a dispatch cannot bound the run below 5000 blocks", () => {
    expect(code).toMatch(/\(\( IN_BLOCKS >= 5000 \)\) \|\| \{ echo "::error[^\n]*exit 1; \}/);
  });

  it("summarize refuses an agreement anchor below 5000", () => {
    expect(() => summarize(verdict({ heights: [0, 1000, 2000, 3000, 4000] }), negative(), opts())).toThrow(/below 5000/);
    expect(summarize(verdict(), negative(), opts()).height).toBe(5342);
  });
});

// LQ-WP22d (core#1695 item 2): the reference network is the base branch's active profile, not a
// constant. On the shipped tree that is genesis-2026-12 (TOK1B, chain 40204). The base branch's copy
// of this script and its profiles.json judge, so a head still cannot move the reference.
describe("the reference network is the base branch's active profile", () => {
  const shipped = () => JSON.parse(fs.readFileSync(path.join(repo, "src-tauri/network/profiles.json"), "utf8"));
  const TOK1B = Object.freeze({ chainId: 40204, genesisHash: "0xe369690404ecbcaeeeca7e9706ee0398e25c8d35e49c9752ff3fa94fdcdff82e" });
  const tokVerdict = () => verdict({ chainId: TOK1B.chainId, genesis: TOK1B.genesisHash, hash: (x) => (x === 0 ? TOK1B.genesisHash : h(x)) });
  const tokWrong = TOK1B.genesisHash.slice(0, -1) + "0";
  const tokNegative = () => negative({}, {
    endpoint_identity: `https://rpc.citrate.ai block 0 is ${TOK1B.genesisHash}, the profile genesis is ${tokWrong}`,
    local_genesis: `the node's block 0 is ${TOK1B.genesisHash}, the profile genesis is ${tokWrong}: wrong chain, refused and stopped`,
  });

  it("the shipped profiles name genesis-2026-12 (TOK1B) as the reference", () => {
    expect(referenceOf(shipped())).toEqual({ name: "genesis-2026-12", ...TOK1B });
    expect(() => checkReference(shipped(), shipped())).not.toThrow();
  });

  // L0-WP01y (LQ-FU round 5, the plan half of #1827): the base's cold-sync.py reads the head's
  // genesisProfile and nodeGenesisProfiles.<gp>.compiledActivations to decide whether the node takes
  // its validator activations from the genesis or asks the book for a ValidatorRegistry. A head may
  // not move either: the base branch's values judge, a missing base entry is refused (fail closed).
  it("a head that turns off the reference genesis profile's compiled activations is refused", () => {
    const head = shipped();
    head.nodeGenesisProfiles.tok1b.compiledActivations = false;
    expect(() => checkReference(head, shipped())).toThrow(/compiledActivations/);
  });

  it("a head that drops the reference genesis profile's node entry is refused", () => {
    const head = shipped();
    delete head.nodeGenesisProfiles.tok1b;
    expect(() => checkReference(head, shipped())).toThrow(/compiledActivations/);
    const none = shipped();
    delete none.nodeGenesisProfiles;
    expect(() => checkReference(none, shipped())).toThrow(/compiledActivations/);
  });

  it("a head that renames the active profile's genesis profile is refused", () => {
    const head = shipped();
    head.profiles[head.active].genesisProfile = "r1007";
    expect(() => checkReference(head, shipped())).toThrow(/genesisProfile/);
  });

  it("a base branch with no genesis profile or no compiledActivations for it is refused (fail closed)", () => {
    const noGp = shipped();
    delete noGp.profiles[noGp.active].genesisProfile;
    expect(() => checkReference(shipped(), noGp)).toThrow(/genesisProfile/);
    const noEntry = shipped();
    delete noEntry.nodeGenesisProfiles.tok1b;
    expect(() => checkReference(shipped(), noEntry)).toThrow(/compiledActivations/);
    const notBool = shipped();
    notBool.nodeGenesisProfiles.tok1b.compiledActivations = "true";
    expect(() => checkReference(shipped(), notBool)).toThrow(/compiledActivations/);
  });

  // L0-WP01y (REV-POOL 6361285661): the base check refuses on its own, not only through a
  // head-vs-base mismatch: a head exactly as bad as the base is still refused, in the base wording.
  it("a head as bad as the base branch is still refused by the base check (fail closed)", () => {
    const noGp = () => { const d = shipped(); delete d.profiles[d.active].genesisProfile; return d; };
    expect(() => checkReference(noGp(), noGp())).toThrow(/base branch's .* has no genesisProfile \(fail closed\)/);
    const noEntry = () => { const d = shipped(); delete d.nodeGenesisProfiles.tok1b; return d; };
    expect(() => checkReference(noEntry(), noEntry())).toThrow(/base branch's nodeGenesisProfiles\.tok1b\.compiledActivations .*\(fail closed\)/);
    const notBool = () => { const d = shipped(); d.nodeGenesisProfiles.tok1b.compiledActivations = "true"; return d; };
    expect(() => checkReference(notBool(), notBool())).toThrow(/base branch's nodeGenesisProfiles\.tok1b\.compiledActivations .*\(fail closed\)/);
  });

  // cold-sync.py reads the flag with `is True`: a head value that only loosely equals the base's
  // (1, "true") is refused, so the comparison stays strict.
  it("a head compiledActivations that is not a boolean is refused against a true base", () => {
    for (const v of [1, "true", "1"]) {
      const head = shipped();
      head.nodeGenesisProfiles.tok1b.compiledActivations = v;
      expect(() => checkReference(head, shipped()), String(v)).toThrow(/the head's nodeGenesisProfiles\.tok1b\.compiledActivations/);
    }
  });

  it("the shipped genesis profile compiles its activations and passes against itself", () => {
    const s = shipped();
    expect(s.profiles[s.active].genesisProfile).toBe("tok1b");
    expect(s.nodeGenesisProfiles.tok1b.compiledActivations).toBe(true);
    expect(() => checkReference(shipped(), shipped())).not.toThrow();
  });

  it("a retired active profile, a missing one, or one with a malformed genesis or chain id is refused", () => {
    const retired = shipped();
    retired.active = "r1007"; // still carries its retired note
    expect(() => referenceOf(retired)).toThrow(/retired/);
    const missing = shipped();
    missing.active = "nowhere";
    expect(() => referenceOf(missing)).toThrow(/no active profile/);
    const badHash = shipped();
    badHash.profiles[badHash.active].genesisHash = "0x1234";
    expect(() => referenceOf(badHash)).toThrow(/genesis/);
    const badId = shipped();
    badId.profiles[badId.active].chainId = "40204";
    expect(() => referenceOf(badId)).toThrow(/chain id/);
  });

  it("a TOK1B run is recorded against the TOK1B reference", () => {
    const s = summarize(tokVerdict(), tokNegative(), opts({ reference: TOK1B }));
    expect(s.chainId).toBe(40204);
    expect(s.genesisHash).toBe(TOK1B.genesisHash);
    expect(s.label).toBe("agreement to height 5342");
  });

  it("a run on another genesis than the reference is refused", () => {
    expect(() => summarize(verdict(), negative(), opts({ reference: TOK1B }))).toThrow(/genesis/);
    expect(() => summarize(tokVerdict(), tokNegative(), opts({ reference: R1007 }))).toThrow(/genesis/);
  });

  it("summarize without a well-formed reference is refused", () => {
    expect(() => summarize(tokVerdict(), tokNegative(), opts({ reference: undefined }))).toThrow(/reference/);
    expect(() => summarize(tokVerdict(), tokNegative(), opts({ reference: { chainId: 40204, genesisHash: "0x12" } }))).toThrow(/reference/);
  });

  it("the summarize CLI needs --reference (the base branch's profiles)", () => {
    const r = spawnSync(process.execPath, [SCRIPT, "summarize", "--verdict", "v.json", "--out", "o.json"], { encoding: "utf8" });
    expect(r.status).toBe(2);
    expect(r.stderr).toMatch(/--reference/);
  });

  it("the workflow passes the base branch's profiles to summarize too", () => {
    const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "lq-chain-agreement.yml"), "utf8");
    const code = wf.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
    const at = code.indexOf('chain-agreement.mjs" summarize ');
    expect(at).toBeGreaterThan(-1);
    const call = code.slice(at, code.indexOf("--out", at));
    expect(call).toContain('--reference "$T/src-tauri-base/network/profiles.json"');
  });

  it("the agreement-guard check reads the whole file list (grep without -q)", () => {
    const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "lq-chain-agreement.yml"), "utf8");
    const line = wf.split("\n").find((l) => l.includes('git diff --name-only "$base...HEAD"'));
    expect(line).toBeDefined();
    expect(line).toContain(">/dev/null; then");
    expect(line.split("|")[1].trim().split(/\s+/).slice(1).some((w) => /^-[A-Za-z]*q/.test(w))).toBe(false);
  });
});
