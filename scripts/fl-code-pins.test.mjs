// @vitest-environment node
//
// TOK1B X12 (FL coordinator re-pin) + G-SEC PAY-11: at the reroll, a network profile's `flCodePins`
// (each FL contract's address and keccak256 of its runtime code) are filled from the new network's
// canonical root book and the LIVE chain, by scripts/fl-code-pins.py, never by hand. The r1007 pins
// were typed in from the provenance file; for the TOK1B genesis the FL ledger, market and registry
// pins (and so where the FL coordinator and the app read rounds) move to the TOK1B block-0
// addresses.
//
// Fail closed, nothing written unless every check passes: the profile's chain id and block 0 must
// be set and the RPC must serve exactly them; a book entry that is not an address refuses; every
// pinned address must have code, whose keccak256 is the pin; a contract absent from the book stays
// unpinned with a reason (never a guess, never carried over); an already-set pin is replaced only
// with --replace; payoutsOpen is never touched.
//
// The chain is a local JSON-RPC stand-in; profiles are a temp copy. Test-only values throughout.
import { describe, expect, it, beforeAll, afterAll, beforeEach, afterEach } from "vitest";
import { execFile } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const script = path.join(here, "fl-code-pins.py");
const NAMES = ["WorkMarket", "FLRoundVerifier", "FederatedRoundLedger", "DatasetRegistry", "PatronageLedger", "LoRAFactory"];
const GENESIS = "0x" + "a7".repeat(32);
const addr = (b) => "0x" + b.repeat(20);
// Runtime code per address on the stand-in chain, and its keccak256 (computed independently below).
const CODE = { [addr("d1")]: "0x6080604052", [addr("d2")]: "0x60016002", [addr("d3")]: "0x" };
// keccak256 vectors: "" and the two codes above (Keccak-256, the Ethereum hash, not SHA3-256).
const KECCAK_EMPTY = "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470";

function profiles(over = {}) {
  const pins = Object.fromEntries(NAMES.map((n) => [n, { address: null, codeHash: null, pending: `${n}: test reason` }]));
  return {
    active: "r1007",
    nodeGenesisProfiles: {},
    profiles: {
      "genesis-2026-12": { label: "test", chainId: 40204, genesisHash: GENESIS, payoutsOpen: false, flCodePins: pins, pending: {}, ...over },
    },
  };
}

function run(args) {
  return new Promise((resolve) => {
    execFile("python3", ["-I", script, ...args], (err, stdout, stderr) => {
      resolve({ code: err ? (typeof err.code === "number" ? err.code : 1) : 0, stdout, stderr });
    });
  });
}

const chain = { id: 40204, genesis: GENESIS, code: CODE };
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
      else if (method === "eth_getBlockByNumber") result = { number: "0x0", hash: chain.genesis };
      else if (method === "eth_getCode") result = chain.code[params[0].toLowerCase()] ?? "0x";
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ jsonrpc: "2.0", id, result }));
    });
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  rpcUrl = `http://127.0.0.1:${server.address().port}`;
});
afterAll(() => new Promise((r) => server.close(r)));

let dir;
let profilesPath;
let bookPath;
beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "fl-code-pins-"));
  profilesPath = path.join(dir, "profiles.json");
  bookPath = path.join(dir, "40204.canonical.json");
  chain.id = 40204;
  chain.genesis = GENESIS;
  chain.code = { ...CODE };
});
afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

const write = (p, v) => fs.writeFileSync(p, JSON.stringify(v, null, 2) + "\n");
const read = (p) => JSON.parse(fs.readFileSync(p, "utf8"));
const fill = (...extra) => run(["fill", "genesis-2026-12", "--book", bookPath, "--rpc", rpcUrl, "--profiles", profilesPath, ...extra]);
// The X22 shape: only the contracts the block-0 book carries (absent means absent).
const tok1bBook = (contracts) => ({ chainId: 40204, chainName: "Citrate Network", contracts, genesis: {} });

describe("keccak256 (the hash the pins are)", () => {
  it("matches the Keccak-256 vectors, not SHA3-256", async () => {
    const r = await run(["keccak", "0x", "0x616263"]);
    expect(r.code, r.stderr).toBe(0);
    expect(r.stdout.trim().split("\n")).toEqual([
      KECCAK_EMPTY,
      "0x4e03657aea45a94fc7d47ba826c8d667c0d1e6e33a64a036ec44f58fa12d6c45",
    ]);
    // A 200-byte input crosses the 136-byte rate (two absorb blocks).
    const long = await run(["keccak", "0x" + "61".repeat(200)]);
    expect(long.stdout.trim()).toMatch(/^0x[0-9a-f]{64}$/);
    expect(long.stdout.trim()).not.toBe(KECCAK_EMPTY);
  });
});

describe("fill flCodePins from the root book and the live chain", () => {
  it("pins each FL contract the book carries (address lowercased, keccak256 of its live code); absent ones stay unpinned with a reason", async () => {
    write(profilesPath, profiles());
    write(bookPath, tok1bBook({ WorkMarket: "0x" + "D1".repeat(20), FLRoundVerifier: addr("d2"), ModelRegistry: addr("e1") }));
    const r = await fill();
    expect(r.code, r.stderr).toBe(0);
    const pins = read(profilesPath).profiles["genesis-2026-12"].flCodePins;
    expect(pins.WorkMarket).toEqual({ address: addr("d1"), codeHash: expect.stringMatching(/^0x[0-9a-f]{64}$/) });
    expect(pins.FLRoundVerifier.address).toBe(addr("d2"));
    expect(pins.WorkMarket.codeHash).not.toBe(pins.FLRoundVerifier.codeHash);
    const k = await run(["keccak", CODE[addr("d1")]]);
    expect(pins.WorkMarket.codeHash).toBe(k.stdout.trim());
    for (const n of ["FederatedRoundLedger", "DatasetRegistry", "PatronageLedger", "LoRAFactory"]) {
      expect(pins[n].address, n).toBeNull();
      expect(pins[n].codeHash, n).toBeNull();
      expect(pins[n].pending, n).toMatch(/not in the genesis-2026-12 root book/);
    }
    expect(read(profilesPath).profiles["genesis-2026-12"].payoutsOpen).toBe(false);
    expect(r.stdout).toMatch(/pinned 2: WorkMarket, FLRoundVerifier/);
  });

  it("--check verifies without writing", async () => {
    write(profilesPath, profiles());
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    const before = fs.readFileSync(profilesPath, "utf8");
    const r = await fill("--check");
    expect(r.code, r.stderr).toBe(0);
    expect(fs.readFileSync(profilesPath, "utf8")).toBe(before);
  });

  const refusals = [
    ["a profile without a chain id", () => write(profilesPath, profiles({ chainId: null })), /chainId/],
    ["a profile without a block 0", () => write(profilesPath, profiles({ genesisHash: null })), /genesisHash/],
    ["an RPC on another chain", () => (chain.id = 40205), /chain 40205/],
    ["an RPC with another block 0", () => (chain.genesis = "0x" + "b8".repeat(32)), /block 0/],
    ["a book for another chain", () => write(bookPath, { ...tok1bBook({ WorkMarket: addr("d1") }), chainId: 1 }), /book chainId 1/],
    ["a book entry that is not an address", () => write(bookPath, tok1bBook({ WorkMarket: "0x1234" })), /WorkMarket/],
    ["a pinned address with no code", () => write(bookPath, tok1bBook({ WorkMarket: addr("d3") })), /no code.*WorkMarket/],
    ["two FL contracts at one address", () => write(bookPath, tok1bBook({ WorkMarket: addr("d1"), DatasetRegistry: addr("d1") })), /share/],
    ["an unknown profile", () => write(profilesPath, { ...profiles(), profiles: {} }), /genesis-2026-12/],
  ];
  for (const [what, arrange, msg] of refusals) {
    it(`refuses ${what}, writing nothing`, async () => {
      write(profilesPath, profiles());
      write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
      arrange();
      const before = fs.readFileSync(profilesPath, "utf8");
      const r = await fill();
      expect(r.code).not.toBe(0);
      expect(r.stderr).toMatch(msg);
      expect(fs.readFileSync(profilesPath, "utf8")).toBe(before);
    });
  }

  it("replaces an already-set pin only with --replace", async () => {
    const p = profiles();
    p.profiles["genesis-2026-12"].flCodePins.WorkMarket = { address: addr("d2"), codeHash: "0x" + "11".repeat(32) };
    write(profilesPath, p);
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    let r = await fill();
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/already pinned.*--replace/);
    r = await fill("--replace");
    expect(r.code, r.stderr).toBe(0);
    expect(read(profilesPath).profiles["genesis-2026-12"].flCodePins.WorkMarket.address).toBe(addr("d1"));
  });

  it("never silently unpins: a set pin whose contract is not in the book needs --replace", async () => {
    const p = profiles();
    p.profiles["genesis-2026-12"].flCodePins.LoRAFactory = { address: addr("d2"), codeHash: "0x" + "11".repeat(32) };
    write(profilesPath, p);
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    const before = fs.readFileSync(profilesPath, "utf8");
    let r = await fill();
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/LoRAFactory is pinned.*not in the book.*--replace/);
    expect(fs.readFileSync(profilesPath, "utf8")).toBe(before);
    r = await fill("--replace");
    expect(r.code, r.stderr).toBe(0);
    expect(read(profilesPath).profiles["genesis-2026-12"].flCodePins.LoRAFactory.address).toBeNull();
  });

  it("refuses an RPC whose chain id is not hex, writing nothing", async () => {
    write(profilesPath, profiles());
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    chain.id = NaN;
    const r = await fill();
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/eth_chainId/);
  });

  it("creates flCodePins on a profile that has none yet (the genesis-2026-12 shape the network cut leaves)", async () => {
    const p = profiles();
    delete p.profiles["genesis-2026-12"].flCodePins;
    write(profilesPath, p);
    write(bookPath, tok1bBook({ WorkMarket: addr("d1"), FederatedRoundLedger: addr("d2") }));
    const r = await fill();
    expect(r.code, r.stderr).toBe(0);
    const pins = read(profilesPath).profiles["genesis-2026-12"].flCodePins;
    expect(Object.keys(pins)).toEqual(NAMES);
    expect(pins.WorkMarket.address).toBe(addr("d1"));
    expect(pins.FederatedRoundLedger.address).toBe(addr("d2"));
    expect(pins.LoRAFactory).toEqual({ address: null, codeHash: null, pending: expect.stringMatching(/not in the genesis-2026-12 root book/) });
  });

  it("refuses an flCodePins that names other contracts, writing nothing", async () => {
    const p = profiles();
    delete p.profiles["genesis-2026-12"].flCodePins.LoRAFactory;
    write(profilesPath, p);
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    const before = fs.readFileSync(profilesPath, "utf8");
    const r = await fill();
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/flCodePins must name exactly/);
    expect(fs.readFileSync(profilesPath, "utf8")).toBe(before);
  });

  it("refuses one FL name at two different addresses across book sections; one address repeated is fine", async () => {
    write(profilesPath, profiles());
    write(bookPath, { ...tok1bBook({ WorkMarket: addr("d1") }), planned: { WorkMarket: addr("d2") } });
    const before = fs.readFileSync(profilesPath, "utf8");
    let r = await fill();
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/WorkMarket.*contracts.*planned/);
    expect(fs.readFileSync(profilesPath, "utf8")).toBe(before);
    write(bookPath, { ...tok1bBook({ WorkMarket: addr("d1") }), planned: { WorkMarket: "0x" + "D1".repeat(20) } });
    r = await fill();
    expect(r.code, r.stderr).toBe(0);
    expect(read(profilesPath).profiles["genesis-2026-12"].flCodePins.WorkMarket.address).toBe(addr("d1"));
  });

  it("never prints the RPC URL or a raw, unbounded server error (a URL can carry a credential)", async () => {
    write(profilesPath, profiles());
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    // An unreachable RPC whose URL carries a test-only path secret.
    const dead = "http://127.0.0.1:1/k-test-secret-path";
    let r = await run(["fill", "genesis-2026-12", "--book", bookPath, "--rpc", dead, "--profiles", profilesPath]);
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/eth_chainId/);
    expect(r.stderr).not.toMatch(/k-test-secret-path/);
    // A server that answers with a long error full of control bytes.
    const noisy = http.createServer((req, res) => {
      req.resume();
      req.on("end", () => {
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({ jsonrpc: "2.0", id: 1, error: { code: -32000, message: "\u001b[31m" + "x".repeat(5000) } }));
      });
    });
    await new Promise((ok) => noisy.listen(0, "127.0.0.1", ok));
    try {
      const url = `http://127.0.0.1:${noisy.address().port}/k-test-secret-path`;
      r = await run(["fill", "genesis-2026-12", "--book", bookPath, "--rpc", url, "--profiles", profilesPath]);
    } finally {
      await new Promise((ok) => noisy.close(ok));
    }
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/eth_chainId/);
    expect(r.stderr).not.toMatch(/k-test-secret-path/);
    expect(r.stderr).not.toMatch(/\u001b/);
    expect(r.stderr.length).toBeLessThan(600);
  });

  // REVIEWER-D (review 6293872947): userinfo with no port made http.client print the password
  // ("nonnumeric port: 'PASS@host'"). Any URL with a user or password refuses before it is parsed
  // further or asked anything, and the refusal never echoes the URL.
  const userinfo = [
    ["user and password, no port", "https://user:k-test-PASS@rpc.example.invalid/"],
    ["user and password with a port", "https://user:k-test-PASS@rpc.example.invalid:8545/"],
    ["a loopback URL with a password", "http://user:k-test-PASS@127.0.0.1:1/"],
    ["a user only", "https://k-test-PASS@rpc.example.invalid/"],
    ["an empty user and a password", "https://:k-test-PASS@rpc.example.invalid/"],
    ["a malformed host", "https://[k-test-PASS/"],
  ];
  for (const [what, url] of userinfo) {
    it(`refuses an --rpc URL with ${what}, never printing it`, async () => {
      write(profilesPath, profiles());
      write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
      const before = fs.readFileSync(profilesPath, "utf8");
      const r = await run(["fill", "genesis-2026-12", "--book", bookPath, "--rpc", url, "--profiles", profilesPath]);
      expect(r.code).not.toBe(0);
      expect(r.stderr).toMatch(/--rpc/);
      expect(r.stderr + r.stdout).not.toMatch(/k-test-PASS/);
      expect(fs.readFileSync(profilesPath, "utf8")).toBe(before);
    });
  }

  it("refuses a book whose genesisHash is not the live block 0 (the r1007 book is also chain 40204)", async () => {
    write(profilesPath, profiles());
    write(bookPath, { ...tok1bBook({ WorkMarket: addr("d1") }), genesisHash: "0x" + "c3".repeat(32) });
    const before = fs.readFileSync(profilesPath, "utf8");
    let r = await fill();
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/book genesisHash/);
    expect(fs.readFileSync(profilesPath, "utf8")).toBe(before);
    write(bookPath, { ...tok1bBook({ WorkMarket: addr("d1") }), genesisHash: "0xnot-a-hash" });
    r = await fill();
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/book genesisHash/);
    write(bookPath, { ...tok1bBook({ WorkMarket: addr("d1") }), genesisHash: GENESIS.toUpperCase().replace("0X", "0x") });
    r = await fill();
    expect(r.code, r.stderr).toBe(0);
  });

  it("refuses a plain-http RPC that is not loopback, before asking it anything", async () => {
    write(profilesPath, profiles());
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    const r = await run(["fill", "genesis-2026-12", "--book", bookPath, "--rpc", "http://rpc.example.invalid", "--profiles", profilesPath]);
    expect(r.code).not.toBe(0);
    expect(r.stderr).toMatch(/--rpc must be https/);
  });

  it("fills the repo's genesis-2026-12 profile as the network cut leaves it, and network-profile.py check accepts the pins", async () => {
    const real = read(path.join(repo, "src-tauri/network/profiles.json"));
    const p = real.profiles["genesis-2026-12"];
    // Test-only stand-ins for the chain id and genesis the network cut writes before the pins (it
    // also drops their pending reasons). The shipped profile carries the pins this command wrote on
    // reroll day (go-day F2), so they are taken out to start from the state the cut leaves.
    Object.assign(p, { chainId: p.chainId ?? 40204, genesisHash: p.genesisHash ?? GENESIS });
    delete p.flCodePins;
    chain.genesis = p.genesisHash;
    if (p.pending) {
      delete p.pending.chainId;
      delete p.pending.genesisHash;
    }
    write(profilesPath, real);
    write(bookPath, tok1bBook({ WorkMarket: addr("d1"), FederatedRoundLedger: addr("d2") }));
    const r = await fill();
    expect(r.code, r.stderr).toBe(0);
    const c = await new Promise((resolve) => {
      execFile("python3", ["-I", path.join(here, "network-profile.py"), "check", "--profiles", profilesPath], (err, stdout, stderr) => {
        resolve({ code: err ? 1 : 0, out: stdout + stderr });
      });
    });
    expect(c.code, c.out).toBe(0);
    expect(c.out).toMatch(/network-profile check: OK/);
    expect(read(profilesPath).profiles["genesis-2026-12"].flCodePins.FederatedRoundLedger.address).toBe(addr("d2"));
  });

  it("writes the file in the repo's format (indent 2, trailing newline) and changes only flCodePins", async () => {
    const real = read(path.join(repo, "src-tauri/network/profiles.json"));
    const p = real.profiles["genesis-2026-12"];
    // Test-only stand-ins for the values the reroll sets before the pins.
    Object.assign(p, { chainId: p.chainId ?? 40204, genesisHash: GENESIS });
    p.flCodePins = profiles().profiles["genesis-2026-12"].flCodePins;
    write(profilesPath, real);
    write(bookPath, tok1bBook({ WorkMarket: addr("d1") }));
    const r = await fill();
    expect(r.code, r.stderr).toBe(0);
    const after = read(profilesPath);
    const { flCodePins: a, ...restAfter } = after.profiles["genesis-2026-12"];
    const { flCodePins: b, ...restBefore } = real.profiles["genesis-2026-12"];
    expect(restAfter).toEqual(restBefore);
    expect(after.profiles.r1007).toEqual(real.profiles.r1007);
    expect(fs.readFileSync(profilesPath, "utf8")).toBe(JSON.stringify(after, null, 2) + "\n");
  });
});
