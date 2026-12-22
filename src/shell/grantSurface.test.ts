// A granted-but-not-yet-activated member has 32,000 SALT attributed + locked in the vault, while the
// VALIDATOR bond is still 0 (until the activation ceremony). The old surfacing read only the validator
// bond, so the member — and the node's model — saw "0 staked". These tests pin the fix: the attributed
// grant surfaces distinctly from the validator bond, and the model's snapshot no longer reports 0.
import { describe, it, expect, vi } from "vitest";

// HERMES-TOOLS-066: this file pins the r1007 MemberBond grant surface (ValidatorRegistry.stakeOf is
// the staked figure there), so it runs on an r1007 book. The bundled 40204 book is TOK1B, where the
// staked figure is the node bond stake (src/agent/harness.nodeStake.test.ts).
vi.mock("../wallet/nodeGrant", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../wallet/nodeGrant")>()),
  nodeGrantNetwork: () => false,
}));
import { reconciledGrantPatch, Store } from "./store";
import { FIXTURE_REQUIREMENT_WEI } from "./__fixtures__/grantRequirement";

const WEI_32K = FIXTURE_REQUIREMENT_WEI;

// Mirrors the GrantStatus DTO for a member whose grant is on chain but not yet validator-activated.
const GRANT = {
  attributedStakeWei: WEI_32K,
  stakeRequirementWei: FIXTURE_REQUIREMENT_WEI,
  attributedPrincipalWei: WEI_32K,
  bondedStakeWei: "0", // validator bond is 0 until MemberBond.activate
  bondDeployed: true,
  bondAddress: "0xc248a5470b945eaffd34b51377293773cf26adde",
  unlockBlock: 500000,
  isUnlocked: false,
  isKycVerified: false,
  hasSbt: true,
  hasValidator: false,
  bondActivated: false,
} as const;

describe("grant stake surfacing — locked 32k is not '0 staked' (Rule 1)", () => {
  it("reconciledGrantPatch surfaces the attributed 32k + the unlock-bearing bond status", () => {
    const p = reconciledGrantPatch(GRANT as never);
    expect(p).not.toBeNull();
    expect(p!.hasGrant).toBe(true);
    expect(p!.s5StakeWei).toBe(WEI_32K);
    expect(p!.s5n).toBe(32000);
    // C1-V V5: an unactivated bond is "Bond locked · not staked" (UI truth contract §1, §5.4).
    expect(String(p!.s5BondStatus)).toMatch(/Bond locked · not staked · until block/);
  });

  it("returns null (no fabricated stake) when the grant is not genuinely on chain", () => {
    expect(reconciledGrantPatch({ ...GRANT, hasSbt: false } as never)).toBeNull();
    expect(reconciledGrantPatch({ ...GRANT, attributedStakeWei: "0" } as never)).toBeNull();
  });

  it("snapshot() exposes the locked grant to the model, distinct from the validator bond", () => {
    const store = new Store();
    store.setState({
      hasGrant: true,
      s5StakeWei: WEI_32K,
      s5BondStatus: "Bond locked · not staked · until block 500,000",
      bondedStake: 0,
      bondedStakeRead: true, // stakeOf has read 0 (unread is null, truthStakeUnread.test.tsx)
    } as never);
    const snap = store.snapshot() as {
      staked: number;
      membership: { grantLockedSalt: number; validatorBondedSalt: number; locked: boolean; bondStatus: string; note: string };
    };
    // C1-V V7 (UI truth contract §2): "staked" is ValidatorRegistry.stakeOf only. The locked grant
    // is reported to the model under `membership`, not as stake, until the bond is activated.
    expect(snap.staked).toBe(0);
    expect(snap.membership.grantLockedSalt).toBe(32000);
    expect(snap.membership.validatorBondedSalt).toBe(0); // honest: not validating yet
    expect(snap.membership.locked).toBe(true);
    expect(snap.membership.bondStatus).toMatch(/until block/);
    // C1-V V5: the note is the one grant explanation; the locked grant is not called "stake".
    expect(snap.membership.note.toLowerCase()).toContain("locked salt is not spendable");
  });
});
