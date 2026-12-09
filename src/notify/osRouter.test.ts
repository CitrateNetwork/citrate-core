// L3-WP14c: inbox items that should reach the OS do. The waiting set (an agent approval, later the
// ceremony queue) goes to core, which coalesces it into one notification per growth and names no
// item; a new node alert is posted once in category node. Core decides whether anything shows
// (the member's choices, the OS permission, the window in front). Agent pings are routed in Rust
// already (notify_member), so this router never posts them, nor mentions or setup items.
import { describe, expect, it, vi } from "vitest";
import { createOsRouter } from "./osRouter";
import type { InboxItem } from "./types";

const item = (sourceId: string, key: string, patch: Partial<InboxItem> = {}): InboxItem => ({
  id: `${sourceId}:${key}`,
  kind: "node",
  title: "Storage failed",
  detail: "Storage failed (exit 1).",
  at: 1_000,
  route: "node/services",
  sourceId,
  sticky: false,
  read: false,
  ...patch,
});
const waiting = (key: string) => item("approvals", key, { kind: "waiting", sticky: true, route: "hermes/work", title: "Your agent asks to run a command" });

function notify() {
  return {
    post: vi.fn(async () => ({ kind: "shown" as const })),
    waiting: vi.fn(async () => null),
  };
}

describe("L3-WP14c OS router", () => {
  it("sends_the_waiting_set_to_core_once_per_change_sorted", () => {
    const n = notify();
    const route = createOsRouter(n);
    route([waiting("b"), waiting("a"), item("node", "x")]);
    route([waiting("a"), waiting("b"), item("node", "x")]);
    expect(n.waiting).toHaveBeenCalledTimes(1);
    expect(n.waiting).toHaveBeenLastCalledWith(["approvals:a", "approvals:b"]);
    route([waiting("a")]);
    expect(n.waiting).toHaveBeenCalledTimes(2);
    expect(n.waiting).toHaveBeenLastCalledWith(["approvals:a"]);
  });

  it("posts_a_new_node_alert_once_and_never_replays_what_was_there_at_start", () => {
    const n = notify();
    const route = createOsRouter(n);
    route([item("node", "old")]);
    expect(n.post).not.toHaveBeenCalled();
    route([item("node", "new", { at: 2_000 }), item("node", "old")]);
    route([item("node", "new", { at: 2_000 }), item("node", "old")]);
    expect(n.post).toHaveBeenCalledTimes(1);
    expect(n.post).toHaveBeenCalledWith({ category: "node", title: "Storage failed", body: "Storage failed (exit 1).", route: "node/services", itemId: "node:new" });
  });

  it("a_read_node_alert_is_not_posted", () => {
    const n = notify();
    const route = createOsRouter(n);
    route([]);
    route([item("node", "r", { read: true })]);
    expect(n.post).not.toHaveBeenCalled();
  });

  it("never_posts_agent_pings_mentions_setup_or_waiting_items_itself", () => {
    const n = notify();
    const route = createOsRouter(n);
    route([]);
    route([
      item("agent", "p", { kind: "agent", route: "agent/chat" }),
      item("mentions", "m", { kind: "mention", route: "groups" }),
      item("setup", "s", { kind: "setup", route: "settings" }),
      waiting("w"),
    ]);
    expect(n.post).not.toHaveBeenCalled();
    expect(n.waiting).toHaveBeenCalledWith(["approvals:w"]);
  });

  it("drops_ids_core_would_refuse_and_survives_a_failing_backend", async () => {
    const n = notify();
    n.waiting.mockRejectedValue(new Error("no backend"));
    n.post.mockRejectedValue(new Error("no backend"));
    const route = createOsRouter(n);
    route([]);
    expect(() => route([waiting("ok"), waiting("has space"), item("node", "z")])).not.toThrow();
    expect(n.waiting).toHaveBeenCalledWith(["approvals:ok"]);
    await Promise.resolve();
  });
});
