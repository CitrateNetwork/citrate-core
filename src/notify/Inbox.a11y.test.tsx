// L3-WP15: the inbox panel and its bell (design board 08). A list with real list semantics, a
// filter for all, waiting and mentions, keyboard reachable rows that open the surface where the
// member acts, and a polite live region that announces new waiting items. The bell counts unread
// items and says how many wait on the member.
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import type { InboxItem } from "./types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const item = (sourceId: string, key: string, patch: Partial<InboxItem> = {}): InboxItem => ({
  id: `${sourceId}:${key}`, kind: "node", title: "Storage failed", detail: "Storage failed (exit 1).", at: 1_000, route: "node/services", sourceId, sticky: false, read: false, ...patch,
});
const go = vi.fn();

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  go.mockReset();
});
afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
});

async function load() {
  const m = await import("./inboxSlice");
  const { Inbox } = await import("./Inbox");
  const { InboxBell } = await import("./InboxBell");
  m.pushItems("approvals", [item("approvals", "x", { kind: "waiting", sticky: true, title: "Your agent asks to run a command", route: "hermes/work", at: 3_000 })]);
  m.pushItems("node", [item("node", "n", { at: 2_000 })]);
  return { m, Inbox, InboxBell };
}

describe("Inbox", () => {
  it("lists_items_newest_first_with_list_semantics_and_no_axe_violations", async () => {
    const { Inbox } = await load();
    const h = mount(<Inbox go={go} />);
    const rows = [...h.host.querySelectorAll('ul[aria-label="Inbox items"] > li')];
    expect(rows.map((r) => r.querySelector("button")?.textContent)).toEqual([expect.stringContaining("Your agent asks to run a command"), expect.stringContaining("Storage failed")]);
    expect(await axeFindings(h.host)).toEqual([]);
  });

  it("filter_waiting_shows_only_waiting_items", async () => {
    const { Inbox } = await load();
    const h = mount(<Inbox go={go} />);
    const waiting = [...h.host.querySelectorAll<HTMLButtonElement>("button[aria-pressed]")].find((b) => b.textContent?.startsWith("Waiting on you"));
    act(() => waiting?.click());
    expect(waiting?.getAttribute("aria-pressed")).toBe("true");
    expect(h.host.querySelectorAll('ul[aria-label="Inbox items"] > li')).toHaveLength(1);
  });

  it("a_row_opens_its_route_and_marks_it_read_without_removing_a_waiting_item", async () => {
    const { m, Inbox } = await load();
    const h = mount(<Inbox go={go} />);
    const first = h.host.querySelector<HTMLButtonElement>('ul[aria-label="Inbox items"] > li button');
    act(() => first?.click());
    expect(go).toHaveBeenCalledWith("hermes/work");
    expect(m.inboxItems().find((i) => i.id === "approvals:x")).toMatchObject({ read: true });
  });

  it("empty_inbox_says_so", async () => {
    const { Inbox } = await import("./Inbox");
    const h = mount(<Inbox go={go} />);
    expect(h.host.textContent).toContain("Nothing here yet.");
  });

  it("announces_new_waiting_items_politely_while_the_panel_is_closed", async () => {
    // The bell runs the real approvals source: drive it through agentSlice.
    const { agentSlice } = await import("../shell/slices/agent");
    agentSlice.set({ approvals: [{ id: "x", kind: "shell", summary: "Run npm test" }] });
    const { InboxBell } = await import("./InboxBell");
    const h = mount(<InboxBell go={go} />);
    expect(h.host.querySelector('ul[aria-label="Inbox items"]')).toBeNull();
    const live = h.host.querySelector('[aria-live="polite"]');
    // The approval already waiting when the bell starts is announced once.
    expect(live?.textContent).toBe("1 new item waiting on you.");
    act(() => agentSlice.set({ approvals: [{ id: "x", kind: "shell", summary: "Run npm test" }, { id: "y", kind: "code", summary: "Edit a file" }] }));
    expect(live?.textContent).toBe("1 new item waiting on you.");
    act(() => agentSlice.set({ approvals: [] }));
  });
});

describe("InboxBell", () => {
  it("reports only the waiting count to the tray and opens from its menu event", async () => {
    const { bridge } = await import("../bridge");
    const sent = vi.spyOn(bridge.notify, "traySetWaiting").mockResolvedValue(undefined);
    let openFromTray: (() => void) | undefined;
    const off = vi.fn();
    const subscribe = vi.spyOn(bridge.notify, "onTrayOpenInbox").mockImplementation(async (cb) => {
      openFromTray = cb;
      return off;
    });
    const { agentSlice } = await import("../shell/slices/agent");
    agentSlice.set({ approvals: [{ id: "x", kind: "shell", summary: "Run npm test" }] });
    const { InboxBell } = await import("./InboxBell");
    const h = mount(<InboxBell go={go} />);
    await act(async () => { await Promise.resolve(); });
    expect(sent).toHaveBeenLastCalledWith(1);
    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(h.host.querySelector('ul[aria-label="Inbox items"]')).toBeNull();
    act(() => openFromTray?.());
    expect(h.host.querySelector('ul[aria-label="Inbox items"]')).not.toBeNull();
    act(() => agentSlice.set({ approvals: [] }));
    expect(sent).toHaveBeenLastCalledWith(0);
    cleanupMounted();
    expect(off).toHaveBeenCalledTimes(1);
  }, 15_000);
  it("keeps the bell usable if the tray listener cannot subscribe", async () => {
    const { bridge } = await import("../bridge");
    vi.spyOn(bridge.notify, "onTrayOpenInbox").mockRejectedValue(new Error("tray listener unavailable"));
    const { InboxBell } = await import("./InboxBell");
    const h = mount(<InboxBell go={go} />);
    await act(async () => { await Promise.resolve(); });
    act(() => h.host.querySelector<HTMLButtonElement>("button[aria-expanded]")?.click());
    expect(h.host.querySelector('section[aria-label="Inbox"]')).not.toBeNull();
  }, 15_000);

  it("panel_sits_below_every_scrim", async () => {
    const { InboxBell } = await load();
    const h = mount(<InboxBell go={go} />);
    act(() => h.host.querySelector<HTMLButtonElement>("button[aria-expanded]")?.click());
    const panel = h.host.querySelector<HTMLElement>("[id]:has(> section[aria-label='Inbox'])") ?? h.host.querySelector<HTMLElement>("section[aria-label='Inbox']")?.parentElement;
    expect(Number(panel?.style.zIndex)).toBeLessThan(50);
  });

  it("counts_unread_and_opens_the_inbox", async () => {
    // The bell starts the real sources: the waiting item comes from a pending approval.
    const { agentSlice } = await import("../shell/slices/agent");
    agentSlice.set({ approvals: [{ id: "x", kind: "shell", summary: "Run npm test" }] });
    const { m, InboxBell } = await load();
    const h = mount(<InboxBell go={go} />);
    const bell = h.host.querySelector<HTMLButtonElement>("button[aria-expanded]");
    expect(bell?.getAttribute("aria-label")).toBe("Inbox, 2 unread, 1 waiting on you");
    act(() => bell?.click());
    expect(h.host.querySelector('ul[aria-label="Inbox items"]')).not.toBeNull();
    act(() => m.markAllRead());
    expect(bell?.getAttribute("aria-label")).toBe("Inbox, 0 unread, 1 waiting on you");
    expect(await axeFindings(h.host)).toEqual([]);
    act(() => agentSlice.set({ approvals: [] }));
    expect(bell?.getAttribute("aria-label")).toBe("Inbox, 0 unread, 0 waiting on you");
  });
});

it("UI-01: a mention opens its own thread, and a stale group never falls back to another thread", async () => {
  const { Inbox } = await import("./Inbox");
  const m = await import("./inboxSlice");
  const { groupsSlice } = await import("../shell/slices/groups");
  const { bridge } = await import("../bridge");
  const { messageRef } = await import("../surfaces/groups/groupEnvelope");
  const alpha = { id: "a".repeat(64), kind: "channel" as const, name: "Alpha", owner: "", members: [] };
  const beta = { ...alpha, id: "b".repeat(64), name: "Beta" };
  const mention = (id: string) => item("mentions", id + ":" + messageRef(id, "someone", "hello"), {
    kind: "mention", title: "Mention", detail: id === alpha.id ? "Open Alpha" : "Old group", route: "groups/chat",
  });
  const rows = [mention(alpha.id), mention("c".repeat(64))];
  const roster = vi.spyOn(bridge.groups, "roster").mockResolvedValue([]);
  const poll = vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  groupsSlice.set({ selectedId: beta.id, groups: [alpha, beta], historyLoaded: { [alpha.id]: true } });
  m.scopeInboxToIdentity("sub:test");
  m.pushItems("mentions", rows);
  const h = mount(<Inbox go={go} />);
  const click = async (name: string) => {
    const button = [...h.host.querySelectorAll<HTMLButtonElement>("li button")].find(b => b.textContent?.includes(name))!;
    await act(async () => button.click());
  };
  try {
    await click("Open Alpha");
    expect(groupsSlice.get().selectedId).toBe(alpha.id);
    expect(go).toHaveBeenCalledExactlyOnceWith("groups/chat");
    expect(m.inboxCounts(m.inboxItems()).unread).toBe(1);
    await click("Old group");
    expect(h.host.querySelector('[role="alert"]')?.textContent).toContain("group");
    expect(groupsSlice.get().selectedId).toBe(alpha.id);
    expect(go).toHaveBeenCalledTimes(1);
    expect(poll).toHaveBeenCalledExactlyOnceWith(alpha.id);
    expect(m.inboxCounts(m.inboxItems()).unread).toBe(1);
  } finally {
    roster.mockRestore();
    poll.mockRestore();
  }
});
