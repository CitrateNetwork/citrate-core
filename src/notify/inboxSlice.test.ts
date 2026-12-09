// L3-WP15: the in-app inbox model. Items come only from registered sources (Rule 7); a waiting item
// stays until its source stops reporting it; time is the source's time; at most 500 items are
// kept, and the oldest non-sticky ones go first. Read state is kept on this device (ids only).
import { beforeEach, describe, expect, it, vi } from "vitest";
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

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

async function load() {
  return await import("./inboxSlice");
}

describe("inbox model", () => {
  it("dedupe_by_id", async () => {
    const m = await load();
    m.pushItems("node", [item("node", "a"), item("node", "a", { detail: "newer" })]);
    m.pushItems("node", [item("node", "a", { detail: "newest" })]);
    expect(m.inboxItems().map((i) => [i.id, i.detail])).toEqual([["node:a", "newest"]]);
  });

  it("sticky_waiting_items", async () => {
    const m = await load();
    const w = item("approvals", "x", { kind: "waiting", sticky: true, route: "hermes/work" });
    m.pushItems("approvals", [w]);
    m.markRead("approvals:x");
    // Read does not remove a waiting item.
    expect(m.inboxItems().map((i) => [i.id, i.read])).toEqual([["approvals:x", true]]);
    // Another push from the same source that still has it keeps it, read.
    m.pushItems("approvals", [w]);
    expect(m.inboxItems()[0].read).toBe(true);
    // The source stops reporting it (the approval was decided): it leaves the inbox.
    m.pushItems("approvals", []);
    expect(m.inboxItems()).toEqual([]);
  });

  it("a_push_never_resolves_another_sources_items", async () => {
    const m = await load();
    m.pushItems("approvals", [item("approvals", "x", { kind: "waiting", sticky: true })]);
    m.pushItems("node", []);
    expect(m.inboxItems()).toHaveLength(1);
    // A source's non-sticky items are history: a later push without them keeps them.
    m.pushItems("node", [item("node", "a")]);
    m.pushItems("node", [item("node", "b", { at: 2_000 })]);
    // Newest first; a tie in time orders by id.
    expect(m.inboxItems().map((i) => i.id)).toEqual(["node:b", "approvals:x", "node:a"]);
  });

  it("filters_all_waiting_mentions", async () => {
    const m = await load();
    m.pushItems("approvals", [item("approvals", "x", { kind: "waiting", sticky: true, at: 3 })]);
    m.pushItems("mentions", [item("mentions", "m", { kind: "mention", at: 2, route: "groups/chat" })]);
    m.pushItems("node", [item("node", "n", { at: 1 })]);
    expect(m.filterItems(m.inboxItems(), "all").map((i) => i.id)).toEqual(["approvals:x", "mentions:m", "node:n"]);
    expect(m.filterItems(m.inboxItems(), "waiting").map((i) => i.id)).toEqual(["approvals:x"]);
    expect(m.filterItems(m.inboxItems(), "mentions").map((i) => i.id)).toEqual(["mentions:m"]);
  });

  it("uses_source_time_not_receipt_time", async () => {
    const m = await load();
    vi.spyOn(Date, "now").mockReturnValue(9_999_999);
    m.pushItems("node", [item("node", "a", { at: 1_234 })]);
    expect(m.inboxItems()[0].at).toBe(1_234);
    vi.restoreAllMocks();
  });

  it("cap_500_items_oldest_non_sticky_dropped", async () => {
    const m = await load();
    m.pushItems("approvals", [item("approvals", "old", { kind: "waiting", sticky: true, at: 0 })]);
    m.pushItems("node", Array.from({ length: 505 }, (_, i) => item("node", String(i), { at: 10 + i })));
    const items = m.inboxItems();
    expect(items).toHaveLength(500);
    // The sticky item is kept although it is the oldest; 506 items, so the six oldest non-sticky go.
    expect(items.some((i) => i.id === "approvals:old")).toBe(true);
    for (const k of ["0", "1", "2", "3", "4", "5", "6"]) expect(items.some((i) => i.id === "node:" + k), k).toBe(k === "6");
  });

  it("refuses_items_that_break_the_contract", async () => {
    const m = await load();
    m.pushItems("node", [
      item("other", "a"), // id not scoped to the pushing source
      item("node", "b", { route: "no/such/route" }), // route does not resolve
      item("node", "c", { title: "x".repeat(65) }), // title over 64
      item("node", "d", { detail: "y".repeat(181) }), // detail over 180
      item("node", "e", { title: "<b>bold</b>" }), // markup
      item("node", "f", { at: Number.NaN }), // no real time
      item("node", "ok"),
    ]);
    expect(m.inboxItems().map((i) => i.id)).toEqual(["node:ok"]);
  });

  it("only_a_core_backed_source_posts_waiting_items", async () => {
    const m = await load();
    m.pushItems("agent", [
      item("agent", "w", { kind: "waiting", sticky: true }), // an agent ping can never wait on you
      item("agent", "s", { kind: "agent", sticky: true }), // sticky without waiting
      item("agent", "k", { kind: "urgent" as InboxItem["kind"] }), // not an InboxKind
      item("agent", "b", { sticky: "yes" as unknown as boolean }),
      item("agent", "ok", { kind: "agent" }),
    ]);
    expect(m.inboxItems().map((i) => i.id)).toEqual(["agent:ok"]);
    m.pushItems("approvals", [item("approvals", "nw", { kind: "waiting", sticky: false })]);
    expect(m.inboxItems().map((i) => i.id)).toEqual(["agent:ok"]);
  });

  it("sticky_items_are_capped_per_source", async () => {
    const m = await load();
    m.pushItems("approvals", Array.from({ length: m.MAX_STICKY_PER_SOURCE + 20 }, (_, i) => item("approvals", String(i), { kind: "waiting", sticky: true })));
    expect(m.inboxItems()).toHaveLength(m.MAX_STICKY_PER_SOURCE);
  });

  it("routes_must_be_real_routes_not_object_keys", async () => {
    const m = await load();
    m.pushItems("node", [item("node", "a", { route: "constructor" }), item("node", "b", { route: "toString" }), item("node", "c", { route: "https://example.org" })]);
    expect(m.inboxItems()).toEqual([]);
  });

  it("source_ids_cannot_overlap", async () => {
    const m = await load();
    expect(() => m.registerInboxSource({ id: "node:x", start: () => () => {} })).toThrow(/no ":"/);
  });

  it("read_state_is_kept_on_this_device_ids_only", async () => {
    // L3-WP15b: still ids only, now kept for the same signed-in identity (opaque subject).
    const m = await load();
    m.scopeInboxToIdentity("sub:member-a");
    m.pushItems("mentions", [item("mentions", "m", { kind: "mention", title: "Ada: see the round", route: "groups/chat" })]);
    m.markRead("mentions:m");
    const saved = localStorage.getItem("citrate-core.v60.l3.inbox") ?? "";
    expect(JSON.parse(saved)).toEqual({ readIds: ["mentions:m"], identityScope: "sub:member-a" });
    // No title, detail or other content is written to storage (privacy).
    expect(saved).not.toContain("Ada");
    vi.resetModules();
    const again = await load();
    again.scopeInboxToIdentity("sub:member-a");
    again.pushItems("mentions", [item("mentions", "m", { kind: "mention", route: "groups/chat" })]);
    expect(again.inboxItems()[0].read).toBe(true);
  });

  it("counts_unread_and_waiting", async () => {
    const m = await load();
    m.pushItems("approvals", [item("approvals", "x", { kind: "waiting", sticky: true })]);
    m.pushItems("node", [item("node", "a"), item("node", "b")]);
    m.markRead("node:a");
    expect(m.inboxCounts(m.inboxItems())).toEqual({ unread: 2, waiting: 1 });
    m.markAllRead();
    expect(m.inboxCounts(m.inboxItems())).toEqual({ unread: 0, waiting: 1 });
  });

  it("register_and_start_each_source_once", async () => {
    const m = await load();
    const start = vi.fn(() => () => {});
    m.registerInboxSource({ id: "probe", start });
    expect(() => m.registerInboxSource({ id: "probe", start })).toThrow(/already registered/);
    m.startInbox();
    m.startInbox();
    expect(start).toHaveBeenCalledTimes(1);
  });
});
