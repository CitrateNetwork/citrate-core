// =====================================================================
// citrate-core: setup card "train-together" (L8-WP11a; L3 card framework, lanes/L3 section 3.1)
//
// Todo when Citrate's public round is listed; unavailable otherwise, with the plain reason. Never
// done here: joining a round is a later receipt (L8-WP18). Data source (Rule 7): the
// l8.trainTogether slice only (fl_together_rounds), read from the card's snapshot, so progress is
// pure. The action opens the Train together view. L3 registers this card (registerSetupCard);
// importing this module registers the slice it reads.
// =====================================================================
import type { CardProgress, SetupCardDef } from "../../setup/types";
import { TT } from "./copy";
import { publicRound, readTrainTogether } from "./trainTogetherSlice";

/** Groups > Train together (core #1047): RoundsRoute renders its root as groups/rounds, with this view on top. */
export const TRAIN_TOGETHER_ROUTE = "groups/train";
export const TRAIN_TOGETHER_CARD_SOURCE = "fl_together_rounds, as last read by Train together (slice l8.trainTogether)";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: TRAIN_TOGETHER_CARD_SOURCE, pct: null });

export const trainTogetherCard: SetupCardDef = {
  id: "train-together",
  setup: "train",
  ownerLane: "L8",
  eyebrow: "Groups",
  title: "Train together",
  why: "Help train a shared model with people on this network.",
  teach: { changes: "Opening it reads the round list from this network's coordinator. It does not join a round." },
  order: 10,
  agentOfferable: true,
  progress: ({ slices }) => {
    const r = readTrainTogether(slices)?.rounds;
    if (!r) return at("unavailable", "The round list could not be read here.");
    if (r.status === "notRead" || r.status === "loading") return at("unavailable", "The round list has not been read yet. Open Train together to check.");
    if (r.status === "failed") return at("unavailable", `The round list could not be read: ${r.reason.replace(/\.+$/, "")}.`);
    const v = r.value;
    switch (v.state) {
      case "listed":
        return publicRound(v) ? at("todo", "Citrate's public round is listed on this network.") : at("unavailable", "No public round is open on this network yet.");
      case "notPublished":
        return at("unavailable", TT.notPublished);
      case "networkNotReady":
        return at("unavailable", "This network is not ready yet.");
      case "unreachable":
        return at("unavailable", "This network's coordinator did not answer.");
      case "notTrusted":
        return at("unavailable", TT.notTrusted);
      default:
        return at("unavailable", "The round list could not be read here.");
    }
  },
  action: { kind: "route", label: "Open Train together", route: TRAIN_TOGETHER_ROUTE },
};
