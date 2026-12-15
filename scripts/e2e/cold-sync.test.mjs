// @vitest-environment node
//
// RC52 gate G4 (app side): scripts/e2e/cold-sync.py, the cold-sync harness for the node sidecar on
// the K6 network profile.
//
// The node is a stand-in (fixtures/stand-in-node.py) that takes the real command line and serves a
// JSON-RPC; the network RPC is a local stand-in. The live run against a real node and the public
// RPC is the workflow `.github/workflows/cold-sync.yml` and the PR evidence.
//
// 1. Launch spec: the node starts the way NodeManager::build_spec starts it (the profile's
//    --network, --data-dir, --config with the profile's bootnodes and chain id, the storage key as
//    a file path, the consensus env read from node.rs and the address book), in a temp dir that is
//    deleted afterwards, on ports that are not the app's.
// 2. The genesis gate: a profile whose genesis is not the network's, or a node whose block 0 is not
//    the profile's, is refused. So is a profile that is not ready (K6: null fields) or malformed.
// 3. Sync: bounded and to-tip targets pass; a stalled head, a fork, a dead node, no peers, a wrong
//    chain id and an unencrypted data dir fail. Every failure still deletes the temp dir.
// 4. Tripwire: no script outside the K6 profile and the member config carries a bootnode key or a
//    literal `--network testnet`, so a stale copy of the network cannot come back.
import { describe, expect, it, beforeAll, afterAll, beforeEach, afterEach, vi } from "vitest";
import { execFile, spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..", "..");
const script = path.join(here, "cold-sync.py");
const standIn = path.join(here, "fixtures", "stand-in-node.py");
const PY = process.env.COLD_SYNC_PYTHON || "python3";
// Each case starts a node process and polls it; the slowest (timeouts) take a few seconds.
vi.setConfig({ testTimeout: 60_000 });

const GENESIS = "0x" + "ab".repeat(32);
const OTHER = "0x" + "cd".repeat(32);
const REGISTRY = "0x1111111111111111111111111111111111111111";
const sha = (s) => "0x" + crypto.createHash("sha256").update(s).digest("hex");
const hashAt = (seed, h) => (h === 0 ? remote.genesis : sha(`${seed}:${h}`));
// The network's selected-parent chain: block h's parent is the chain block at h - 1. With
// `decoyEvery`, eth_getBlockByNumber answers a sibling at every multiple (not canonical, as on r1006).
const isDecoy = (h) => remote.decoyEvery && h > 0 && h % remote.decoyEvery === 0;
const remoteBlock = (h, decoy) => ({
  number: "0x" + h.toString(16),
  hash: decoy ? sha(`decoy:${h}`) : hashAt(remote.seed, h),
  parentHash: h > 0 ? hashAt(remote.seed, h - 1) : "0x" + "00".repeat(32),
  selectedParentHash: h > 0 ? hashAt(remote.seed, h - 1) : "0x" + "00".repeat(32),
});
const remoteMissing = (h) => remote.missing && remote.missing[0] <= h && h <= remote.missing[1];
let remoteIndex = null;
function remoteByHash(hash) {
  if (!remoteIndex || remoteIndex.head !== remote.head || remoteIndex.seed !== remote.seed || remoteIndex.decoyEvery !== remote.decoyEvery) {
    const map = new Map();
    for (let h = 0; h <= remote.head; h++) {
      map.set(hashAt(remote.seed, h), [h, false]);
      if (isDecoy(h)) map.set(sha(`decoy:${h}`), [h, true]);
    }
    remoteIndex = { head: remote.head, seed: remote.seed, decoyEvery: remote.decoyEvery, map };
  }
  const hit = remoteIndex.map.get(String(hash).toLowerCase());
  return !hit || remoteMissing(hit[0]) ? null : remoteBlock(hit[0], hit[1]);
}

function py(args, opts = {}) {
  return new Promise((resolve) => {
    execFile(PY, args, { timeout: 60_000, ...opts }, (err, stdout, stderr) => {
      resolve({ code: err ? (typeof err.code === "number" ? err.code : 1) : 0, stdout, stderr });
    });
  });
}

// ── the network RPC stand-in ─────────────────────────────────────────────────────────────────────
const remote = { chainId: 40204, genesis: GENESIS, head: 1200, seed: "main", missing: null, decoyEvery: null };
const server = http.createServer((req, res) => {
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", () => {
    const { id, method, params = [] } = JSON.parse(body);
    let result = null;
    if (method === "eth_chainId") result = "0x" + remote.chainId.toString(16);
    else if (method === "eth_blockNumber") result = "0x" + remote.head.toString(16);
    else if (method === "eth_getBlockByNumber") {
      const h = params[0] === "latest" ? remote.head : parseInt(params[0], 16);
      result = h > remote.head || remoteMissing(h) ? null : remoteBlock(h, isDecoy(h));
    } else if (method === "eth_getBlockByHash") result = remoteByHash(params[0]);
    res.setHeader("content-type", "application/json");
    res.end(JSON.stringify({ jsonrpc: "2.0", id, result }));
  });
});
let rpcUrl;
beforeAll(() => new Promise((r) => server.listen(0, "127.0.0.1", () => r((rpcUrl = `http://127.0.0.1:${server.address().port}`)))));
afterAll(() => new Promise((r) => server.close(r)));

let dir;
beforeEach(() => {
  Object.assign(remote, { chainId: 40204, genesis: GENESIS, head: 1200, seed: "main", missing: null, decoyEvery: null });
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "cold-sync-test-"));
});
afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

const BOOTNODES = [
  "noise_" + "1".repeat(64) + "@boot-a.example:30303",
  "noise_" + "2".repeat(64) + "@boot-b.example:30303",
];
function profile(over = {}) {
  return {
    label: "test network",
    chainId: 40204,
    genesisHash: GENESIS,
    nodeNetwork: "testnet",
    rpcUrl,
    explorerUrl: "https://explorer.example",
    faucetUrl: "https://faucet.example",
    bootnodes: BOOTNODES,
    addressBook: "addresses/40204.json",
    genesisProfile: "testnet_beta",
    pending: {},
    ...over,
  };
}
function writeJson(name, obj) {
  const p = path.join(dir, name);
  fs.writeFileSync(p, JSON.stringify(obj, null, 2));
  return p;
}
function book(genesis = GENESIS, addresses = { ValidatorRegistry: REGISTRY }, chainId = 40204) {
  return writeJson("book.json", { chainId, genesisHash: genesis, addresses });
}
// The node: a wrapper that points the stand-in at its behaviour file (cold-sync.py gives the node a
// minimal env, so the wrapper is the only way in).
function node(behaviour = {}) {
  const record = path.join(dir, "record.json");
  const cfg = writeJson("stand-in.json", { record, chainId: 40204, genesis: GENESIS, rate: 2000, peers: 3, ...behaviour });
  const bin = path.join(dir, "citrate");
  fs.writeFileSync(bin, `#!/bin/sh\nSTAND_IN_CFG='${cfg}' exec ${PY} '${standIn}' "$@"\n`, { mode: 0o755 });
  return { bin, record };
}
async function run({ prof = profile(), behaviour, extra = [], blocks = "1000", every = "100", timeout = "20", bookAddresses, bookGenesis = GENESIS, bookChainId } = {}) {
  const { bin, record } = node(behaviour);
  const out = path.join(dir, "out");
  const args = [script, "--node-bin", bin, "--profile", writeJson("profile.json", prof), "--address-book", book(bookGenesis, bookAddresses, bookChainId), "--out", out];
  args.push("--every", every, "--timeout", timeout, "--poll", "0.2", "--genesis-wait", "10");
  if (blocks !== null) args.push("--blocks", blocks);
  const r = await py([...args, ...extra]);
  const vp = path.join(out, "verdict.json");
  const v = fs.existsSync(vp) ? JSON.parse(fs.readFileSync(vp, "utf8")) : null;
  const rec = fs.existsSync(record) ? JSON.parse(fs.readFileSync(record, "utf8")) : null;
  return { ...r, v, rec };
}
const failed = (v) => v.rules.filter((r) => r.status === "FAIL").map((r) => r.rule).sort();
const status = (v, rule) => v.rules.find((r) => r.rule === rule)?.status;
const nodeRs = fs.readFileSync(path.join(repo, "src-tauri", "src", "node.rs"), "utf8");
const rsConst = (name) => nodeRs.match(new RegExp(`const ${name}: &str = "([^"]*)";`))[1];

describe("launch spec (NodeManager::build_spec)", () => {
  it("starts the node like the app: profile network and config, key file, consensus env, temp dir removed", async () => {
    const r = await run();
    expect(r.v.verdict, r.stderr).toBe("PASS");
    expect(r.code).toBe(0);
    const { argv, env, config } = r.rec;
    // --network from the profile, --data-dir, --config inside the data dir; no mining flags.
    expect(argv[argv.indexOf("--network") + 1]).toBe("testnet");
    const dataDir = argv[argv.indexOf("--data-dir") + 1];
    expect(argv[argv.indexOf("--config") + 1]).toBe(path.join(dataDir, "node.toml"));
    expect(argv).not.toContain("--mine");
    expect(argv).not.toContain("--coinbase");
    // The config: the profile's bootnodes and chain id, the data dir, RPC on loopback and not the
    // app's ports (the member's own node may be running), mining off.
    const nodes = [...config.match(/bootstrap_nodes\s*=\s*\[([^\]]*)\]/s)[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    expect(nodes).toEqual(BOOTNODES);
    expect(config).toMatch(/^chain_id = 40204$/m);
    // RC52: the genesis profile the node must build its block 0 from.
    expect(config.match(/\[chain\][^[]*?^genesis_profile\s*=\s*"([^"]*)"/ms)?.[1]).toBe("testnet_beta");
    expect(config).toContain(`data_dir = "${dataDir}"`);
    const rpcAddr = config.match(/\[rpc\][^[]*?listen_addr\s*=\s*"([^"]+)"/s)[1];
    expect(rpcAddr).toMatch(/^127\.0\.0\.1:\d+$/);
    expect(rpcAddr).not.toBe("127.0.0.1:8545");
    expect(config.match(/\[network\][^[]*?listen_addr\s*=\s*"([^"]+)"/s)[1]).not.toMatch(/:30303$/);
    expect(config.match(/\[mining\][^[]*?^enabled\s*=\s*(\w+)/ms)[1]).toBe("false");
    // The storage key is a file path (owner-only, 64 hex digits), never the key itself.
    expect(env.CITRATE_STORAGE_KEY).toBeUndefined();
    expect(env.CITRATE_STORAGE_KEY_FILE.startsWith(dataDir)).toBe(true);
    expect(r.rec.keyFileMode).toBe("0o600");
    expect(r.rec.keyLen).toBe(64);
    // Consensus env: the values node.rs gives the sidecar, the registry from the address book.
    expect(env.CITRATE_BLOCK_V2).toBe(rsConst("NODE_BLOCK_V2_VALUE"));
    expect(env.CITRATE_VALIDATOR_ACTIVATION_HEIGHT).toBe(rsConst("NODE_VALIDATOR_ACTIVATION_HEIGHT_VALUE"));
    expect(env.CITRATE_VALIDATOR_REGISTRY).toBe(REGISTRY);
    expect(env.CITRATE_DAG_PRUNE_RETAIN).toBeUndefined();
    expect(env.NO_COLOR).toBe("1");
    // Nothing reaches the member's home or the app's metrics port.
    expect(env.HOME.startsWith(dataDir) || dataDir.startsWith(path.dirname(env.HOME))).toBe(true);
    expect(env.HOME).not.toBe(os.homedir());
    expect(env.CITRATE_METRICS_ADDR).toMatch(/^127\.0\.0\.1:\d+$/);
    expect(env.CITRATE_METRICS_ADDR).not.toBe("127.0.0.1:9090");
    // The temp dir is gone and the verdict says so.
    expect(fs.existsSync(dataDir)).toBe(false);
    expect(r.v.data_dir_removed).toBe(true);
    expect(status(r.v, "cleanup")).toBe("ok");
  });

  it("RC52: on a genesis with compiled activations (r1006) it names that genesis profile and passes no validator override", async () => {
    const r = await run({ prof: profile({ genesisProfile: "r1006" }) });
    expect(r.v.verdict, r.stderr).toBe("PASS");
    const { env, config } = r.rec;
    expect(config.match(/\[chain\][^[]*?^genesis_profile\s*=\s*"([^"]*)"/ms)?.[1]).toBe("r1006");
    // The node refuses an env activation height or registry that differs from the compiled ones.
    expect(env.CITRATE_VALIDATOR_ACTIVATION_HEIGHT).toBeUndefined();
    expect(env.CITRATE_VALIDATOR_REGISTRY).toBeUndefined();
    expect(env.CITRATE_BLOCK_V2).toBe(rsConst("NODE_BLOCK_V2_VALUE"));
    expect(r.v.node.env).not.toContain("CITRATE_VALIDATOR_ACTIVATION_HEIGHT");
  });

  // LQ-WP22d follow-up: a genesis that compiles its activations (r1006, r1007, tok1b) takes no
  // validator registry from the book, so its book need not name one (the TOK1B book names none).
  for (const gp of ["r1006", "tok1b"]) {
    it(`a compiled-activations genesis (${gp}) runs with a book that names no ValidatorRegistry`, async () => {
      const r = await run({ prof: profile({ genesisProfile: gp }), bookAddresses: { EntryPoint: "0x" + "e1".repeat(20) } });
      expect(r.code, r.stderr).toBe(0);
      expect(r.v.verdict, r.stderr).toBe("PASS");
      expect(r.v.profile.compiledActivations).toBe(true);
      expect(r.rec.env.CITRATE_VALIDATOR_REGISTRY).toBeUndefined();
      expect(r.rec.env.CITRATE_VALIDATOR_ACTIVATION_HEIGHT).toBeUndefined();
    });
  }

  it("a genesis without compiled activations still needs the book's ValidatorRegistry, and starts no node", async () => {
    const r = await run({ prof: profile({ genesisProfile: "testnet_beta" }), bookAddresses: { EntryPoint: "0x" + "e1".repeat(20) } });
    expect(r.code).toBe(2);
    expect(r.rec).toBeNull();
    expect(r.v.rules[0]).toMatchObject({ rule: "profile", status: "FAIL" });
    expect(r.v.rules[0].detail).toMatch(/no ValidatorRegistry/);
    expect(r.v.rules[0].detail).toMatch(/does not compile its activations/);
  });

  // The book is checked against the profile's genesis and chain id before the compiled-activations
  // genesis skips the registry: a book for another network is refused on every genesis, so the skip
  // cannot let a wrong book through. The book names no ValidatorRegistry, so the only refusal left
  // is the genesis or chain id check.
  for (const gp of ["r1006", "tok1b"]) {
    for (const [what, over, detail] of [
      ["another genesis", { bookGenesis: OTHER }, /is for genesis 0xcdcd/],
      ["another chain id", { bookChainId: 1 }, /is for chain 1,/],
    ]) {
      it(`a compiled-activations genesis (${gp}) refuses a book for ${what}, and starts no node`, async () => {
        const r = await run({ prof: profile({ genesisProfile: gp }), bookAddresses: { EntryPoint: "0x" + "e1".repeat(20) }, ...over });
        expect(r.code, r.stderr).toBe(2);
        expect(r.rec).toBeNull();
        expect(r.v.verdict).toBe("FAIL");
        expect(r.v.rules[0]).toMatchObject({ rule: "profile", status: "FAIL" });
        expect(r.v.rules[0].detail).toMatch(detail);
      });
    }
  }

  for (const [what, gp] of [["a genesis profile the bundled node does not build", "r9999"], ["no genesis profile", null],
    ["a malformed genesis profile", "r1006\"\nx = 1"]]) {
    it(`RC52: refuses a profile with ${what}, and starts no node`, async () => {
      const r = await run({ prof: profile({ genesisProfile: gp }) });
      expect(r.code).toBe(2);
      expect(r.rec).toBeNull();
      expect(r.v.rules[0]).toMatchObject({ rule: "profile", status: "FAIL" });
      expect(r.v.rules[0].detail).toMatch(/genesisProfile/);
    });
  }

  it("has no option to point the node at an existing data dir", async () => {
    const r = await py([script, "--help"]);
    expect(r.code).toBe(0);
    expect(r.stdout).not.toMatch(/--data-dir/);
    expect(r.stdout).toMatch(/--profile/);
  });

  it("refuses an RPC port that something already answers on, and starts no node", async () => {
    const busy = net.createServer();
    await new Promise((res) => busy.listen(0, "127.0.0.1", res));
    const r = await run({ extra: ["--rpc-port", String(busy.address().port)] });
    await new Promise((res) => busy.close(res));
    expect(r.code).toBe(2);
    expect(r.rec).toBeNull();
  });
});

describe("the genesis gate", () => {
  it("refuses a profile whose genesis is not the network's block 0, and does not sync", async () => {
    remote.genesis = OTHER;
    const r = await run();
    expect(r.code).toBe(1);
    expect(r.v.verdict).toBe("FAIL");
    expect(failed(r.v)).toContain("endpoint_identity");
    expect(status(r.v, "reaches_target")).toBe("skip");
    expect(r.v.reasons.join(" ")).toMatch(/block 0/);
  });

  it("refuses a node whose block 0 is not the profile's genesis (wrong chain), and stops it", async () => {
    const r = await run({ behaviour: { genesis: OTHER } });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toEqual(["local_genesis"]);
    expect(status(r.v, "reaches_target")).toBe("skip");
    expect(r.v.node.local_genesis).toBe(OTHER);
    expect(r.v.data_dir_removed).toBe(true);
  });

  it("refuses a node on another chain id", async () => {
    const r = await run({ behaviour: { chainId: 1 } });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toContain("node_chain_id");
  });

  it("refuses a network RPC on another chain id", async () => {
    remote.chainId = 1;
    const r = await run();
    expect(failed(r.v)).toContain("endpoint_identity");
  });

  it("refuses an address book for another genesis", async () => {
    const { bin, record } = node();
    const out = path.join(dir, "out");
    const r = await py([script, "--node-bin", bin, "--profile", writeJson("profile.json", profile()), "--address-book", book(OTHER), "--out", out, "--blocks", "10"]);
    expect(r.code).toBe(2);
    expect(fs.existsSync(record)).toBe(false);
    expect(JSON.parse(fs.readFileSync(path.join(out, "verdict.json"), "utf8")).rules[0]).toMatchObject({ rule: "profile", status: "FAIL" });
  });

  const notReady = {
    "a null genesis (a K6 profile that is not set yet)": { genesisHash: null },
    "a malformed genesis": { genesisHash: "0x1234" },
    "an all-zero genesis": { genesisHash: "0x" + "0".repeat(64) },
    "no bootnodes": { bootnodes: [] },
    "null bootnodes": { bootnodes: null },
    "a null node network": { nodeNetwork: null },
    "a chain id that is not a number": { chainId: "40204" },
    "a pending entry": { pending: { genesisHash: "recorded at the genesis cut" } },
  };
  for (const [name, over] of Object.entries(notReady)) {
    it(`refuses a profile with ${name}, and starts no node`, async () => {
      const r = await run({ prof: profile(over) });
      expect(r.code).toBe(2);
      expect(r.rec).toBeNull();
      expect(r.v.verdict).toBe("FAIL");
      expect(r.v.rules[0]).toMatchObject({ rule: "profile", status: "FAIL" });
    });
  }

  it("reads a named profile out of a profiles.json, and refuses an unknown name", async () => {
    const all = { active: "a", profiles: { a: profile(), b: profile({ genesisHash: null }) } };
    const p = writeJson("profiles.json", all);
    const { bin } = node();
    const out = path.join(dir, "out");
    const base = [script, "--node-bin", bin, "--profiles", p, "--address-book", book(), "--out", out, "--blocks", "300", "--every", "100", "--poll", "0.2"];
    expect((await py(base)).code).toBe(0); // the active one
    expect(JSON.parse(fs.readFileSync(path.join(out, "verdict.json"), "utf8")).profile.name).toBe("a");
    expect((await py([...base, "--name", "b"])).code).toBe(2);
    expect((await py([...base, "--name", "nope"])).code).toBe(2);
  });
});

describe("sync", () => {
  it("passes a bounded run and checks every K blocks against the network", async () => {
    const r = await run({ blocks: "1000", every: "100" });
    expect(r.code).toBe(0);
    expect(r.v.mode).toBe("bounded");
    expect(r.v.sync.final_head).toBeGreaterThanOrEqual(1000);
    expect(r.v.sync.checked_heights.slice(0, 3)).toEqual([0, 100, 200]);
    expect(r.v.sync.checked_heights.length).toBeGreaterThanOrEqual(11);
    expect(r.v.sync.mismatches).toEqual([]);
    expect(failed(r.v)).toEqual([]);
  });

  it("passes a to-tip run once the head reaches the network's", async () => {
    remote.head = 1500;
    const r = await run({ blocks: null, extra: ["--tip-slack", "5"] });
    expect(r.code, r.stderr).toBe(0);
    expect(r.v.mode).toBe("tip");
    expect(r.v.sync.final_head).toBeGreaterThanOrEqual(1495);
  });

  it("fails a fork and names the first height that disagrees (the walks' common ancestor + 1)", async () => {
    const r = await run({ behaviour: { forkAt: 450 } });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toEqual(["agrees"]);
    expect(r.v.sync.mismatches[0].height).toBe(450);
    expect(r.v.sync.common_ancestor).toMatchObject({ height: 449 });
  });

  // RC52 / chain#421 class: eth_getBlockByNumber is not canonical on r1006, even deep below the tip
  // (DGX G4, fed#331): by number two sides can name different blocks at a height on the same chain.
  it("passes when by-number answers differ but the selected-parent chains are the same", async () => {
    remote.decoyEvery = 100;
    const r = await run({ blocks: "1000", every: "100", behaviour: { decoyEvery: 300 } });
    expect(r.code, r.stderr).toBe(0);
    expect(failed(r.v)).toEqual([]);
    expect(r.v.sync.mismatches).toEqual([]);
    expect(r.v.sync.anchor?.height).toBe(Math.min(r.v.sync.final_head, r.v.sync.remote_head) - r.v.sync.lag);
    expect(r.v.sync.walk?.reaches_genesis).toBe(true);
  });

  it("fails when the node's chain is another chain, even if by-number answers agree", async () => {
    const r = await run({ behaviour: { forkAt: 1, forkSeed: "other" } });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toEqual(["agrees"]);
    expect(r.v.sync.mismatches[0].height).toBe(1);
  });

  it("fails a head that stalls before the target", async () => {
    const r = await run({ behaviour: { headMax: 50 }, timeout: "3" });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toContain("reaches_target");
    expect(r.v.data_dir_removed).toBe(true);
  });

  it("fails a node that exits during the run", async () => {
    const r = await run({ behaviour: { rate: 50, exitAfter: 1.5 }, timeout: "10" });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toContain("node_alive");
  });

  it("fails a node that never answers RPC", async () => {
    const r = await run({ behaviour: { noRpc: true }, timeout: "3", extra: ["--genesis-wait", "2"] });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toContain("local_genesis");
    expect(r.v.data_dir_removed).toBe(true);
  });

  it("fails a node with no peers", async () => {
    const r = await run({ behaviour: { peers: 0 } });
    expect(failed(r.v)).toContain("peers");
  });

  it("fails a data dir with no encryption at rest", async () => {
    const r = await run({ behaviour: { encMeta: false } });
    expect(failed(r.v)).toEqual(["at_rest"]);
  });

  it("fails a node binary whose sha256 is not the expected one, and starts no node", async () => {
    const r = await run({ extra: ["--expect-sha256", "0".repeat(64)] });
    expect(r.code).toBe(2);
    expect(r.rec).toBeNull();
  });
});

describe("every height is covered by the selected-parent walk (review round 1, item 1; RC52)", () => {
  for (const side of ["network", "node"]) {
    it(`fails when the ${side} cannot serve a block on its selected-parent walk`, async () => {
      remote.head = 2000;
      if (side === "network") remote.missing = [1300, 1999];
      const r = await run({ blocks: "1500", every: "100", timeout: "4", behaviour: side === "node" ? { missing: [1, 1000] } : {} });
      expect(r.code).toBe(1);
      expect(r.v.verdict).toBe("FAIL");
      expect(failed(r.v)).toEqual(["agrees"]);
      expect(r.v.sync.walk?.error).toMatch(new RegExp(`the ${side}'s selected-parent walk stopped at height \\d+`));
    });
  }

  it("covers every height up to the last safe height (the anchor), listing every K-th and the anchor", async () => {
    const r = await run({ blocks: "1000", every: "100" });
    expect(r.code).toBe(0);
    const safe = Math.min(r.v.sync.final_head, r.v.sync.remote_head) - r.v.sync.lag;
    const want = [];
    for (let h = 0; h <= safe; h += 100) want.push(h);
    if (want[want.length - 1] !== safe) want.push(safe);
    expect(r.v.sync.checked_heights).toEqual(want);
    // Every height 0..anchor is covered: both walks met at the anchor and the node's reached block 0.
    expect(r.v.sync.anchor.height).toBe(safe);
    expect(r.v.sync.walk).toMatchObject({ reaches_genesis: true, error: null });
    expect(r.v.sync.walk.local_blocks).toBeGreaterThanOrEqual(safe);
  });
});

// 2026-11-24 (0.5.9 Linux aarch64, r1007 at 525k blocks): in bounded mode the network's head can be
// more than --walk-limit above the anchor, so its walk from the tip never reaches it. The anchor is
// then checked from the node's side: its walk to block 0, its anchor block by hash on the network,
// and the network's by-number block at every K-th height and the anchor.
describe("bounded mode with the network head beyond --walk-limit (anchored prefix)", () => {
  const anchored = (extra = {}) => {
    remote.head = 5000;
    return run({ blocks: "1000", every: "100", extra: ["--walk-limit", "200"], behaviour: { headMax: 1010, ...extra } });
  };

  it("passes: the network serves the node's anchor block, and every K-th height is the same block by number", async () => {
    const r = await anchored();
    expect(r.code, r.stderr).toBe(0);
    expect(failed(r.v)).toEqual([]);
    expect(r.v.sync.walk).toMatchObject({ method: "node walk + anchor by hash", reaches_genesis: true, error: null, remote_blocks: 1 });
    expect(r.v.sync.anchor.height).toBe(1004);
    const heights = r.v.sync.by_number.map((x) => x.height);
    expect(heights).toEqual([0, 100, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 1004]);
    expect(r.v.sync.by_number.every((x) => x.node === x.network)).toBe(true);
    expect(r.v.sync.checked_heights).toEqual(heights);
    expect(r.v.rules.find((x) => x.rule === "agrees").detail).toMatch(/serves the node's block 0x[0-9a-f]{64} at height 1004/);
  });

  it("fails a node on a fork: the network does not have its anchor block", async () => {
    const r = await anchored({ forkAt: 450 });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toEqual(["agrees"]);
    expect(r.v.sync.mismatches[0].height).toBe(1004);
  });

  it("fails when a sampled height names another block by number (strict: never a pass on a by-number doubt)", async () => {
    remote.decoyEvery = 300;
    const r = await anchored();
    expect(r.code).toBe(1);
    expect(failed(r.v)).toEqual(["agrees"]);
    expect(r.v.sync.mismatches[0].height).toBe(300);
  });

  it("fails a node whose walk does not reach the profile genesis", async () => {
    const r = await anchored({ missing: [1, 500] });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toEqual(["agrees"]);
    expect(r.v.sync.walk.error).toMatch(/the node's selected-parent walk stopped at height \d+/);
  });

  it("walks from the tip as before when the network head is within --walk-limit", async () => {
    remote.head = 1100;
    const r = await run({ blocks: "1000", every: "100", extra: ["--walk-limit", "200"], behaviour: { headMax: 1010 } });
    expect(r.code, r.stderr).toBe(0);
    expect(r.v.sync.walk.method).toBeUndefined();
    expect(r.v.sync.by_number).toBeUndefined();
    expect(r.v.sync.walk.remote_blocks).toBeGreaterThan(0);
  });
});

describe("every error path writes a verdict (review round 1, item 2)", () => {
  it("accepts a relative --node-bin", async () => {
    const { bin } = node();
    const out = path.join(dir, "out");
    const args = [script, "--node-bin", "./" + path.basename(bin), "--profile", writeJson("profile.json", profile()),
      "--address-book", book(), "--out", out, "--blocks", "300", "--every", "100", "--poll", "0.2"];
    const r = await py(args, { cwd: dir });
    expect(r.code, r.stderr).toBe(0);
    const v = JSON.parse(fs.readFileSync(path.join(out, "verdict.json"), "utf8"));
    expect(v.verdict).toBe("PASS");
    expect(path.isAbsolute(v.node.bin)).toBe(true);
  });

  it("writes a FAIL verdict when the node cannot be started, and removes the temp dir", async () => {
    const { bin } = node();
    fs.writeFileSync(bin, "#!/nonexistent/interpreter\n", { mode: 0o755 });
    const out = path.join(dir, "out");
    const work = fs.mkdtempSync(path.join(dir, "work-"));
    const r = await py([script, "--node-bin", bin, "--profile", writeJson("profile.json", profile()),
      "--address-book", book(), "--out", out, "--blocks", "300", "--work-root", work]);
    expect(r.code).toBe(1);
    expect(r.stderr).not.toMatch(/Traceback/);
    const v = JSON.parse(fs.readFileSync(path.join(out, "verdict.json"), "utf8"));
    expect(v.verdict).toBe("FAIL");
    expect(failed(v)).toContain("node_alive");
    expect(fs.readdirSync(work)).toEqual([]);
  });

  it("writes a FAIL verdict when the member config cannot be read", async () => {
    const { bin, record } = node();
    const out = path.join(dir, "out");
    const r = await py([script, "--node-bin", bin, "--profile", writeJson("profile.json", profile()),
      "--address-book", book(), "--out", out, "--member-config", path.join(dir, "missing.toml")]);
    expect(r.code).toBe(2);
    expect(r.stderr).not.toMatch(/Traceback/);
    expect(fs.existsSync(record)).toBe(false);
    const v = JSON.parse(fs.readFileSync(path.join(out, "verdict.json"), "utf8"));
    expect(v.rules.find((x) => x.rule === "launch").status).toBe("FAIL");
  });
});

describe("a signal stops the node and removes the temp dir (review round 1, item 3)", () => {
  for (const sig of ["SIGHUP", "SIGINT", "SIGTERM"]) {
    it(`${sig}: the node is stopped, the temp dir (with the key file) is gone, a verdict is written`, async () => {
      const { bin, record } = node({ rate: 5 });
      const out = path.join(dir, "out");
      const work = fs.mkdtempSync(path.join(dir, "work-"));
      const child = spawn(PY, [script, "--node-bin", bin, "--profile", writeJson("profile.json", profile()),
        "--address-book", book(), "--out", out, "--blocks", "100000", "--timeout", "60", "--poll", "0.2",
        "--work-root", work], { stdio: "ignore" });
      const exited = new Promise((res) => child.on("exit", (code, signal) => res({ code, signal })));
      let rec = null;
      for (let i = 0; i < 100 && !(rec && rec.argv.includes("--network")); i++) {
        await new Promise((res) => setTimeout(res, 100));
        try { rec = JSON.parse(fs.readFileSync(record, "utf8")); } catch { rec = null; }
      }
      expect(rec?.argv).toContain("--network");
      await new Promise((res) => setTimeout(res, 500));
      child.kill(sig);
      const { code, signal } = await exited;
      expect(signal).toBeNull();
      expect(code).toBe(1);
      let alive = true;
      try { process.kill(rec.pid, 0); } catch { alive = false; }
      if (alive) process.kill(rec.pid, "SIGKILL"); // never leave a stand-in running
      expect(alive).toBe(false);
      expect(fs.readdirSync(work)).toEqual([]);
      const v = JSON.parse(fs.readFileSync(path.join(out, "verdict.json"), "utf8"));
      expect(v.verdict).toBe("FAIL");
      expect(v.rules.find((x) => x.rule === "node_alive").detail).toMatch(/interrupted/);
      expect(v.data_dir_removed).toBe(true);
    });
  }
});

describe("a node that dies late is not read as alive (#524)", () => {
  // Both heads are capped at 350 and the target is 344 + lag 6 = 350, so the run ends with both
  // heads at 350 and the anchor is exactly 344. The node reads blocks by hash only in the final
  // selected-parent walk, which ends at block 0: it exits right after serving that one (RC52).
  it("fails node_alive when the node exits during the final agreement checks", async () => {
    remote.head = 350;
    const r = await run({ blocks: "344", every: "100", behaviour: { exitAfterHashOf: 0, headMax: 350 } });
    expect(r.code).toBe(1);
    expect(r.v.verdict).toBe("FAIL");
    expect(r.v.sync.checked_heights).toEqual([0, 100, 200, 300, 344]);
    expect(failed(r.v)).toEqual(["node_alive"]);
    expect(r.v.rules.find((x) => x.rule === "node_alive").detail).toMatch(/exited with code 4 during the final checks/);
    expect(r.v.data_dir_removed).toBe(true);
  });

  it("fails node_alive when the node exits right after the liveness probe (caught at cleanup)", async () => {
    remote.head = 350;
    const r = await run({ blocks: "344", every: "100", behaviour: { exitAfterProbeAfterHashOf: 0, headMax: 350 } });
    expect(r.code).toBe(1);
    expect(failed(r.v)).toEqual(["node_alive"]);
    expect(r.v.rules.find((x) => x.rule === "node_alive").detail).toMatch(/exited on its own with code 5/);
    expect(r.v.data_dir_removed).toBe(true);
  });
});

describe("tripwire: the network lives in the K6 profile and the member config only", () => {
  const allowed = new Set(["src-tauri/network/profiles.json", "src-tauri/config/member-node.toml"]);
  const roots = ["scripts", "src-tauri/scripts", ".github"];
  const files = [];
  const walk = (d) => {
    for (const e of fs.readdirSync(path.join(repo, d), { withFileTypes: true })) {
      const rel = path.join(d, e.name);
      if (e.isDirectory()) walk(rel);
      else if (/\.(sh|py|mjs|js|ts|ya?ml|toml|json)$/.test(e.name) && !/\.test\.mjs$/.test(e.name)) files.push(rel);
    }
  };
  for (const r of roots) if (fs.existsSync(path.join(repo, r))) walk(r);

  it("no script carries a bootnode key or launches a node with a literal --network testnet", () => {
    const hits = [];
    for (const f of files) {
      if (allowed.has(f)) continue;
      const t = fs.readFileSync(path.join(repo, f), "utf8");
      if (/noise_[0-9a-f]{64}@/.test(t)) hits.push(`${f}: bootnode key`);
      if (/--network[ =]testnet/.test(t)) hits.push(`${f}: --network testnet`);
    }
    expect(files.length).toBeGreaterThan(20);
    expect(hits).toEqual([]);
  });
});

// CORE-N5/N6 (0.5.3, r1007): the clean-machine cold sync of a pruned member on r1007 also proves
// the node is the build the cut pinned (its consensus fingerprint) and that it did not end wedged.
// Several harness runs per case: a longer limit than the file's 60 s per-case default.
describe("r1007 acceptance (CORE-N6)", { timeout: 240_000 }, () => {
  const FP = "0x" + "7f".repeat(16);
  const identity = (over = {}) => ({ consensusFingerprint: FP, chainId: "0x9d0c", genesisHash: GENESIS, ...over });

  it("a profile with memberPruneRetain gets the pruned chain store the app writes (CORE-N5)", async () => {
    const r = await run({ prof: profile({ memberPruneRetain: 10000 }) });
    expect(r.v.verdict, r.stderr).toBe("PASS");
    const storage = r.rec.config.match(/\[storage\]([^[]*)/s)[1];
    expect(storage).toMatch(/^pruning = true$/m);
    expect(storage).toMatch(/^keep_blocks = 10000$/m);
    // Without it, the template's full history.
    const full = await run();
    const s2 = full.rec.config.match(/\[storage\]([^[]*)/s)[1];
    expect(s2).toMatch(/^pruning = false$/m);
    expect(s2).toMatch(/^keep_blocks = 100000$/m);
  });

  it("a profile with nodeCheckpoint gets the [checkpoint] values the app writes (r1007 cut)", async () => {
    const r = await run({ prof: profile({ nodeCheckpoint: { interval: 50, committeeSize: 100, voteDepth: 3 } }) });
    expect(r.v.verdict, r.stderr).toBe("PASS");
    const cp = r.rec.config.match(/\[checkpoint\]([^[]*)/s)[1];
    expect(cp).toMatch(/^interval = 50$/m);
    expect(cp).toMatch(/^committee_size = 100$/m);
    expect(cp).toMatch(/^vote_depth = 3$/m);
    // Without it, the template's section, and no vote_depth line.
    const plain = (await run()).rec.config.match(/\[checkpoint\]([^[]*)/s)[1];
    expect(plain).not.toMatch(/vote_depth/);
    const bad = await run({ prof: profile({ nodeCheckpoint: { interval: 0, committeeSize: 100, voteDepth: 3 } }) });
    expect(bad.code).toBe(2);
    expect(bad.v.rules[0].detail).toMatch(/nodeCheckpoint/);
  });

  it("refuses a member retention below the 10,000-block undo window", async () => {
    const r = await run({ prof: profile({ memberPruneRetain: 9999 }) });
    expect(r.code).toBe(2);
    expect(r.v.rules[0]).toMatchObject({ rule: "profile", status: "FAIL" });
    expect(r.v.rules[0].detail).toMatch(/memberPruneRetain/);
  });

  it("--expect-fingerprint: the node must report exactly that consensus fingerprint", async () => {
    const ok = await run({ behaviour: { identity: identity() }, extra: ["--expect-fingerprint", FP] });
    expect(ok.v.verdict, ok.stderr).toBe("PASS");
    expect(status(ok.v, "fingerprint")).toBe("ok");
    const other = await run({ behaviour: { identity: identity({ consensusFingerprint: "0x" + "01".repeat(16) }) }, extra: ["--expect-fingerprint", FP] });
    expect(failed(other.v)).toEqual(["fingerprint"]);
    const none = await run({ extra: ["--expect-fingerprint", FP] });
    expect(failed(none.v)).toEqual(["fingerprint"]);
    expect(none.v.rules.find((x) => x.rule === "fingerprint").detail).toMatch(/not report/);
    // Not asked: skipped, never a pass.
    expect(status((await run()).v, "fingerprint")).toBe("skip");
  });

  it("a node that reports syncState wedged fails; a node without syncState skips the rule", async () => {
    const wedged = await run({ behaviour: { identity: identity({ syncState: { state: "wedged", reason: "dead branch", forkDepth: 40 } }) } });
    expect(failed(wedged.v)).toEqual(["not_wedged"]);
    const synced = await run({ behaviour: { identity: identity({ syncState: { state: "synced", reason: null, forkDepth: null } }) } });
    expect(synced.v.verdict, synced.stderr).toBe("PASS");
    expect(status(synced.v, "not_wedged")).toBe("ok");
    expect(status((await run()).v, "not_wedged")).toBe("skip");
  });
});

// core#611 item 6: a `[checkpoint]` header with a trailing comment is the same table, as it is for
// the app's renderer (network_profile.rs set_table_keys matches the header by prefix).
describe("section headers with a trailing comment (core#611)", () => {
  const call = (fn, text) =>
    py([
      "-I",
      "-c",
      `import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("cold_sync", sys.argv[1])
m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
try:
    print(json.dumps({"ok": m.${fn}(sys.argv[2], "checkpoint", "vote_depth", "3")}))
except m.Refused as e:
    print(json.dumps({"refused": str(e)}))`,
      script,
      text,
    ]);

  it("set_or_add_in_section finds [checkpoint] # comment and adds the key there", async () => {
    const r = await call("set_or_add_in_section", "[chain]\nchain_id = 40204\n\n[checkpoint] # compiled values\ninterval = 50\ncommittee_size = 100\n\n[rpc]\nport = 1\n");
    const out = JSON.parse(r.stdout);
    expect(out.ok, r.stderr + r.stdout).toBeDefined();
    expect(out.ok).toMatch(/\[checkpoint\] # compiled values\ninterval = 50\ncommittee_size = 100\nvote_depth = 3\n/);
  });

  it("set_in_section sets a key under a commented header, and still refuses a missing table", async () => {
    const ok = JSON.parse((await call("set_in_section", "[checkpoint]   # note\nvote_depth = 1\n")).stdout);
    expect(ok.ok).toBe("[checkpoint]   # note\nvote_depth = 3\n");
    const missing = JSON.parse((await call("set_in_section", "[chain]\nchain_id = 1\n")).stdout);
    expect(missing.refused).toMatch(/no \[checkpoint\] section/);
    // A longer table name is not this table.
    const other = JSON.parse((await call("set_in_section", "[checkpointing]\nvote_depth = 1\n")).stdout);
    expect(other.refused).toMatch(/no \[checkpoint\] section/);
  });
});
