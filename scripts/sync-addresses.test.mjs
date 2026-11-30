// @vitest-environment node
//
// HUP-S7.1 (federation F-4): scripts/sync-addresses.py, the generator of the app's embedded
// 40204 address book.
//
// 1. CapsuleRegistry and InferenceRouter are optional pins: emitted when the canonical book has
//    them, left out (not guessed) when it does not.
// 2. Fail closed: a missing required name, an entry that is not an address, a pin with no code on
//    the chain (with --rpc), a wrong chain id or genesis each stop the sync, and nothing is written.
// 3. The chain is a local JSON-RPC stand-in here; scripts/anvil-sync-addresses.sh runs the same
//    checks against an anvil fork after a real DeployHupRegistries deploy.
import { describe, expect, it, beforeAll, afterAll, beforeEach, afterEach } from "vitest";
import { execFile } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const script = path.join(here, "sync-addresses.py");
const GENESIS = "0x" + "9e".repeat(32);

const addr = (b) => "0x" + b.repeat(20);
const REQUIRED = {
  CitrateMemberSBT: addr("01"),
  MembershipStakeVault: addr("02"),
  ValidatorRegistry: addr("03"),
  CitrateWalletFactory: addr("04"),
  CitratePaymaster: addr("06"),
  IPFSIncentivesV3: addr("07"),
  ModelRegistry: addr("08"),
  SkillRegistry: addr("09"),
  ContributionAccounting: addr("0a"),
};
const HUP = {
  AgentSBT: addr("a1"),
  OrganizationSBT: addr("a2"),
  AnchorRegistry: addr("a3"),
  BenchmarkRegistry: addr("a4"),
  CapsuleRegistry: addr("a5"),
  InferenceRouter: addr("a6"),
};

function book(contracts = { ...REQUIRED, ...HUP }) {
  return { chainId: 40204, contracts, aaStack: {} };
}

function run(args) {
  return new Promise((resolve) => {
    execFile("python3", [script, ...args], (err, stdout, stderr) => {
      resolve({ code: err ? (typeof err.code === "number" ? err.code : 1) : 0, stdout, stderr });
    });
  });
}

// A JSON-RPC stand-in for the chain: chain id, block 0 and code per address.
const chain = { id: 40204, genesis: GENESIS, noCode: new Set() };
let server;
let rpcUrl;

beforeAll(async () => {
  server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      const { id, method, params } = JSON.parse(body);
      let result = null;
      if (method === "eth_chainId") result = "0x" + chain.id.toString(16);
      else if (method === "eth_getBlockByNumber") result = { hash: chain.genesis };
      else if (method === "eth_getCode") result = chain.noCode.has(params[0].toLowerCase()) ? "0x" : "0x6080";
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ jsonrpc: "2.0", id, result }));
    });
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  rpcUrl = `http://127.0.0.1:${server.address().port}`;
});

afterAll(() => new Promise((r) => server.close(r)));

let dir;
let bookPath;
let outPath;
beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "sync-addresses-"));
  bookPath = path.join(dir, "40204.json");
  outPath = path.join(dir, "app-40204.json");
  chain.id = 40204;
  chain.genesis = GENESIS;
  chain.noCode = new Set();
});
afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

const writeBook = (b) => fs.writeFileSync(bookPath, JSON.stringify(b, null, 2));
const sync = (...extra) => run(["--book", bookPath, "--genesis", GENESIS, "--out", outPath, ...extra]);

describe("optional HUP pins", () => {
  it("emits CapsuleRegistry and InferenceRouter when the book has them", async () => {
    writeBook(book());
    const r = await sync("--rpc", rpcUrl, "--with-inference-router");
    expect(r.code).toBe(0);
    const out = JSON.parse(fs.readFileSync(outPath, "utf8"));
    expect(out.chainId).toBe(40204);
    expect(out.genesisHash).toBe(GENESIS);
    for (const [name, a] of Object.entries({ ...REQUIRED, ...HUP })) expect(out.addresses[name]).toBe(a);
    expect(r.stdout).toContain("CapsuleRegistry, InferenceRouter");
  });

  it("withholds InferenceRouter unless --with-inference-router (the route stays off)", async () => {
    writeBook(book());
    const r = await sync("--rpc", rpcUrl);
    expect(r.code).toBe(0);
    const out = JSON.parse(fs.readFileSync(outPath, "utf8"));
    expect(out.addresses).not.toHaveProperty("InferenceRouter");
    expect(out.addresses.CapsuleRegistry).toBe(HUP.CapsuleRegistry);
    expect(r.stdout).toContain("withheld InferenceRouter");
  });

  it("leaves an absent optional pin out instead of guessing", async () => {
    const { CapsuleRegistry: _c, InferenceRouter: _i, ...rest } = { ...REQUIRED, ...HUP };
    writeBook(book(rest));
    const r = await sync("--rpc", rpcUrl);
    expect(r.code).toBe(0);
    const out = JSON.parse(fs.readFileSync(outPath, "utf8"));
    expect(out.addresses).not.toHaveProperty("CapsuleRegistry");
    expect(out.addresses).not.toHaveProperty("InferenceRouter");
  });

  it("--check verifies without writing", async () => {
    writeBook(book());
    const r = await sync("--check", "--rpc", rpcUrl);
    expect(r.code).toBe(0);
    expect(fs.existsSync(outPath)).toBe(false);
  });
});

// Owner decision D-9 (2026-10-26): the LiquidStakingPool is retired at the r1006 reroll and is not
// in the genesis contract set. The app neither requires nor pins it.
describe("retired LiquidStakingPool", () => {
  it("a book without the pool syncs", async () => {
    writeBook(book());
    const r = await sync("--rpc", rpcUrl);
    expect(r.code).toBe(0);
    const out = JSON.parse(fs.readFileSync(outPath, "utf8"));
    expect(out.addresses).not.toHaveProperty("LiquidStakingPool");
  });

  it("a book that still lists the pool syncs without pinning it", async () => {
    writeBook(book({ ...REQUIRED, ...HUP, LiquidStakingPool: addr("05") }));
    const r = await sync("--rpc", rpcUrl);
    expect(r.code).toBe(0);
    const out = JSON.parse(fs.readFileSync(outPath, "utf8"));
    expect(out.addresses).not.toHaveProperty("LiquidStakingPool");
  });
});

describe("fails closed", () => {
  const refused = async (args, pattern) => {
    const r = await sync(...args);
    expect(r.code).toBe(1);
    expect(r.stderr).toMatch(pattern);
    expect(fs.existsSync(outPath)).toBe(false);
  };

  it("on a pin with no code on the chain (--check too)", async () => {
    writeBook(book());
    chain.noCode = new Set([HUP.InferenceRouter]);
    await refused(["--rpc", rpcUrl], /no code on the live chain at: InferenceRouter/);
    await refused(["--check", "--rpc", rpcUrl], /InferenceRouter/);
    chain.noCode = new Set([HUP.CapsuleRegistry]);
    await refused(["--check", "--rpc", rpcUrl], /CapsuleRegistry/);
  });

  it("on an optional entry that is not an address", async () => {
    writeBook(book({ ...REQUIRED, ...HUP, InferenceRouter: "0x1234" }));
    await refused(["--check"], /not an address .*contracts\.InferenceRouter/);
    writeBook(book({ ...REQUIRED, ...HUP, CapsuleRegistry: null }));
    await refused([], /contracts\.CapsuleRegistry/);
  });

  it("on a missing required name", async () => {
    const { SkillRegistry: _s, ...rest } = { ...REQUIRED, ...HUP };
    writeBook(book(rest));
    await refused(["--check"], /SkillRegistry is missing/);
  });

  it("on two names sharing an address", async () => {
    writeBook(book({ ...REQUIRED, ...HUP, InferenceRouter: HUP.CapsuleRegistry }));
    await refused(["--check"], /share address/);
  });

  it("on a --genesis or an address with a trailing newline (full-string match)", async () => {
    writeBook(book());
    const r = await run(["--book", bookPath, "--genesis", GENESIS + "\n", "--out", outPath]);
    expect(r.code).toBe(1);
    expect(r.stderr).toMatch(/--genesis must be 0x \+ 64 hex/);
    expect(fs.existsSync(outPath)).toBe(false);
    writeBook(book({ ...REQUIRED, ...HUP, InferenceRouter: HUP.InferenceRouter + "\n" }));
    await refused(["--check"], /not an address .*contracts\.InferenceRouter/);
    writeBook(book({ ...REQUIRED, ...HUP, SkillRegistry: REQUIRED.SkillRegistry + "\n" }));
    await refused([], /not an address .*contracts\.SkillRegistry/);
  });

  it("on the wrong chain or genesis", async () => {
    writeBook(book());
    chain.id = 1;
    await refused(["--rpc", rpcUrl], /not 40204/);
    chain.id = 40204;
    chain.genesis = "0x" + "01".repeat(32);
    await refused(["--rpc", rpcUrl], /genesis/);
  });
});

// #653 (0.5.4): group rounds need PatronageLedger, FederatedRoundLedger and LoRAFactory. All three
// are deployed on r1007 and recorded in chain main's root book; the app's book must carry them.
describe("group-round pins (#653)", () => {
  const ROUND = {
    PatronageLedger: addr("b1"),
    FederatedRoundLedger: addr("b2"),
    LoRAFactory: addr("b3"),
  };

  it("emits PatronageLedger, FederatedRoundLedger and LoRAFactory when the book has them", async () => {
    writeBook(book({ ...REQUIRED, ...ROUND }));
    const r = await sync("--rpc", rpcUrl);
    expect(r.code).toBe(0);
    const out = JSON.parse(fs.readFileSync(outPath, "utf8"));
    for (const [name, a] of Object.entries(ROUND)) expect(out.addresses[name]).toBe(a);
  });

  it("fails closed when a group-round pin has no code on the chain", async () => {
    writeBook(book({ ...REQUIRED, ...ROUND }));
    chain.noCode.add(ROUND.FederatedRoundLedger);
    const r = await sync("--rpc", rpcUrl);
    expect(r.code).not.toBe(0);
    expect(r.stderr).toContain("FederatedRoundLedger");
    expect(fs.existsSync(outPath)).toBe(false);
  });

  // The shipped book, against the canonical book it was generated from (40204.canonical.json is a
  // byte-for-byte copy of citrate-chain main's contracts/addresses/40204.json).
  const shipped = JSON.parse(fs.readFileSync(path.join(here, "../src-tauri/addresses/40204.json"), "utf8"));
  const canonicalPath = path.join(here, "../src-tauri/addresses/40204.canonical.json");
  const canonical = JSON.parse(fs.readFileSync(canonicalPath, "utf8"));
  // r1007 (genesis 0xcf686345…), chain main's root book.
  const R1007 = {
    PatronageLedger: "0x41f68b9e710585b064459a0ec706148fbf503659",
    FederatedRoundLedger: "0x25fc02fbfad9589d0dde84f858d0962bfa0253c5",
    LoRAFactory: "0x62e9aabec26288e60db2503f518eacf9cdcc8890",
  };

  it("the shipped book carries all three at the chain-main (r1007) addresses", () => {
    expect(shipped.genesisHash).toBe("0xcf68634502b4fca1e977ac8dd35aa006bb40c04208d5cd55f1c2b508bba96631");
    for (const [name, a] of Object.entries(R1007)) {
      expect(canonical.contracts[name].toLowerCase()).toBe(a);
      expect((shipped.addresses[name] ?? "").toLowerCase()).toBe(a);
    }
  });

  it("the shipped book is exactly what the sync generates from its canonical copy", async () => {
    const r = await run(["--book", canonicalPath, "--genesis", shipped.genesisHash, "--out", outPath]);
    expect(r.code).toBe(0);
    expect(fs.readFileSync(outPath, "utf8")).toBe(
      fs.readFileSync(path.join(here, "../src-tauri/addresses/40204.json"), "utf8"),
    );
  });
});

// TOK1B C1-3 / X7: the v2 validator registry is an optional pin. Only the TOK1B block-0 book (X22)
// carries it; the app's consensus key-binding read says "not available on this network" without it.
describe("TOK1B ValidatorRegistryV2 pin", () => {
  it("emits ValidatorRegistryV2 when the book has it, next to the v1 registry", async () => {
    writeBook(book({ ...REQUIRED, ValidatorRegistryV2: addr("c3") }));
    const r = await sync("--rpc", rpcUrl);
    expect(r.code, r.stderr).toBe(0);
    const out = JSON.parse(fs.readFileSync(outPath, "utf8"));
    expect(out.addresses.ValidatorRegistryV2).toBe(addr("c3"));
    expect(out.addresses.ValidatorRegistry).toBe(REQUIRED.ValidatorRegistry);
  });

  it("leaves it out when the book has none (every book before TOK1B)", async () => {
    writeBook(book({ ...REQUIRED }));
    const r = await sync("--rpc", rpcUrl);
    expect(r.code, r.stderr).toBe(0);
    expect(JSON.parse(fs.readFileSync(outPath, "utf8")).addresses).not.toHaveProperty("ValidatorRegistryV2");
  });

  it("refuses a malformed or codeless ValidatorRegistryV2, writing nothing", async () => {
    writeBook(book({ ...REQUIRED, ValidatorRegistryV2: "0x1234" }));
    let r = await sync("--rpc", rpcUrl);
    expect(r.code).not.toBe(0);
    expect(r.stderr).toContain("ValidatorRegistryV2");
    writeBook(book({ ...REQUIRED, ValidatorRegistryV2: addr("c3") }));
    chain.noCode.add(addr("c3"));
    r = await sync("--rpc", rpcUrl);
    expect(r.code).not.toBe(0);
    expect(r.stderr).toContain("ValidatorRegistryV2");
    expect(fs.existsSync(outPath)).toBe(false);
  });
});
