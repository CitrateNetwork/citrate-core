// TOK1B X8 + SALT SUPPLY SCALE (owner 2026-11-30): the membership grant settles against the
// requirement READ from the contract (GrantStatus.stakeRequirementWei, from
// VALIDATOR_STAKE_REQUIREMENT()), never against a number the app holds. Red first: on main,
// isGrantOnChain compares against a hard-coded 32,000 SALT, so a 1/1000-scale chain never settles.
import { describe, expect, it } from "vitest";
import { grantedSalt, isGrantOnChain, meetsMinStake } from "./grantReads";
import { reconciledGrantPatch, tickPatch } from "./store";
import { freshState } from "./state";
import { requirementWei } from "./__fixtures__/grantRequirement";

const at = (scale: bigint) => BigInt(requirementWei(scale));

describe("isGrantOnChain takes the requirement from the read", () => {
  for (const scale of [1n, 1000n]) {
    it(`settles at exactly the read requirement (scale 1/${scale})`, () => {
      const req = at(scale);
      expect(
        isGrantOnChain({ attributedStakeWei: req.toString(), stakeRequirementWei: req.toString(), hasSbt: true }),
      ).toBe(true);
      expect(
        isGrantOnChain({ attributedStakeWei: (req - 1n).toString(), stakeRequirementWei: req.toString(), hasSbt: true }),
      ).toBe(false);
    });
  }

  it("the 1/1000 chain's grant settles; on main it was compared against 32,000 SALT and never did", () => {
    const req = at(1000n);
    expect(req).toBe(32n * 10n ** 18n);
    expect(isGrantOnChain({ attributedStakeWei: req.toString(), stakeRequirementWei: req.toString(), hasSbt: true })).toBe(true);
  });

  it("scaling the read requirement by 1/1000 scales the threshold by exactly 1/1000, never to zero", () => {
    const full = at(1n);
    const small = at(1000n);
    expect(small * 1000n).toBe(full);
    expect(small > 0n).toBe(true);
    // A stake between the two thresholds settles only on the smaller chain.
    const mid = (small * 10n).toString();
    expect(isGrantOnChain({ attributedStakeWei: mid, stakeRequirementWei: small.toString(), hasSbt: true })).toBe(true);
    expect(isGrantOnChain({ attributedStakeWei: mid, stakeRequirementWei: full.toString(), hasSbt: true })).toBe(false);
  });

  it("an unread, zero or malformed requirement fails closed", () => {
    const stake = at(1n).toString();
    for (const r of [undefined, null, "", "0", "-1", "not-a-number"]) {
      expect(isGrantOnChain({ attributedStakeWei: stake, stakeRequirementWei: r, hasSbt: true })).toBe(false);
    }
  });
});

// The amounts the onboarding grant step shows and the bond checks use come from the same reads.

describe("grant amounts and the bond threshold follow the read, at either scale", () => {
  for (const scale of [1n, 1000n]) {
    it(`a settled grant shows the stake that was read (scale 1/${scale})`, () => {
      const req = requirementWei(scale);
      const g = { attributedStakeWei: req, stakeRequirementWei: req, hasSbt: true } as Parameters<typeof reconciledGrantPatch>[0];
      expect(grantedSalt(g)).toBe(Number(BigInt(req) / 10n ** 18n));
      expect(reconciledGrantPatch(g)?.s5n).toBe(Number(BigInt(req) / 10n ** 18n));
    });
  }

  it("the 1/1000 grant shows 32, not 32,000", () => {
    const req = requirementWei(1000n);
    const g = { attributedStakeWei: req, stakeRequirementWei: req, hasSbt: true } as Parameters<typeof reconciledGrantPatch>[0];
    expect(reconciledGrantPatch(g)?.s5n).toBe(32);
  });

  it("a bonded stake meets the registry's read minimum at either scale; unread is not met", () => {
    expect(meetsMinStake(32, requirementWei(1000n))).toBe(true);
    expect(meetsMinStake(31.9, requirementWei(1000n))).toBe(false);
    expect(meetsMinStake(32, requirementWei(1n))).toBe(false);
    expect(meetsMinStake(32_000, requirementWei(1n))).toBe(true);
    for (const unread of [null, undefined, "", "0", "x"]) expect(meetsMinStake(32_000, unread)).toBe(null);
  });
});

// The "Arriving" counter while S5 settles counts toward the registry minimum as READ
// (ValidatorRegistry.minStake()), never toward a fixed 32,000; unread, it stays at 0.

describe("the settling counter follows the read minimum", () => {
  const settling = (minStakeWei: string | null, s5n = 0) => Object.assign(freshState("p1"), { s5: "settling", s5n, minStakeWei });
  it("never passes the read minimum, at either scale", () => {
    for (const scale of [1n, 1000n]) {
      const cap = Number(BigInt(requirementWei(scale)) / 10n ** 18n);
      let s = settling(requirementWei(scale));
      for (let i = 0; i < 20; i++) s = Object.assign(s, tickPatch(s, false, () => 0.5));
      expect(s.s5n).toBe(cap);
    }
  });
  it("stays at 0 while the minimum is unread", () => {
    const s = settling(null);
    expect(tickPatch(s, false, () => 0.5).s5n ?? 0).toBe(0);
  });
});

// The web-preview node vitals: when the sim finishes syncing, a granted member's bond is the grant
// that was READ (s5StakeWei, from the sim's one requirement value), never a fixed 32,000.

describe("the web-preview bond follows the read grant", () => {
  const syncing = (s5StakeWei: string | null) => Object.assign(freshState("p1"), { node: "syncing" as const, syncPct: 99, hasGrant: true, s5StakeWei });
  for (const scale of [1n, 1000n]) {
    it(`bonds the grant that was read (scale 1/${scale})`, () => {
      const u = tickPatch(syncing(requirementWei(scale)), true, () => 0.5);
      expect(u.bondedStake).toBe(Number(BigInt(requirementWei(scale)) / 10n ** 18n));
      expect(u.node).toBe("validating");
    });
  }
  it("the 1/1000 preview bonds 32, and an unread grant bonds nothing", () => {
    expect(tickPatch(syncing(requirementWei(1000n)), true, () => 0.5).bondedStake).toBe(32);
    const u = tickPatch(syncing(null), true, () => 0.5);
    expect(u.bondedStake).toBe(0);
    expect(u.node).toBe("synced");
  });
});
