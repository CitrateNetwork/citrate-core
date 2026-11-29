// =====================================================================
// citrate-core: L3's setup cards, set A (L3-WP05). Importing this module registers them.
// Each card names its data source in its own file (Rule 7). Cards whose source lane has not
// merged its predicate yet (control-level, agent-identity, connect-accounts, first-deploy,
// link-machine, train-together, agent-setup-check) are added as those sources land.
// =====================================================================
import { registerSetupCard } from "../registry";
import { agentVoiceCard } from "./agentVoice";
import { joinGroupCard } from "./joinGroup";
import { localModelCard } from "./localModel";
import { nodeSyncedCard } from "./nodeSynced";

export const L3_CARDS_A = [nodeSyncedCard, localModelCard, agentVoiceCard, joinGroupCard];

for (const def of L3_CARDS_A) registerSetupCard(def);

// L3-WP06 (owner sign-off 2026-11-29): the money-path cards, read-only status plus links.
import "./money";
