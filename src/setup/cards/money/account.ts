// =====================================================================
// citrate-core: money-path setup cards, account side (L3-WP06, owner sign-off 2026-11-29)
//
// Owner constraints (sprint V60-FB): read-only status plus a link to the existing guarded flow;
// no new payment path; discretionary copy that promises nothing (src/setup/copy.ts rules). Sources
// (Rule 7), all already in AppState:
//   verify-identity  `s2`, folded from the /userinfo kyc_status claim (actions/l3/onboarding.ts)
//   membership       `tier` and `entitlement` from the /userinfo claim, `s3` while a checkout this
//                    account opened waits for its grant, and the wallet link (walletLinked)
//   bond-grant       `hasGrant`, the chain 40204 grant read (MembershipStakeVault / MemberBond via
//                    grantStatus); unread after a network switch (`netUnread` has "grant").
//                    On a TOK1B network (UI-RECONCILE-066, ./network.ts tok1bOnNetwork) the card is
//                    the node bond: the last `membership_node_grant_status` answer (NodeGrantPool
//                    bondOf of the member token), slice l0.memberChain. On a book with neither
//                    (L3-WP06b) the card reads nothing and says the network has no such grant
// Actions: Settings › Billing (the guarded checkout already there), or store.onS2Start plus the
// entitlement poll, the same calls the membership banner's "Verify identity" makes.
// =====================================================================
import { store } from "../../../shell/store";
import { walletLinked } from "../../../shell/actions/l3/membership";
import type { CardProgress, SetupCardDef } from "../../types";
import { BOOK_SOURCE, BUILD_BOOK, bondGrantOnNetwork, tok1bOnNetwork, type AddressBook } from "./network";
import { memberChainOf } from "../../../wallet/memberChain";
import { nodeGrantLine } from "../../../wallet/nodeGrant";

const at = (source: string) => (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source, pct: null });

export const KYC_SOURCE = "your identity check status on your Citrate account (/userinfo kyc_status)";
const kyc = at(KYC_SOURCE);

export const verifyIdentityCard: SetupCardDef = {
  id: "verify-identity",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Account",
  title: "Verify your identity",
  why: "Some membership steps need a completed identity check.",
  teach: { changes: "Opens the identity check in your browser. The check runs with our verification partner; this app only reads its result." },
  order: 70,
  agentOfferable: false,
  progress: ({ s }) => {
    if (!s.signedIn) return kyc("unavailable", "Sign in to read your identity check.");
    switch (s.s2) {
      case "verified":
        return kyc("done", "Your identity is verified.");
      case "pending":
        return kyc("running", "Your check is in progress.");
      case "review":
        return kyc("running", "Your check is with a reviewer.");
      case "failed":
        return kyc("todo", "The check did not pass. You can try again.");
      case "none":
        return kyc("todo", "Not started.");
      default:
        return kyc("unavailable", "Your identity check status could not be read.");
    }
  },
  action: {
    kind: "run",
    label: "Start the identity check",
    run: async () => {
      store.onS2Start();
      store.startEntitlementPoll();
    },
  },
};

export const MEMBERSHIP_SOURCE = "your membership on your Citrate account (/userinfo tier and entitlement)";
const mem = at(MEMBERSHIP_SOURCE);

export const membershipCard: SetupCardDef = {
  id: "membership",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Account",
  title: "Membership",
  why: "Membership is optional. Settings › Billing shows the price and the terms.",
  teach: { changes: "Opens Settings › Billing. Nothing is charged from this card." },
  order: 80,
  agentOfferable: false,
  progress: ({ s }) => {
    if (!s.signedIn) return mem("unavailable", "Sign in to read your membership.");
    const link = walletLinked(s) ? " This device's wallet is linked to your identity." : " This device's wallet is not linked to your identity yet.";
    if (s.s3 === "paying") return mem("running", "Checkout opened. Waiting for the membership to show on your account." + link);
    if (s.tier !== "free" && s.entitlement !== "lapsed") return mem("done", (s.entitlement === "active" ? "Your membership is active." : "Your membership is active and due for renewal.") + link);
    if (s.entitlement === "lapsed" && s.tier !== "free") return mem("todo", "Your membership has lapsed." + link);
    return mem("todo", "You are on the free tier." + link);
  },
  action: { kind: "route", label: "Open billing", route: "settings/billing" },
};

export const GRANT_SOURCE = "the membership grant on chain 40204 (MembershipStakeVault and MemberBond reads)";
const grant = at(GRANT_SOURCE);
/** L3-WP06b: what decided the card on a network with no membership grant contract. */
export const NO_GRANT_SOURCE = `${BOOK_SOURCE} (it lists no MembershipStakeVault)`;
export const NO_GRANT_DETAIL = "This network has no membership bond grant, so there is nothing to read here.";

export const NODE_BOND_SOURCE = "the node bond on chain 40204 (NodeGrantPool bondOf of your member token, membership_node_grant_status)";
const nodeBond = at(NODE_BOND_SOURCE);

/**
 * UI-RECONCILE-066: the TOK1B bond card. Its status is the last node grant answer the app read
 * (Wallet, Node, overview and onboarding polls), worded by nodeGrantLine, the same row the Wallet
 * and Node pages show. Unknown is not "no bond".
 */
function makeNodeBondCard(): SetupCardDef {
  return {
    id: "bond-grant",
    setup: "first-run",
    ownerLane: "L3",
    eyebrow: "Account",
    title: "Node bond",
    why: "A node bond held in the node grant pool shows here once it is on chain. It is not purchased, and it is not an investment.",
    teach: { changes: "Opens Node › Status, which shows the bond. This card only reads the chain." },
    order: 85,
    requires: ["membership"],
    agentOfferable: false,
    progress: ({ slices }) => {
      const g = memberChainOf(slices).grant;
      if (!g) return nodeBond("unavailable", "Your node bond has not been read yet.");
      const read = g.read;
      if (read.kind !== "read" || !read.status.available) return nodeBond("unavailable", nodeGrantLine(read).note);
      const line = nodeGrantLine(read);
      return nodeBond(line.bonded ? "done" : "todo", `${line.value}. ${line.note}`);
    },
    action: { kind: "route", label: "Open Node status", route: "node/status" },
  };
}

/**
 * The bond-grant card for a network with these contracts. With the r1007 grant contracts it reads
 * `hasGrant`. On TOK1B (UI-RECONCILE-066) it is the node bond card above. With neither (L3-WP06b)
 * the read behind `hasGrant` has no contract to ask, so the card says the network has no such
 * grant and shows nothing from `hasGrant`.
 */
export function makeBondGrantCard(addresses: AddressBook = BUILD_BOOK): SetupCardDef {
  const onNetwork = bondGrantOnNetwork(addresses);
  if (!onNetwork && tok1bOnNetwork(addresses)) return makeNodeBondCard();
  return {
    id: "bond-grant",
    setup: "first-run",
    ownerLane: "L3",
    eyebrow: "Account",
    title: "Membership bond grant",
    why: onNetwork
      ? "A bond grant, when one is made, shows here once it is on chain. It is not purchased, and it is not an investment."
      : "The membership bond grant is not part of this network, so this card has nothing to show.",
    teach: { changes: onNetwork ? "Nothing. This card only reads the chain." : "Nothing. This card reads nothing on this network." },
    order: 85,
    requires: ["membership"],
    agentOfferable: false,
    progress: ({ s }) => {
      if (!onNetwork) return { status: "unavailable", detail: NO_GRANT_DETAIL, source: NO_GRANT_SOURCE, pct: null };
      if (Array.isArray(s.netUnread) && s.netUnread.includes("grant")) return grant("unavailable", "The grant has not been read on this network yet.");
      if (s.hasGrant === true) return grant("done", "Your bond grant is on chain.");
      if (s.hasGrant === false) return grant("todo", "No grant on chain yet.");
      return grant("unavailable", "The grant could not be read.");
    },
    action: { kind: "route", label: "Open billing", route: "settings/billing" },
  };
}

export const bondGrantCard: SetupCardDef = makeBondGrantCard();
