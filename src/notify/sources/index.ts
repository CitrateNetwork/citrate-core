// L3-WP15: L3's inbox sources. Importing this module registers them; each names its data source
// in its own file (Rule 7). Mentions/replies use the L4 group activity stream.
import { registerInboxSource } from "../inboxSlice";
import { agentPingSource } from "./agent";
import { approvalsSource } from "./approvals";
import { nodeAlertsSource } from "./node";
import { mentionsSource } from "./mentions";
import { setupSource } from "./setup";

registerInboxSource(approvalsSource);
registerInboxSource(nodeAlertsSource);
registerInboxSource(setupSource);
registerInboxSource(agentPingSource);
registerInboxSource(mentionsSource);
