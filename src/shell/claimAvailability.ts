// =====================================================================
// citrate-core: whether a rewards claim has a target on the active network
//
// Data source (Rule 7): the generated address book `src-tauri/addresses/40204.json`. A claim goes
// to ContributionAccounting (a member's contribution claim) or through the member's bond, which the
// book reaches through MembershipStakeVault. A book that pins neither (the TOK1B book in 0.6.0) has
// nothing to claim against, so the app offers no Claim and says claiming arrives in the next
// update. This is the same rule core's `user_claim` applies (agent.rs), which refuses before it
// builds any request; a request with an empty destination is never built (earnings.rs).
// =====================================================================
import book from "../../src-tauri/addresses/40204.json";

/** The words shown where a Claim would be on a network with no claim target. */
export const CLAIM_NEXT_UPDATE = "Claiming is available in the next update.";

const ADDRESS = /^0x[0-9a-fA-F]{40}$/;
const pinned = (a: string | undefined) => !!a && ADDRESS.test(a) && !/^0x0{40}$/i.test(a);

/** Whether `addresses` (default: this build's book) pins a contract a claim can be sent to. */
export function claimOnNetwork(addresses: Record<string, string | undefined> = book.addresses as Record<string, string | undefined>): boolean {
  return pinned(addresses.ContributionAccounting) || pinned(addresses.MembershipStakeVault);
}
