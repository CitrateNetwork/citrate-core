// node_status records the local sample time. A successful net_peerCount can be
// zero even when the node is healthy. A failed request has no count to display.
import type { AppState } from "../shell/state";
import { LOCAL_FRESH_MS, NO_PEERS_MS, syncLine } from "../shell/syncProgress";
import { hostOs } from "../agent/toolchainGuidance";
import { hasPeerCount, nodeWord, SYNC_UNKNOWN } from "./node/nodeWords";

type Sample = Pick<AppState, "node" | "nodeStatusAt" | "peers" | "peersRead" | "height" | "syncProgress"> &
  Partial<Pick<AppState, "nodeBlocked" | "nodeCrashLoop" | "nodeSyncState" | "peerTips">>;
export function dashboardReadings(s: Sample, now: number) {
  const running = ["syncing", "stalled", "synced", "validating"].includes(s.node);
  const age = s.nodeStatusAt == null ? null : now - s.nodeStatusAt;
  const stale = age != null && (age < 0 || age > LOCAL_FRESH_MS);
  const local = running && !stale && age != null && Number.isSafeInteger(s.height) && s.height > 0 ? s.height : null;
  const peers = local != null && hasPeerCount(s) ? s.peers : null;
  // The store's tracker expires old public heads on each local sample. Use
  // the same network disagreement and recovery rules as Node > Status.
  const p = s.syncProgress;
  const progress = p && p.kind !== "unknown" && p.local === local ? p : null;
  const phase = progress?.kind === "syncing" ? progress.phase : null;
  const status = nodeWord({
    node: s.node, blocked: s.nodeBlocked ?? null, compat: "unknown", os: hostOs(),
    localHeight: local ?? 0, publicHead: progress?.head ?? null,
    publicHeadAgeMs: progress && age != null ? age + (progress.headAgeMs ?? 0) : null, publicHeadError: !progress,
    peers: peers ?? 0, peersZeroForMs: peers === 0 && phase === "no-peers" ? NO_PEERS_MS : 0,
    localStillForMs: 0, nodeSyncState: s.nodeSyncState, peerTips: s.peerTips, crashLoop: s.nodeCrashLoop,
  });
  const sync = stale && running ? "Status unavailable"
    : status.tone === "bad" || status.tone === "warn" ? status.word
    : s.node === "off" ? "Node off" : s.node === "paused" ? "Paused"
    : local === null ? "Waiting for local height"
    : status.word === SYNC_UNKNOWN ? "Waiting for network head"
    : phase === "no-peers" && peers === null ? "Peer count unavailable"
    : progress?.kind === "syncing" && status.tone === "busy" ? syncLine(progress) : status.word;
  return { local, peers, sync, stale, healthy: local !== null && status.tone === "ok" && peers !== null && peers > 0 };
}
