// =====================================================================
// citrate-core: L3's setup cards, set A (L3-WP05). Importing this module registers them.
// Each card names its data source in its own file (Rule 7). Cards whose source lane has not
// merged its predicate yet (agent-identity, connect-accounts, first-deploy) are added as those
// sources land. Train together is L8's card (L8-WP18a, core #1395); L3 mounts it.
// =====================================================================
import { registerSetupCard } from "../registry";
import { agentSetupCheckCard } from "./agentSetupCheck";
import { agentVoiceCard } from "./agentVoice";
// 0.6.4: the one-time suggestion of Auto for safe actions to members who answered before it.
import { autoSafeCard, refreshAutoSafe } from "./autoSafe";
import { controlLevelCard, controlLevelSlice, refreshControlLevel } from "./controlLevel";
import { joinGroupCard } from "./joinGroup";
import { linkMachineCard, refreshLinkMachine } from "./linkMachine";
import { localModelCard } from "./localModel";
import { nodeSyncedCard } from "./nodeSynced";
// L3-WP06 (owner sign-off 2026-11-29): the money-path cards, read-only status plus links.
import "./money";
import { refreshTrainTogetherCard, trainTogetherCard } from "../../fl/trainTogetherCard";

export const L3_CARDS_A = [controlLevelCard, autoSafeCard, nodeSyncedCard, localModelCard, agentVoiceCard, agentSetupCheckCard, linkMachineCard, joinGroupCard];

for (const def of L3_CARDS_A) registerSetupCard(def);
registerSetupCard(trainTogetherCard);

/** Read the card sources that live outside AppState into their slices (App.tsx, when the shell
 *  mounts). The store already polls the others (node status, model status, groups). */
export function refreshCardSources(): void {
  // 0.6.4: the Auto for safe actions card reads the default level the control level card just read.
  void refreshControlLevel().then(() =>
    refreshAutoSafe(Date.now(), async () => {
      const v = controlLevelSlice.get().view;
      if (!v) throw new Error("the control level could not be read");
      return v;
    }),
  );
  void refreshLinkMachine();
  void refreshTrainTogetherCard();
}
