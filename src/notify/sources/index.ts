// L3-WP15: L3's inbox sources. Importing this module registers them; each names its data source
// in its own file (Rule 7). Mentions/replies use the L4 group activity stream.
import { registerInboxSource } from "../inboxSlice";
import { agentPingSource } from "./agent";
import { approvalsSource } from "./approvals";
import { nodeAlertsSource } from "./node";
import { mentionsSource } from "./mentions";
import { setupSource } from "./setup";
import { agentSessionsSource } from "../../agent/sessions/inboxSource";

registerInboxSource(approvalsSource);
registerInboxSource(nodeAlertsSource);
registerInboxSource(setupSource);
registerInboxSource(agentPingSource);
registerInboxSource(mentionsSource);
// 0.6.2 (A-04): approvals waiting in agent sessions opened beside the main chat.
registerInboxSource(agentSessionsSource);
