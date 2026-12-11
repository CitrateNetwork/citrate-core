// @vitest-environment node
//
// CUTOVER B-10 (go-day runbook F2 step d): the TOK1B soak profile's sections that no tool wrote
// before: `pqAccounts` (network_profile.rs PqAccounts, read by aa_client AaStack::from_profile),
// `starkMembership` (network_profile.rs StarkMembership on the network-cut branch L0-WP09r, read by
// membership_stark::gate) and `flCoordinator` with its pinned ML-DSA-65 catalogue key
// (`operatorMldsaPub`, L0-WP02k), plus `payoutsOpen`. `scripts/network-profile.py sections` writes
// them from the FINAL root book (citrate-chain contracts/addresses/40204.json, the X22 shape), the
// FL host's `citrate-training-coordinator pq-keygen` output and the service URLs, and `check` knows
// the two new sections (it refused them as unknown keys before).
//
// 1. The written sections come from the book, byte for byte, and every other byte of the file is
//    kept; the ML-DSA key is taken only when its keccak matches the one pq-keygen printed.
// 2. Every bad input is refused and the file is left byte-identical (fail closed).
// 3. With --rpc the live chain must agree: chain id, block 0, code at every address, MemberSBTv2 in
//    STARK mode with this registry and scope, the paymaster's and the account's EntryPoint, the
//    factory's implementation, and an operator address with no code (an EIP-191 key, not an account).
//
// Everything runs on copies in a fresh temp dir; the RPC is a local stub on 127.0.0.1.
import { describe, expect, it, beforeEach, afterEach } from "vitest";
import { execFile } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { keccak256, toFunctionSelector } from "viem";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const script = path.join(here, "network-profile.py");
const check = path.join(here, "check-network-profile.sh");
const shippedProfiles = path.join(repo, "src-tauri", "network", "profiles.json");
const golden = JSON.parse(fs.readFileSync(path.join(repo, "fixtures", "fl", "fl-catalogue-hybrid-golden.json"), "utf8"));

const PID = "genesis-2026-12";
const GENESIS = "0x" + "6b".repeat(32);
const addr = (b) => "0x" + b.repeat(20);
const A = {
  EntryPoint: addr("e1"),
  PQAccountFactory: addr("f1"),
  PQAccount: addr("a1"),
  Paymaster: addr("b1"),
  MemberSBTv2: addr("c1"),
  AttestorRegistry: addr("d1"),
};
// The X22 book shape of the TOK1B rehearsal 2 book (no aaStack; one `Paymaster`).
const tok1bBook = (over = {}) => ({
  chainId: 40204,
  chainName: "Citrate Network",
  deployer: "0x00000000000000000000000000000000000ce2e0",
  regenerator: "contracts/script/DeployTok1bGenesis.s.sol",
  contracts: { ...A, WorkMarket: addr("71"), FederatedRoundLedger: addr("72") },
  genesis: { ArachnidDeterministicDeployer: addr("4e") },
  ...over,
});
const PUB = golden.operatorMldsaPub.toLowerCase();
const OPERATOR = golden.operatorAddress.toLowerCase();
const keygenText = (pub = PUB, k = keccak256(pub)) => `OPERATOR_MLDSA_PUB=${pub}\nOPERATOR_MLDSA_PUB_KECCAK=${k}\n`;
const STARK = {
  verifierPrecompile: "0x0000000000000000000000000000000000000131",
  airId: 2,
  paramSet: "KB8-K384-SHA3_384-R8-Q140-QP20-BP10-A2-IB",
  mintContract: A.MemberSBTv2,
  attestorRegistry: A.AttestorRegistry,
  credScope: 1,
  registryFromBlock: 0,
};
const PQ = {
  entryPoint: A.EntryPoint,
  factory: A.PQAccountFactory,
  implementation: A.PQAccount,
  paymaster: A.Paymaster,
  bundlerUrl: "https://bundler.citrate.ai/rpc",
  sponsorUrl: "https://bundler.citrate.ai/paymaster",
};
const FL = { url: "https://fl.citrate.ai", operator: "Citrate Inc.", operatorAddress: OPERATOR, operatorMldsaPub: PUB };

let dir, profiles, bookPath, keygenPath;
const env = () => ({ PATH: process.env.PATH, HOME: dir, LANG: "C.UTF-8" });
function run(file, args) {
  return new Promise((resolve) => {
    const cmd = file.endsWith(".py") ? ["python3", ["-I", file, ...args]] : ["bash", [file, ...args]];
    execFile(cmd[0], cmd[1], { env: env(), encoding: "utf8" }, (e, out, err) =>
      resolve({ code: e ? e.code : 0, out, err }));
  });
}
const write = (name, v) => {
  const p = path.join(dir, name);
  fs.writeFileSync(p, typeof v === "string" ? v : JSON.stringify(v, null, 2) + "\n");
  return p;
};
const read = () => JSON.parse(fs.readFileSync(profiles, "utf8"));
const args = (over = {}) => {
  const o = {
    book: bookPath, keygen: keygenPath, operator: "Citrate Inc.", address: OPERATOR, fl: "https://fl.citrate.ai",
    bundler: PQ.bundlerUrl, sponsor: PQ.sponsorUrl, extra: [], ...over,
  };
  return ["sections", PID, "--book", o.book, "--bundler-url", o.bundler, "--sponsor-url", o.sponsor,
    "--fl-url", o.fl, "--fl-operator", o.operator, "--fl-operator-address", o.address, "--fl-keygen", o.keygen,
    ...o.extra, "--profiles", profiles];
};
// The profile after scripts/network-cut.py fill and before `sections`: chain id set (network-cut
// writes the genesis first). The shipped genesis-2026-12 already carries the sections this command
// wrote on reroll day (go-day F2), so they are taken out here to start from the post-cut state.
function postCutProfiles() {
  const d = JSON.parse(fs.readFileSync(shippedProfiles, "utf8"));
  const p = d.profiles[PID];
  p.chainId = 40204;
  delete (p.pending || {}).chainId;
  for (const k of ["pqAccounts", "starkMembership", "flCoordinator", "payoutsOpen"]) delete p[k];
  return d;
}
const SLOW = { timeout: 30_000 };

beforeEach(() => {
  dir = fs.mkdtempSync("/tmp/cutover-sections-");
  profiles = write("profiles.json", postCutProfiles());
  bookPath = write("40204.json", tok1bBook());
  keygenPath = write("pq-keygen.out", keygenText());
});
afterEach(() => {
  if (dir && dir.startsWith("/tmp/cutover-sections-")) fs.rmSync(dir, { recursive: true, force: true });
});

describe("network-profile.py sections (B-10)", () => {
  it("writes pqAccounts, starkMembership and flCoordinator from the book and pq-keygen, and keeps every other byte", SLOW, async () => {
    const before = read();
    const r = await run(script, args());
    expect(r.err).toBe("");
    expect(r.code).toBe(0);
    const after = read();
    expect(after.profiles[PID].pqAccounts).toEqual(PQ);
    expect(after.profiles[PID].starkMembership).toEqual(STARK);
    expect(after.profiles[PID].flCoordinator).toEqual(FL);
    expect("payoutsOpen" in after.profiles[PID]).toBe("payoutsOpen" in before.profiles[PID]);
    const strip = (d) => {
      const c = structuredClone(d);
      for (const k of ["pqAccounts", "starkMembership", "flCoordinator"]) delete c.profiles[PID][k];
      return c;
    };
    expect(strip(after)).toEqual(before);
    // The release check knows both new sections (unknown keys before B-10).
    const c = await run(check, ["--profiles", profiles]);
    expect(c.err).not.toMatch(/unknown keys|pqAccounts|starkMembership|flCoordinator/);
  });

  it("sets payoutsOpen only when asked, to exactly true or false", SLOW, async () => {
    expect((await run(script, args({ extra: ["--payouts-open", "true"] }))).code).toBe(0);
    expect(read().profiles[PID].payoutsOpen).toBe(true);
    const bad = await run(script, args({ extra: ["--payouts-open", "yes", "--replace"] }));
    expect(bad.code).not.toBe(0);
  });

  it("--check runs every check and writes nothing", SLOW, async () => {
    const before = fs.readFileSync(profiles);
    const r = await run(script, args({ extra: ["--check"] }));
    expect(r.code).toBe(0);
    expect(fs.readFileSync(profiles)).toEqual(before);
  });

  it("a section already set is replaced only with --replace", SLOW, async () => {
    expect((await run(script, args())).code).toBe(0);
    const once = fs.readFileSync(profiles);
    const again = await run(script, args({ address: addr("99") }));
    expect(again.code).not.toBe(0);
    expect(again.err).toMatch(/--replace/);
    expect(fs.readFileSync(profiles)).toEqual(once);
    const re = await run(script, args({ address: addr("99"), extra: ["--replace"] }));
    expect(re.code).toBe(0);
    expect(read().profiles[PID].flCoordinator.operatorAddress).toBe(addr("99"));
  });

  const refusals = [
    ["the pq-keygen keccak does not match its key", () => ({ keygen: write("k.out", keygenText(PUB, "0x" + "00".repeat(32))) }), /keccak/],
    ["the pq-keygen file holds anything else", () => ({ keygen: write("k.out", keygenText() + "SEED=1\n") }), /pq-keygen/],
    ["the seed file is passed instead of pq-keygen's output", () => ({ keygen: write("k.out", "ab".repeat(32) + "\n") }), /seed/],
    ["the ML-DSA key is not 1952 bytes", () => ({ keygen: write("k.out", keygenText("0x" + "ab".repeat(1951))) }), /1952/],
    ["the operator address is zero", () => ({ address: addr("00") }), /operator/],
    ["the operator address is a book contract (an account, not the catalogue key)", () => ({ address: A.Paymaster }), /operator/],
    ["the coordinator URL is not https", () => ({ fl: "http://fl.citrate.ai" }), /url/i],
    ["the bundler URL is not https", () => ({ bundler: "http://bundler.citrate.ai/rpc" }), /bundler/i],
    ["the sponsor URL carries credentials", () => ({ sponsor: "https://u:p@bundler.citrate.ai/paymaster" }), /sponsor/i],
    ["the book is for another chain", () => ({ book: write("b.json", tok1bBook({ chainId: 1 })) }), /chain/],
    ["the book lacks the factory", () => {
      const b = tok1bBook();
      delete b.contracts.PQAccountFactory;
      return { book: write("b.json", b) };
    }, /PQAccountFactory/],
    ["the book has two paymasters", () => {
      const b = tok1bBook();
      b.contracts.CitratePaymaster = addr("b2");
      return { book: write("b.json", b) };
    }, /paymaster/i],
    ["a book address is the zero address", () => {
      const b = tok1bBook();
      b.contracts.MemberSBTv2 = addr("00");
      return { book: write("b.json", b) };
    }, /MemberSBTv2/],
    ["two sections would share an address", () => {
      const b = tok1bBook();
      b.contracts.AttestorRegistry = A.MemberSBTv2;
      return { book: write("b.json", b) };
    }, /share/],
  ];
  for (const [what, over, msg] of refusals) {
    it(`refuses, writing nothing, when ${what}`, SLOW, async () => {
      const before = fs.readFileSync(profiles);
      const r = await run(script, args(over()));
      expect(r.code, r.out + r.err).not.toBe(0);
      expect(r.err).toMatch(msg);
      expect(fs.readFileSync(profiles)).toEqual(before);
    });
  }

  it("refuses a profile whose chain id is not set yet (run the network cut first)", SLOW, async () => {
    const d = read();
    d.profiles[PID].chainId = null;
    d.profiles[PID].pending.chainId = "set by the network cut";
    fs.writeFileSync(profiles, JSON.stringify(d, null, 2) + "\n");
    const before = fs.readFileSync(profiles);
    const r = await run(script, args());
    expect(r.code).not.toBe(0);
    expect(r.err).toMatch(/chainId/);
    expect(fs.readFileSync(profiles)).toEqual(before);
  });
});

describe("check: the new sections follow the Rust rules", () => {
  const put = (k, v) => {
    const d = read();
    d.profiles[PID][k] = v;
    fs.writeFileSync(profiles, JSON.stringify(d, null, 2) + "\n");
  };
  it("accepts well-formed pqAccounts and starkMembership", SLOW, async () => {
    put("pqAccounts", PQ);
    put("starkMembership", STARK);
    expect((await run(check, ["--profiles", profiles])).err).not.toMatch(/pqAccounts|starkMembership|unknown keys/);
  });
  const badPq = [
    { ...PQ, extra: 1 },
    { ...PQ, factory: undefined },
    { ...PQ, paymaster: "0x1234" },
    { ...PQ, entryPoint: addr("00") },
    { ...PQ, bundlerUrl: "http://bundler.citrate.ai/rpc" },
    { ...PQ, sponsorUrl: "https://u@bundler.citrate.ai/paymaster" },
    "https://bundler.citrate.ai",
  ];
  for (const bad of badPq) {
    it(`refuses pqAccounts ${JSON.stringify(bad).slice(0, 60)}`, SLOW, async () => {
      put("pqAccounts", bad);
      expect((await run(check, ["--profiles", profiles])).err).toMatch(/pqAccounts/);
    });
  }
  const badStark = [
    { ...STARK, extra: 1 },
    { ...STARK, airId: -1 },
    { ...STARK, airId: "2" },
    { ...STARK, paramSet: " " },
    { ...STARK, mintContract: addr("00") },
    { ...STARK, attestorRegistry: "0x12" },
    { ...STARK, credScope: 256 },
    { ...STARK, registryFromBlock: -1 },
    { ...STARK, verifierPrecompile: "0x131" },
  ];
  for (const bad of badStark) {
    it(`refuses starkMembership ${JSON.stringify(bad).slice(0, 60)}`, SLOW, async () => {
      put("starkMembership", bad);
      expect((await run(check, ["--profiles", profiles])).err).toMatch(/starkMembership/);
    });
  }
});

// A JSON-RPC stub on 127.0.0.1: the TOK1B chain as the book describes it, with knobs to break it.
function chainStub(over = {}) {
  const word = (a) => "0x" + a.slice(2).toLowerCase().padStart(64, "0");
  const uint = (n) => "0x" + BigInt(n).toString(16).padStart(64, "0");
  const s = {
    chainId: 40204, block0: GENESIS, mode: 1, scope: 1, registry: A.AttestorRegistry,
    pmEntryPoint: A.EntryPoint, accEntryPoint: A.EntryPoint, implementation: A.PQAccount,
    codeless: [], operatorCode: false, ...over,
  };
  // (selector, to) -> answer word. A Map keyed by "selector@to": a lookup by a request value never reaches
  // an object's prototype (CodeQL js/unvalidated-dynamic-method-call).
  const calls = new Map([
    [`${toFunctionSelector("membershipMode()")}@${A.MemberSBTv2}`, () => uint(s.mode)],
    [`${toFunctionSelector("SCOPE()")}@${A.MemberSBTv2}`, () => uint(s.scope)],
    [`${toFunctionSelector("registry()")}@${A.MemberSBTv2}`, () => word(s.registry)],
    [`${toFunctionSelector("entryPoint()")}@${A.Paymaster}`, () => word(s.pmEntryPoint)],
    [`${toFunctionSelector("entryPoint()")}@${A.PQAccount}`, () => word(s.accEntryPoint)],
    [`${toFunctionSelector("implementation()")}@${A.PQAccountFactory}`, () => word(s.implementation)],
  ]);
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      const q = JSON.parse(body);
      let result = null;
      if (q.method === "eth_chainId") result = "0x" + s.chainId.toString(16);
      else if (q.method === "eth_getBlockByNumber") result = { hash: s.block0, number: "0x0" };
      else if (q.method === "eth_getCode") {
        const a = q.params[0].toLowerCase();
        const isContract = Object.values(A).includes(a) && !s.codeless.includes(a);
        result = isContract || (a === OPERATOR && s.operatorCode) ? "0x6080" : "0x";
      } else if (q.method === "eth_call") {
        const key = `${String(q.params[0].data).slice(0, 10)}@${String(q.params[0].to).toLowerCase()}`;
        result = calls.has(key) ? calls.get(key)() : "0x";
      }
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ jsonrpc: "2.0", id: q.id, result }));
    });
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve({ server, url: `http://127.0.0.1:${server.address().port}` })));
}

describe("sections --rpc: the live chain must agree (STARK mode and the account stack)", () => {
  const withGenesis = () => {
    const d = read();
    d.profiles[PID].genesisHash = GENESIS;
    delete d.profiles[PID].pending.genesisHash;
    fs.writeFileSync(profiles, JSON.stringify(d, null, 2) + "\n");
  };
  it("passes against a chain that matches the book", SLOW, async () => {
    withGenesis();
    const { server, url } = await chainStub();
    try {
      const r = await run(script, args({ extra: ["--rpc", url] }));
      expect(r.err).toBe("");
      expect(r.code).toBe(0);
      expect(read().profiles[PID].starkMembership).toEqual(STARK);
    } finally {
      server.close();
    }
  });
  const breaks = [
    [{ mode: 2 }, /STARK/],
    [{ scope: 2 }, /SCOPE|credScope/],
    [{ registry: addr("99") }, /registry/],
    [{ pmEntryPoint: addr("99") }, /entryPoint|EntryPoint/],
    [{ accEntryPoint: addr("99") }, /entryPoint|EntryPoint/],
    [{ implementation: addr("99") }, /implementation/],
    [{ codeless: [A.Paymaster] }, /code/],
    [{ operatorCode: true }, /operator/],
    [{ chainId: 1 }, /chain/],
    [{ block0: "0x" + "6c".repeat(32) }, /block 0|genesis/],
  ];
  for (const [over, msg] of breaks) {
    it(`refuses, writing nothing, when the chain has ${JSON.stringify(over).slice(0, 50)}`, SLOW, async () => {
      withGenesis();
      const before = fs.readFileSync(profiles);
      const { server, url } = await chainStub(over);
      try {
        const r = await run(script, args({ extra: ["--rpc", url] }));
        expect(r.code, r.out + r.err).not.toBe(0);
        expect(r.err).toMatch(msg);
        expect(fs.readFileSync(profiles)).toEqual(before);
      } finally {
        server.close();
      }
    });
  }
});
