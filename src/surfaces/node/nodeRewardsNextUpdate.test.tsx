// Go-day (lead 2026-12-11): on a network whose book has no claim target (the shipped TOK1B book has
// neither ContributionAccounting nor MembershipStakeVault), Node › Rewards offers no Claim and says
// claiming arrives in the next update, with the reward figures still shown.
import { describe, expect, it, vi } from "vitest";

vi.mock("../../bridge/mode", () => ({ BRIDGE_MODE: "tauri" as const, assertSimAllowed: () => {} }));
vi.mock("wagmi", () => ({
  useBlockNumber: () => ({ data: undefined, isPending: true, error: null }),
  useReadContract: () => ({ data: undefined }),
}));

import { renderRewards } from "./nodePage.fixture";
import { freshState, type AppState } from "../../shell/state";
import type { Store } from "../../shell/store";
import { CLAIM_NEXT_UPDATE } from "../../shell/claimAvailability";

const WEI = 10n ** 18n;
const KEY = "0x" + "3f".repeat(32);
const stub = { claimRewards: vi.fn(async () => {}), refreshEarnings: async () => {}, toast: () => {} } as unknown as Store;
const claimButton = /<button[^>]*data-testid="claim"[^>]*>\s*Claim/;

const verifiedBond = (): AppState => ({
  ...freshState("p1"),
  signedIn: true,
  node: "synced",
  hasGrant: true,
  bondActivated: true,
  bondPubkey: KEY,
  bondKycVerified: true,
  bondedStake: 32_000,
  validatorPubkey: KEY,
  validatorActivation: { isActive: true, status: 1, actEpoch: 1, currentEpoch: 2 },
  rewards: { totalWei: (30n * WEI).toString(), claimableWei: (20n * WEI).toString() },
});

describe("Node › Rewards on the shipped book (no claim target)", () => {
  it("offers no Claim, even for a verified bond above the dust threshold, and says the next update", () => {
    const html = renderRewards(stub, verifiedBond());
    expect(html).not.toMatch(claimButton);
    expect(html).toContain('data-testid="claim-next-update"');
    expect(html).toContain(CLAIM_NEXT_UPDATE);
    expect(html).not.toContain('data-testid="claim-blocked"');
    expect(html).toContain('data-reward="claimable"');
  });
});
