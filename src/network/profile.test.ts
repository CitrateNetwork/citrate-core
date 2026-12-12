import { describe, it, expect } from "vitest";
import book from "../../src-tauri/addresses/40204.json";
import { citrate } from "../chain";
import {
  ACTIVE_PROFILE,
  ACTIVE_PROFILE_ID,
  FL_PIN_CONTRACTS,
  PROFILES,
  expectedGenesis,
  gateGenesis,
  isReady,
  missingValues,
  profileProblems,
  type NetworkProfile,
} from "./profile";

describe("network profile (K6)", () => {
  it("the active profile is ready (a build cannot ship against an unset network)", () => {
    expect(ACTIVE_PROFILE?.id).toBe(ACTIVE_PROFILE_ID);
    expect(isReady()).toBe(true);
    expect(missingValues(ACTIVE_PROFILE!)).toEqual([]);
  });

  it("a genesis not set yet is explicitly not set, with a reason for each value", () => {
    // TOK1B reroll (0.6.0): genesis-2026-12 is now cut and set, so the unset case is the active
    // profile with its reroll values taken back out, each with the reason its `pending` names.
    const next: NetworkProfile = {
      ...ACTIVE_PROFILE!,
      genesisHash: null,
      addressBookSha256: null,
      pending: { genesisHash: "recorded at the genesis cut", addressBookSha256: "the sha256 of the canonical address book frozen at the genesis contract deploy" },
    };
    expect(isReady(next)).toBe(false);
    expect(expectedGenesis(next)).toBeNull();
    const missing = missingValues(next);
    expect(missing.map((m) => m.field)).toEqual(expect.arrayContaining(["genesisHash", "addressBookSha256"]));
    expect(missing.every((m) => m.reason !== "not recorded" && m.reason.length > 0)).toBe(true);
    // The shipped genesis-2026-12 has nothing pending any more.
    const shipped = PROFILES.find((p) => p.id === "genesis-2026-12");
    expect(shipped?.pending).toEqual({});
    expect(missingValues(shipped!)).toEqual([]);
  });

  it("genesis-2026-12 (TOK1B, 0.6.0) is the active, ready profile after the reroll; r1007 and r1006 are retired; a retired profile is refused", () => {
    const tok1b = PROFILES.find((p) => p.id === "genesis-2026-12");
    expect(tok1b).toBeDefined();
    expect(ACTIVE_PROFILE_ID).toBe("genesis-2026-12");
    expect(isReady(tok1b!)).toBe(true);
    expect(gateGenesis(tok1b!)).toBe("0xe369690404ecbcaeeeca7e9706ee0398e25c8d35e49c9752ff3fa94fdcdff82e");
    expect(tok1b!.genesisProfile).toBe("tok1b");
    expect(missingValues(tok1b!)).toEqual([]);
    expect(tok1b!.memberPruneRetain).toBe(10_000);
    const r1007 = PROFILES.find((p) => p.id === "r1007");
    expect(r1007?.retired).toMatch(/TOK1B/);
    expect(isReady(r1007!)).toBe(false);
    expect(gateGenesis(r1007!)).toBeNull();
    const r1006 = PROFILES.find((p) => p.id === "r1006");
    expect(r1006?.retired).toMatch(/r1007/);
    expect(isReady(r1006!)).toBe(false);
    // The Rust rule: retired is refused even with every value set; an empty reason is malformed.
    const retired: NetworkProfile = { ...ACTIVE_PROFILE!, retired: "replaced by the TOK1B genesis" };
    expect(isReady(retired)).toBe(false);
    expect(profileProblems(retired)).toEqual([expect.stringMatching(/retired.*replaced by the TOK1B genesis/)]);
    expect(gateGenesis(retired)).toBeNull();
    expect(profileProblems({ ...ACTIVE_PROFILE!, retired: " " })).toContain("retired is not a reason");
    expect(profileProblems({ ...ACTIVE_PROFILE!, memberPruneRetain: 9_999 })).toContain("memberPruneRetain is below the 10,000-block undo window");
    expect(isReady({ ...ACTIVE_PROFILE!, memberPruneRetain: 10_000 })).toBe(true);
  });

  it("a zero or malformed genesis counts as not set", () => {
    const base = { ...ACTIVE_PROFILE! };
    expect(expectedGenesis({ ...base, genesisHash: "0x" + "0".repeat(64) })).toBeNull();
    expect(expectedGenesis({ ...base, genesisHash: "0x1234" })).toBeNull();
    expect(isReady({ ...base, genesisHash: null })).toBe(false);
  });

  it("readiness follows the Rust ready() rule: set AND well formed", () => {
    const base = { ...ACTIVE_PROFILE! };
    expect(profileProblems(base)).toEqual([]);
    const cases: [Partial<typeof base>, string][] = [
      [{ addressBook: null }, "addressBook not set"],
      [{ addressBook: "" }, "addressBook is empty"],
      [{ chainId: 0 }, "chainId is not a chain id"],
      [{ nodeNetwork: "a b" }, "nodeNetwork is malformed"],
      [{ rpcUrl: "http://rpc.example.org" }, "rpcUrl is not an https URL"],
      [{ explorerUrl: "https://" }, "explorerUrl is not an https URL"],
      [{ faucetUrl: "https://a b" }, "faucetUrl is not an https URL"],
      [{ bootnodes: [] }, "bootnodes is empty"],
      [{ bootnodes: ["noise_" + "ab".repeat(32) + "@host:0"] }, "bootnodes has a malformed entry"],
      [{ bootnodes: ["noise_" + "ab".repeat(31) + "@host:30303"] }, "bootnodes has a malformed entry"],
      [{ bootnodes: ["noise_" + "ab".repeat(32) + "@ho_st:30303"] }, "bootnodes has a malformed entry"],
      [{ genesisHash: "0x" + "0".repeat(64) }, "genesisHash is not a block hash"],
      [{ addressBookSha256: null }, "addressBookSha256 not set"],
      [{ addressBookSha256: "ab".repeat(31) }, "addressBookSha256 is not a sha256 digest"],
      [{ addressBookSha256: "0".repeat(64) }, "addressBookSha256 is not a sha256 digest"],
      [{ minChainRev: null }, "minChainRev not set"],
      [{ minChainRev: "c384fc98" }, "minChainRev is not a commit"],
      [{ minChainRev: "0".repeat(40) }, "minChainRev is not a commit"],
    ];
    for (const [patch, why] of cases) {
      const p = { ...base, ...patch };
      expect(isReady(p), why).toBe(false);
      expect(profileProblems(p).join("; "), why).toContain(why);
      // The gate genesis is null whenever the profile is not ready, even with a valid genesis.
      expect(gateGenesis(p), why).toBeNull();
    }
    expect(gateGenesis(base)).toBe(expectedGenesis(base));
    expect(isReady(null)).toBe(false);
  });

  it("names a genesis profile the bundled node builds (RC52: the node builds the profile's block 0)", () => {
    const base = { ...ACTIVE_PROFILE! } as NetworkProfile & { genesisProfile: unknown };
    const as = (gp: unknown) => ({ ...base, genesisProfile: gp }) as unknown as NetworkProfile;
    expect(profileProblems(as("testnet_beta"))).toEqual([]);
    expect(profileProblems(as(null))).toEqual([expect.stringMatching(/^genesisProfile not set/)]);
    for (const bad of ["r9999", "", "r1006\n", "R1006", "testnet beta"]) {
      expect(profileProblems(as(bad)), JSON.stringify(bad)).toContain(
        "genesisProfile is not a genesis profile the bundled node builds",
      );
      expect(gateGenesis(as(bad)), JSON.stringify(bad)).toBeNull();
    }
  });

  it("the chain, the address book and the profile agree", () => {
    expect(citrate.id).toBe(ACTIVE_PROFILE!.chainId);
    expect(citrate.rpcUrls.default.http).toEqual([ACTIVE_PROFILE!.rpcUrl]);
    expect(String(book.genesisHash).toLowerCase()).toBe(expectedGenesis());
    expect(book.chainId).toBe(ACTIVE_PROFILE!.chainId);
  });
});

describe("G-SEC payouts flag and FL code pins (PAY-14, PAY-11)", () => {
  const r1007 = PROFILES.find((p) => p.id === "r1007");
  it("genesis-2026-12 ships payoutsOpen true (owner R8.4, CUT-266), r1007 false, and no other profile opens payouts", () => {
    expect(r1007?.payoutsOpen).toBe(false);
    expect(PROFILES.find((p) => p.id === "genesis-2026-12")?.payoutsOpen).toBe(true);
    expect(PROFILES.filter((p) => p.payoutsOpen === true).map((p) => p.id)).toEqual(["genesis-2026-12"]);
  });
  it("genesis-2026-12 pins exactly the six FL contracts: the four in the TOK1B book with a code hash, the rest pending", () => {
    const pins = PROFILES.find((p) => p.id === "genesis-2026-12")?.flCodePins;
    expect(Object.keys(pins ?? {}).sort()).toEqual([...FL_PIN_CONTRACTS].sort());
    for (const name of ["WorkMarket", "FLRoundVerifier", "FederatedRoundLedger", "DatasetRegistry"] as const) {
      expect(pins?.[name].address).toMatch(/^0x[0-9a-f]{40}$/);
      expect(pins?.[name].codeHash).toMatch(/^0x[0-9a-f]{64}$/);
    }
    for (const name of ["PatronageLedger", "LoRAFactory"] as const) {
      expect(pins?.[name]).toMatchObject({ address: null, codeHash: null });
      expect(pins?.[name].pending).toContain("not in the genesis-2026-12 root book");
    }
  });
  it("r1007 pins exactly the six FL contracts: the three deployed ledgers with a code hash, the rest pending", () => {
    const pins = r1007?.flCodePins;
    expect(Object.keys(pins ?? {}).sort()).toEqual([...FL_PIN_CONTRACTS].sort());
    for (const name of ["FederatedRoundLedger", "PatronageLedger", "LoRAFactory"] as const) {
      expect(pins?.[name].address).toMatch(/^0x[0-9a-f]{40}$/);
      expect(pins?.[name].codeHash).toMatch(/^0x[0-9a-f]{64}$/);
    }
    for (const name of ["WorkMarket", "FLRoundVerifier", "DatasetRegistry"] as const) {
      expect(pins?.[name]).toMatchObject({ address: null, codeHash: null });
      expect(pins?.[name].pending).toContain("not deployed on r1007");
    }
  });
});

describe("a malformed FL pin makes the profile not ready, as in Rust", () => {
  // The shipped, active TOK1B profile (r1007 is retired, so it is no longer a clean base).
  const tok1b = PROFILES.find((p) => p.id === "genesis-2026-12") as NetworkProfile;
  it("an address without its code hash is refused", () => {
    const bad = { ...tok1b, flCodePins: { ...tok1b.flCodePins!, LoRAFactory: { address: "0x62e9aabec26288e60db2503f518eacf9cdcc8890", codeHash: null } } } as NetworkProfile;
    expect(profileProblems(bad)).toContain("flCodePins.LoRAFactory.codeHash is not a code hash");
    expect(profileProblems(tok1b)).toEqual([]);
  });
  it("an unpinned contract needs a pending reason, and payoutsOpen must be a bool", () => {
    const bad = { ...tok1b, payoutsOpen: "true", flCodePins: { ...tok1b.flCodePins!, WorkMarket: { address: null, codeHash: null } } } as unknown as NetworkProfile;
    expect(profileProblems(bad)).toEqual(expect.arrayContaining(["payoutsOpen is not true or false", "flCodePins.WorkMarket is not pinned and names no pending reason"]));
  });
});
