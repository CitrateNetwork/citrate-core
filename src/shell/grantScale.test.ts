// TOK1B X8 + SALT SUPPLY SCALE (owner 2026-11-30): the membership grant settles against the
// requirement READ from the contract (GrantStatus.stakeRequirementWei, from
// VALIDATOR_STAKE_REQUIREMENT()), never against a number the app holds. Red first: on main,
// isGrantOnChain compares against a hard-coded 32,000 SALT, so a 1/1000-scale chain never settles.
import { describe, expect, it } from "vitest";
import { isGrantOnChain } from "./grantReads";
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
