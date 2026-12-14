// =====================================================================
// citrate-core: the header sync chip (L3-WP11). The same line the sidebar shows, from the same
// source (Rule 7): the supervisor's node state (`node`, `height`) and the measured sync progress
// (`syncLine(syncProgress)`, src/shell/syncProgress.ts: this node's height against the network
// head, no percentage). A height that was not read shows as a dash, never 0. Opens Node Status.
// =====================================================================
import type { AppState } from "./state";
import { nodeLabel } from "./state";
import { SYNC_SOURCE, syncLine } from "./syncProgress";

const DOT: Record<string, string> = {
  off: "var(--tx-3)",
  prov: "#ffbd10",
  syncing: "#ffbd10",
  synced: "#8ecc09",
  paused: "#ffbd10",
  validating: "#8ecc09",
  stalled: "#e8843c",
  error: "#dd7259",
};

/** The chip's words: the sidebar's node line (Sidebar.tsx sideNodeText). */
export function syncChipText(s: Pick<AppState, "node" | "height" | "syncProgress">): string {
  if (s.node === "off") return "node off";
  if (s.node === "syncing") return syncLine(s.syncProgress);
  return nodeLabel(s.node) + " · " + (s.height > 0 ? Math.round(s.height).toLocaleString("en-US") : "—");
}

export function SyncChip({ s, go }: { s: AppState; go: (route: string) => void }) {
  const text = syncChipText(s);
  return (
    <button type="button" className="btn btn-ghost btn-sm mono tabular" title={SYNC_SOURCE} aria-label={`Node: ${text}. Open Node status`} onClick={() => go("node/status")} style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 10.5, borderRadius: 999 }}>
      <span aria-hidden style={{ width: 7, height: 7, borderRadius: 999, background: DOT[s.node] ?? "var(--tx-3)", flexShrink: 0 }} />
      {text}
    </button>
  );
}
