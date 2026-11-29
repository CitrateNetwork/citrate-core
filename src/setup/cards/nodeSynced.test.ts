// L3-WP05 card "node-synced": done only when the local node supervisor reports synced or
// validating. Source (Rule 7): node_status via Store.refreshNode (node, peers, nodeStatusAt) and
// the sync progress fold (syncProgress.ts). Zero peers reads "looking for peers", never an error.
import { describe, expect, it } from "vitest";
import { freshState, type AppState } from "../../shell/state";
import { nodeSyncedCard } from "./nodeSynced";

const ctx = (patch: Partial<AppState>) => ({ s: { ...freshState("p1"), ...patch } as AppState, slices: {}, now: 1_000 });
const at = { nodeStatusAt: 900 };

describe("node-synced card", () => {
  it("todo_when_source_empty", () => {
    const p = nodeSyncedCard.progress(ctx({ ...at, node: "off" }));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/not running/);
    expect(p.source).toMatch(/node_status/);
  });

  it("done_only_from_source", () => {
    expect(nodeSyncedCard.progress(ctx({ ...at, node: "synced", peers: 4 })).status).toBe("done");
    expect(nodeSyncedCard.progress(ctx({ ...at, node: "validating", peers: 4 })).status).toBe("done");
    for (const node of ["prov", "syncing", "stalled"] as const) {
      expect(nodeSyncedCard.progress(ctx({ ...at, node, peers: 4 })).status, node).toBe("running");
    }
    // A sync line that says "Synced" is not the node's own state: the card waits for node_status.
    const p = nodeSyncedCard.progress(ctx({ ...at, node: "syncing", peers: 4, syncProgress: { kind: "synced", local: 10, head: 10 } }));
    expect(p.status).toBe("running");
    expect(p.pct).toBeNull();
  });

  it("syncing_detail_is_the_sync_line_never_a_percent", () => {
    const p = nodeSyncedCard.progress(ctx({ ...at, node: "syncing", peers: 3, syncProgress: { kind: "syncing", local: 10, head: 1_210, behind: 1_200, phase: "estimating", rate: null, etaSec: null } }));
    expect(p.detail).toMatch(/blocks behind/);
    expect(p.detail).not.toMatch(/%/);
    expect(p.pct).toBeNull();
  });

  it("paused_is_todo_never_a_frozen_sync_line", () => {
    // The store stops polling while paused, so the last sync line would be stale.
    const p = nodeSyncedCard.progress(ctx({ ...at, node: "paused", peers: 0, syncProgress: { kind: "syncing", local: 1, head: 9, behind: 8, phase: "catching-up", rate: 1, etaSec: 8 } }));
    expect(p.status).toBe("todo");
    expect(p.detail).toBe("Sync is paused.");
  });

  it("zero_peers_says_looking_for_peers_not_error", () => {
    const p = nodeSyncedCard.progress(ctx({ ...at, node: "syncing", peers: 0 }));
    expect(p.status).toBe("running");
    expect(p.detail).toMatch(/Looking for peers/);
    expect(p.detail).not.toMatch(/error|fail/i);
  });

  it("unavailable_when_source_errors", () => {
    const p = nodeSyncedCard.progress(ctx({ ...at, node: "error" }));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/Node status/);
  });

  it("unread_status_is_not_a_stopped_node", () => {
    const p = nodeSyncedCard.progress(ctx({ nodeStatusAt: null, node: "off" }));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/not been read/);
  });

  it("revert_check_source_removed_reads_unavailable", () => {
    const s = { ...freshState("p1"), ...at } as Partial<AppState>;
    delete s.node;
    const p = nodeSyncedCard.progress({ s: s as AppState, slices: {}, now: 1_000 });
    expect(p.status).toBe("unavailable");
  });

  it("opens_node_status", () => {
    expect(nodeSyncedCard.action).toMatchObject({ kind: "route", route: "node/status" });
    expect(nodeSyncedCard.setup).toBe("first-run");
  });
});
