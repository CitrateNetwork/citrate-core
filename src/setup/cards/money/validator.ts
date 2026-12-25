// =====================================================================
// citrate-core: money-path setup card "activate-validator" (L3-WP06, owner sign-off 2026-11-29)
//
// Read-only status (owner constraint). Data source (Rule 7): `activation`, the activation read
// over MembershipStakeVault, MemberBond and ValidatorRegistry (bridge node activation status,
// store refresh), worded by activationPhase / validatorState (src/onboarding/activateValidator.ts,
// unchanged). The action opens Node Status, where the existing validator card's button opens the
// Signature Ceremony; this card never signs and never starts the transaction.
// On a TOK1B network (UI-RECONCILE-066, ./network.ts tok1bOnNetwork) the card is producer
// enrollment: the last `node_enroll_status` answer (MemberSBTv2, ValidatorRegistryV2 and this
// node's producer key), slice l0.memberChain, with Core's own sentence. Its action asks the
// existing enrollment driver (shell/nodeEnroll.ts enrollNodeIfReady) for the next step, which
// opens the wallet review for the member to approve; this card never signs.
// On a book with neither (L3-WP06b) there is no activation this app can start, and the card says so.
// =====================================================================
import { activationPhase, validatorState } from "../../../onboarding/activateValidator";
import { walletLinked } from "../../../shell/actions/l3/membership";
import type { CardProgress, SetupCardDef } from "../../types";
import { BOOK_SOURCE, BUILD_BOOK, activationOnNetwork, tok1bOnNetwork, type AddressBook } from "./network";
import { memberChainOf } from "../../../wallet/memberChain";
import { nodeEnrollment, type EnrollStatus } from "../../../shell/nodeEnroll";

export const VALIDATOR_SOURCE = "MembershipStakeVault, MemberBond and ValidatorRegistry reads on chain 40204";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: VALIDATOR_SOURCE, pct: null });

/** L3-WP06b: what decided the card on a network with no activation this app can start. */
export const NO_ACTIVATION_SOURCE = `${BOOK_SOURCE} (it lists no MembershipStakeVault and v1 ValidatorRegistry pair)`;
export const NO_ACTIVATION_DETAIL = "Validator activation is not available on this network in this version of the app.";

export const ENROLL_SOURCE = "MemberSBTv2 and ValidatorRegistryV2 reads on chain 40204 and this node's producer key (node_enroll_status)";

/**
 * The card status for an enrollment state: done once enrolled, todo when an approval is next (Core
 * names the step), running while Core or the network is still preparing, unavailable off TOK1B,
 * and blocked for every state the member cannot clear from this card (no live membership yet, or
 * the node or keys belong to another membership). Core's sentence says which.
 */
function enrollCardStatus(e: EnrollStatus): CardProgress["status"] {
  if (e.state === "enrolled") return "done";
  if (e.step) return "todo";
  if (e.state === "node-key-missing" || e.state === "network-not-open") return "running";
  if (e.state === "not-this-network") return "unavailable";
  return "blocked";
}

/** UI-RECONCILE-066: the TOK1B card, producer enrollment from node_enroll_status. */
function makeEnrollNodeCard(): SetupCardDef {
  return {
    id: "activate-validator",
    setup: "network",
    ownerLane: "L3",
    eyebrow: "Node",
    title: "Enroll your node",
    why: "Link your node to your membership so it can propose blocks when synced.",
    teach: { changes: "Opens the wallet review for the next enrollment step. Nothing is sent until you approve it there." },
    order: 90,
    agentOfferable: false,
    progress: ({ slices }) => {
      const e = memberChainOf(slices).enroll;
      if (!e) return { status: "unavailable", detail: "Your node's enrollment has not been read yet.", source: ENROLL_SOURCE, pct: null };
      const status = enrollCardStatus(e.status);
      return { status, detail: e.status.state === "enrolled" ? "This node is enrolled. Open Node status to check production and recent blocks." : e.status.sentence, source: ENROLL_SOURCE, pct: null };
    },
    action: {
      kind: "run",
      label: "Continue enrollment",
      run: async () => {
        await nodeEnrollment()?.enrollNodeIfReady();
      },
    },
  };
}

/**
 * The activate-validator card for a network with these contracts. Activation here is
 * MemberBond.activate into the v1 ValidatorRegistry; on a book without those (L3-WP06b) nothing in
 * this app can start it, so the card says that and never reads "ready" or sends the member to a
 * button that cannot succeed.
 */
export function makeActivateValidatorCard(addresses: AddressBook = BUILD_BOOK): SetupCardDef {
  const onNetwork = activationOnNetwork(addresses);
  if (!onNetwork && tok1bOnNetwork(addresses)) return makeEnrollNodeCard();
  return {
    id: "activate-validator",
    setup: "network",
    ownerLane: "L3",
    eyebrow: "Node",
    title: "Activate your validator",
    why: onNetwork ? "Activation needs a bond grant on chain. Node › Status shows what is still needed." : NO_ACTIVATION_DETAIL,
    teach: {
      changes: onNetwork
        ? "Opens Node › Status. Activating there is one transaction you approve in the Signature Ceremony."
        : "Nothing. This card cannot start an activation on this network.",
    },
    order: 90,
    requires: ["bond-grant"],
    agentOfferable: false,
    progress: ({ s }) => {
      if (!onNetwork) return { status: "unavailable", detail: NO_ACTIVATION_DETAIL, source: NO_ACTIVATION_SOURCE, pct: null };
      const st = s.activation ?? null;
      if (!st) return at("unavailable", "Your validator status has not been read yet.");
      const phase = activationPhase(st, walletLinked(s));
      const word = validatorState(st).word ?? "Not read yet";
      switch (phase) {
        case "active":
        case "registered":
          return at("done", `${word}.`);
        case "pending":
          return at("running", "The activation transaction is waiting to be included.");
        case "reading":
          return at("unavailable", "Your validator status has not been read yet.");
        case "ready":
          return at("todo", "Ready to activate on Node › Status.");
        case "failed":
          return at("todo", "The activation transaction failed. Node › Status shows why.");
        case "blocked":
          return at("todo", `${word}. Node › Status lists what is still needed.`);
        default:
          return at("todo", `${word}.`);
      }
    },
    action: { kind: "route", label: "Open Node status", route: "node/status" },
  };
}

export const activateValidatorCard: SetupCardDef = makeActivateValidatorCard();
