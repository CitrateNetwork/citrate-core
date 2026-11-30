// L3-WP15: L3's inbox sources. Importing this module registers them; each names its data source
// in its own file (Rule 7). Mentions (L4 groupAlerts) come next.
import { registerInboxSource } from "../inboxSlice";
import { approvalsSource } from "./approvals";
import { nodeAlertsSource } from "./node";
import { setupSource } from "./setup";

registerInboxSource(approvalsSource);
registerInboxSource(nodeAlertsSource);
registerInboxSource(setupSource);
