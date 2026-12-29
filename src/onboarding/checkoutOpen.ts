// CORE-ONBOARD-064 (R10): open no membership checkout that core-membership would only refuse.
//
// Since core-membership#100 every checkout start is refused while a membership cannot be issued
// on the network, and its public health route says so in `checkout` ("open" or "closed (...)").
// Before, S3 and Settings opened the checkout anyway and the member met the refusal in the
// browser. Now the app reads that field first and says plainly that checkout is not open yet.
//
// Data source (Rule 7): core-membership's public `{coreMembershipUrl}/api/health` `checkout`
// field, read in Rust (`membership_signer_health`, membership_health.rs `checkout_open`). Only an
// explicit "closed" stops the checkout. An older deploy without the field, or a failed read, says
// nothing either way: the checkout opens and core-membership's own gate still decides.

import { bridge } from "../bridge";

/** What the member reads when checkout is closed. No charge was made; nothing is promised. */
export const CHECKOUT_CLOSED_TEXT =
  "Membership checkout is not open right now: Citrate is not issuing new memberships on this network yet. Nothing was charged. Your node keeps running as a full node, and checkout opens here once issuing is ready.";

/** True only when core-membership reports its checkout closed. Never throws. */
export async function checkoutClosed(): Promise<boolean> {
  try {
    const h = await bridge.membership.signerHealth();
    return h.checkoutOpen === false;
  } catch {
    return false;
  }
}
