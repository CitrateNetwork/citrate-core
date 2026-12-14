// =====================================================================
// citrate-core: money-path setup card "activate-validator" (L3-WP06, owner sign-off 2026-11-29)
//
// Read-only status (owner constraint). Data source (Rule 7): `activation`, the activation read
// over MembershipStakeVault, MemberBond and ValidatorRegistry (bridge node activation status,
// store refresh), worded by activationPhase / validatorState (src/onboarding/activateValidator.ts,
// unchanged). The action opens Node Status, where the existing validator card's button opens the
// Signature Ceremony; this card never signs and never starts the transaction.
// =====================================================================
import { activationPhase, validatorState } from "../../../onboarding/activateValidator";
import { walletLinked } from "../../../shell/actions/l3/membership";
import type { CardProgress, SetupCardDef } from "../../types";

export const VALIDATOR_SOURCE = "MembershipStakeVault, MemberBond and ValidatorRegistry reads on chain 40204";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: VALIDATOR_SOURCE, pct: null });

export const activateValidatorCard: SetupCardDef = {
  id: "activate-validator",
  setup: "network",
  ownerLane: "L3",
  eyebrow: "Node",
  title: "Activate your validator",
  why: "Activation needs a bond grant on chain. Node › Status shows what is still needed.",
  teach: { changes: "Opens Node › Status. Activating there is one transaction you approve in the Signature Ceremony." },
  order: 90,
  requires: ["bond-grant"],
  agentOfferable: false,
  progress: ({ s }) => {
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
