// L3-WP15: L3's inbox sources. Importing this module registers them; each names its data source
// in its own file (Rule 7). Mentions/replies use the L4 group activity stream.
// L3-WP15e: the Train together round ping is L8's source (src/fl/trainTogetherPings.ts, which names
// its reads); L3 registers it here, last. It is inbox only: a "done" item, never an OS post.
import { registerInboxSource } from "../inboxSlice";
import { agentPingSource } from "./agent";
import { approvalsSource } from "./approvals";
import { nodeAlertsSource } from "./node";
import { mentionsSource } from "./mentions";
import { setupSource } from "./setup";
import { trainTogetherPingsSource } from "../../fl/trainTogetherPings";

registerInboxSource(approvalsSource);
registerInboxSource(nodeAlertsSource);
registerInboxSource(setupSource);
registerInboxSource(agentPingSource);
registerInboxSource(mentionsSource);
registerInboxSource(trainTogetherPingsSource);
