// =====================================================================
// citrate-core: Train together copy (L8-WP11a). Owner copy rules, binding, checked by
// trainTogetherCopy.test.tsx: no amounts, no token name, no promise wording, no em dash. The view
// names no token at all (lead decision 2026-11-30 under the owner copy rules: the earlier
// eligibility sentence had no dated owner approval and is removed).
// =====================================================================

export const TT = {
  title: "Rounds on this network",
  lead: "Training rounds listed by this network's coordinator, the public Citrate round first.",
  reading: "Reading the round list from this network's coordinator.",
  failed: "The round list could not be read:",
  notPublished: "Citrate's coordinator for this network is not published yet.",
  networkNotReady: "This network is not ready yet, so its round list cannot be read.",
  unreachable: (operator: string) => `The coordinator (${operator}) did not answer.`,
  notTrusted: "The coordinator's list is not signed by Citrate's key for this network.",
  noOpenRound: "No open round yet.",
  termsNotPublished: "Terms not published yet.",
  termsLabel: "The round's published terms:",
  kind: { open: "Public round", cooperative: "Cooperative round", group: "Group round" },
  payoutsReading: "Reading whether payouts are open on this network.",
  payoutsFailed: "Whether payouts are open could not be read:",
  payoutsDark: "Payouts are not open on this network yet.",
  payoutsOpen: "Payouts are open on this network.",
  refresh: "Read again",
} as const;

/** Rule 7: where each answer comes from. */
export const ROUNDS_SOURCE = "fl_together_rounds (this network profile's coordinator, its signed round list checked on this computer)";
export const PAYOUTS_SOURCE = "fl_payouts_status (core's payouts gate)";
