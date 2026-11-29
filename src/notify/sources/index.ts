// L3-WP15: L3's inbox sources. Importing this module registers them; each names its data source
// in its own file (Rule 7). Mentions (L4 groupAlerts) and setup (card done and offers) come next.
import { registerInboxSource } from "../inboxSlice";
import { approvalsSource } from "./approvals";
import { nodeAlertsSource } from "./node";

registerInboxSource(approvalsSource);
registerInboxSource(nodeAlertsSource);
