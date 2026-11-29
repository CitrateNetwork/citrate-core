// =====================================================================
// citrate-core: setup card "node-synced" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done only when the node supervisor reports synced or validating. Data source (Rule 7):
// node_status read by Store.refreshNode every 2 s (`node`, `peers`, `nodeStatusAt`), with the
// detail from the sync progress fold (syncProgress.ts `syncLine`: "N blocks behind", never a
// percentage, so `pct` stays null). A status not read yet is not a stopped node.
// =====================================================================
import { syncLine } from "../../shell/syncProgress";
import type { CardProgress, SetupCardDef } from "../types";

export const NODE_SYNCED_SOURCE = "node_status on this computer's node (supervisor and local RPC)";

const NODE_STATES = new Set(["off", "prov", "syncing", "synced", "paused", "validating", "stalled", "error"]);

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: NODE_SYNCED_SOURCE, pct: null });

export const nodeSyncedCard: SetupCardDef = {
  id: "node-synced",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Node",
  title: "Sync your node",
  why: "Your computer keeps its own copy of the network and checks it for itself.",
  teach: { changes: "The node downloads blocks and keeps running in the background on this computer." },
  order: 10,
  agentOfferable: true,
  progress: ({ s }) => {
    if (typeof s.node !== "string" || !NODE_STATES.has(s.node)) return at("unavailable", "The node status could not be read.");
    if (s.nodeStatusAt == null) return at("unavailable", "The node status has not been read yet.");
    switch (s.node) {
      case "synced":
      case "validating":
        return at("done", "Your node is in step with the network.");
      case "off":
        return at("todo", s.nodeIntent === "stopped" ? "The node is stopped. Start it from Node status." : "The node is not running yet.");
      case "paused":
        // The store stops polling while paused, so the last sync line would be stale.
        return at("todo", "Sync is paused.");
      case "error":
        return at("unavailable", "The node reported a problem. Node status shows what it said.");
      default:
        if (s.peers === 0) return at("running", "Looking for peers.");
        return at("running", s.syncProgress ? syncLine(s.syncProgress) : "Catching up with the network.");
    }
  },
  action: { kind: "route", label: "Open node status", route: "node/status" },
};
