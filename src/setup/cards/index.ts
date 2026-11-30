// =====================================================================
// citrate-core: L3's setup cards, set A (L3-WP05). Importing this module registers them.
// Each card names its data source in its own file (Rule 7). Cards whose source lane has not
// merged its predicate yet (agent-identity, connect-accounts, first-deploy, link-machine,
// train-together) are added as those sources land.
// =====================================================================
import { registerSetupCard } from "../registry";
import { agentSetupCheckCard } from "./agentSetupCheck";
import { agentVoiceCard } from "./agentVoice";
import { controlLevelCard, refreshControlLevel } from "./controlLevel";
import { joinGroupCard } from "./joinGroup";
import { localModelCard } from "./localModel";
import { nodeSyncedCard } from "./nodeSynced";
// L3-WP06 (owner sign-off 2026-11-29): the money-path cards, read-only status plus links.
import "./money";

export const L3_CARDS_A = [controlLevelCard, nodeSyncedCard, localModelCard, agentVoiceCard, agentSetupCheckCard, joinGroupCard];

for (const def of L3_CARDS_A) registerSetupCard(def);

/** Read the card sources that live outside AppState into their slices (App.tsx, when the shell
 *  mounts). The store already polls the others (node status, model status, groups). */
export function refreshCardSources(): void {
  void refreshControlLevel();
}
