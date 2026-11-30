// L3-WP15 inbox sources. approvals: every pending agent approval (agentSlice.approvals, the same
// list that badges Agent Work) is a sticky "waiting" item until it is decided. node: each sidecar
// alert (bridge.services.onAlert, Rust services alert watch) is an item at the alert's own time.
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { SidecarAlert } from "../bridge/domains/services";

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

describe("approvals source", () => {
  it("each_pending_approval_is_a_sticky_waiting_item_until_decided", async () => {
    const { agentSlice } = await import("../shell/slices/agent");
    const { approvalsSource } = await import("./sources/approvals");
    const { pushItems, inboxItems } = await import("./inboxSlice");
    const stop = approvalsSource.start((items) => pushItems("approvals", items));
    agentSlice.set({ approvals: [{ id: "a1", kind: "shell", summary: "Run npm test in the worktree" }] });
    const [it1] = inboxItems();
    expect(it1).toMatchObject({ id: "approvals:a1", kind: "waiting", sticky: true, sourceId: "approvals", title: "Your agent asks to run a command" });
    expect(it1.detail).toBe("Run npm test in the worktree");
    expect(it1.route).toBe("hermes/work");
    // The approval has no time of its own: the item keeps the time it was first seen.
    const first = it1.at;
    agentSlice.set({ approvals: [{ id: "a1", kind: "shell", summary: "Run npm test in the worktree" }, { id: "a2", kind: "chain", summary: "Sign a transaction to 0xabc" }] });
    expect(inboxItems().find((i) => i.id === "approvals:a1")?.at).toBe(first);
    // Decided: it leaves the inbox.
    agentSlice.set({ approvals: [{ id: "a2", kind: "chain", summary: "Sign a transaction to 0xabc" }] });
    expect(inboxItems().map((i) => i.id)).toEqual(["approvals:a2"]);
    stop();
    agentSlice.set({ approvals: [] });
    // Stopped: no more pushes.
    expect(inboxItems().map((i) => i.id)).toEqual(["approvals:a2"]);
  });

  it("long_summaries_are_cut_to_the_contract", async () => {
    const { agentSlice } = await import("../shell/slices/agent");
    const { approvalsSource } = await import("./sources/approvals");
    const { pushItems, inboxItems } = await import("./inboxSlice");
    approvalsSource.start((items) => pushItems("approvals", items));
    agentSlice.set({ approvals: [{ id: "a3", kind: "code", summary: "x".repeat(400) }] });
    expect(inboxItems()[0].detail.length).toBeLessThanOrEqual(180);
  });
});

describe("node source", () => {
  it("a_sidecar_alert_is_an_item_at_the_alert_time", async () => {
    const { bridge } = await import("../bridge");
    let cb: ((a: SidecarAlert) => void) | null = null;
    vi.spyOn(bridge.services, "onAlert").mockImplementation(async (f) => {
      cb = f;
      return () => {};
    });
    const { nodeAlertsSource } = await import("./sources/node");
    const { pushItems, inboxItems } = await import("./inboxSlice");
    nodeAlertsSource.start((items) => pushItems("node", items));
    await vi.waitFor(() => expect(cb).not.toBeNull());
    cb!({ id: "storage" as SidecarAlert["id"], label: "Storage", kind: "failed", reason: "exit 1", nextRetryAtUnixMs: null, atUnixMs: 5_000 });
    expect(inboxItems()[0]).toMatchObject({ id: "node:storage:5000", kind: "node", title: "Storage failed", at: 5_000, route: "node/services", sticky: false });
    expect(inboxItems()[0].detail).toBe("Storage failed (exit 1).");
  });

  it("a_build_without_alerts_adds_nothing", async () => {
    const { bridge } = await import("../bridge");
    vi.spyOn(bridge.services, "onAlert").mockRejectedValue(new Error("unavailable"));
    const { nodeAlertsSource } = await import("./sources/node");
    const { pushItems, inboxItems } = await import("./inboxSlice");
    const stop = nodeAlertsSource.start((items) => pushItems("node", items));
    await Promise.resolve();
    expect(inboxItems()).toEqual([]);
    stop();
  });
});

describe("registered sources", () => {
  it("importing_the_sources_registers_approvals_and_node", async () => {
    const { registeredInboxSources } = await import("./inboxSlice");
    await import("./sources");
    // L3-WP15c adds "setup" after them (setupSource.test.ts pins the full list).
    expect(registeredInboxSources().map((s) => s.id).slice(0, 2)).toEqual(["approvals", "node"]);
  });
});
