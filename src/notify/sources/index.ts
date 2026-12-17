// L3-WP15: L3's inbox sources. Importing this module registers them; each names its data source
// in its own file (Rule 7). Mentions/replies use the L4 group activity stream.
// L3-WP15e: the Train together round ping is L8's source (src/fl/trainTogetherPings.ts, which names
// its reads); L3 registers it here, after its own. It is inbox only: a "done" item, never an OS post.
import { registerInboxSource } from "../inboxSlice";
import { agentPingSource } from "./agent";
import { approvalsSource } from "./approvals";
import { nodeAlertsSource } from "./node";
import { mentionsSource } from "./mentions";
import { setupSource } from "./setup";
import { trainTogetherPingsSource } from "../../fl/trainTogetherPings";
import { agentSessionsSource } from "../../agent/sessions/inboxSource";
import { agentCardsSource } from "./agentCards";

registerInboxSource(approvalsSource);
registerInboxSource(nodeAlertsSource);
registerInboxSource(setupSource);
registerInboxSource(agentPingSource);
registerInboxSource(mentionsSource);
registerInboxSource(trainTogetherPingsSource);
// 0.6.2 (A-04): approvals waiting in agent sessions opened beside the main chat.
registerInboxSource(agentSessionsSource);
// 0.6.3 (AI-6, owner D6): every agent approval card core holds open (the run waits on it with no
// deadline); a growing set is one OS notification through the router.
registerInboxSource(agentCardsSource);
