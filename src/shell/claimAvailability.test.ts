// The claim target rule (claimAvailability.ts), the same rule core's user_claim applies: a claim
// needs ContributionAccounting or the bond path's MembershipStakeVault in the book. The shipped
// TOK1B book pins neither, so Claim is not offered and the store builds nothing.
import { describe, expect, it, vi } from "vitest";
import shippedBook from "../../src-tauri/addresses/40204.json";
import r1007Book from "../fl/fixtures/r1007-book.json";
import { CLAIM_NEXT_UPDATE, claimOnNetwork } from "./claimAvailability";

describe("claimOnNetwork", () => {
  it("the shipped TOK1B book has no claim target", () => {
    const a = shippedBook.addresses as Record<string, string | undefined>;
    expect(a.ContributionAccounting).toBeUndefined();
    expect(a.MembershipStakeVault).toBeUndefined();
    expect(claimOnNetwork()).toBe(false);
  });
  it("the r1007 book pins both, and either one alone is a target", () => {
    const a = r1007Book.addresses as Record<string, string | undefined>;
    expect(claimOnNetwork(a)).toBe(true);
    expect(claimOnNetwork({ ContributionAccounting: a.ContributionAccounting })).toBe(true);
    expect(claimOnNetwork({ MembershipStakeVault: a.MembershipStakeVault })).toBe(true);
  });
  it("an empty, malformed or zero address is not a target", () => {
    for (const v of ["", "0x", "0x1234", "0x" + "0".repeat(40)]) {
      expect(claimOnNetwork({ ContributionAccounting: v, MembershipStakeVault: v }), v).toBe(false);
    }
  });
  it("says claiming arrives in the next update", () => {
    expect(CLAIM_NEXT_UPDATE).toBe("Claiming is available in the next update.");
  });
});

describe("on the shipped book the store builds no claim", () => {
  it("store.claimRewards says the next update and calls neither the grant read nor the claim", async () => {
    const { bridge } = await import("../bridge");
    const { store } = await import("./store");
    const grant = vi.spyOn(bridge.membership, "grantStatus");
    const claim = vi.spyOn(bridge.agent, "claim");
    const toast = vi.spyOn(store, "toast").mockImplementation(() => {});
    await store.claimRewards();
    expect(toast).toHaveBeenCalledWith(CLAIM_NEXT_UPDATE);
    expect(grant).not.toHaveBeenCalled();
    expect(claim).not.toHaveBeenCalled();
    vi.restoreAllMocks();
  });
});
