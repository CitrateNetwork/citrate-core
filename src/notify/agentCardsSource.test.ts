// 0.6.3 (AI-6, owner D6): an agent's run waits on its approval card with no deadline, and the member
// hears about it. BDD (AUTONOMY-REVIEW 3.9) "A held call waits instead of failing": given the member
// is away, when a card has waited, then the run is parked, not declined, and a notification links
// to the card.
//
// Data sources (Rule 7): core's open card list (`acp_permission_cards`), faked here in its shape;
// the OS path is bridge.notify, spied, as in trainTogetherSource.test.ts.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApprovalCardOpen } from "../bridge/lanes/l1";
import type { InboxItem } from "./types";

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

afterEach(() => {
  vi.restoreAllMocks();
});

const card = (id: string, over: Partial<ApprovalCardOpen> = {}): ApprovalCardOpen => ({
  cardId: id,
  sessionId: "codex:sess-1",
  route: "control",
  summary: "codex: edit src/a.ts (HIC-1 asks)",
  openedAtMs: 1_700_000_000_000,
  ...over,
});

/** A source over a card list the test controls, with the event and the timer in hand. */
async function rig(list: ApprovalCardOpen[]) {
  const { createAgentCardsSource } = await import("./sources/agentCards");
  let cards = list;
  let opened: (() => void) | null = null;
  let tick: (() => void) | null = null;
  const off = { event: 0, timer: 0 };
  const src = createAgentCardsSource({
    cards: async () => cards,
    onOpened: async (cb) => {
      opened = cb;
      return () => void (off.event += 1);
    },
    every: (cb) => {
      tick = cb;
      return () => void (off.timer += 1);
    },
  });
  const pushes: InboxItem[][] = [];
  const stop = src.start((items) => pushes.push(items));
  const settle = async () => {
    for (let i = 0; i < 5; i++) await Promise.resolve();
  };
  await settle();
  return {
    pushes,
    stop,
    off,
    settle,
    set: (c: ApprovalCardOpen[]) => (cards = c),
    fireOpened: () => opened?.(),
    fireTick: () => tick?.(),
  };
}

describe("agent-cards inbox source (AI-6)", () => {
  it("an_open_card_is_one_sticky_waiting_item_that_opens_the_chat", async () => {
    const r = await rig([card("c1")]);
    expect(r.pushes.length).toBe(1);
    const [item] = r.pushes[0];
    expect(item).toMatchObject({
      id: "agent-cards:c1",
      kind: "waiting",
      sticky: true,
      read: false,
      route: "agent/chat",
      sourceId: "agent-cards",
      title: "codex is waiting for your approval",
      at: 1_700_000_000_000,
    });
    expect(item.detail).toContain("paused until you answer");
    expect(item.detail).not.toMatch(/approve now|sign now/i);
    expect(item.detail).not.toContain("—");
    expect(item.title.length).toBeLessThanOrEqual(64);
    expect(item.detail.length).toBeLessThanOrEqual(180);
    r.stop();
  });

  it("a_ceremony_card_says_nothing_is_signed_until_the_member_decides", async () => {
    const r = await rig([card("c2", { route: "ceremony" })]);
    expect(r.pushes[0][0].detail).toContain("Nothing is signed until you do");
    r.stop();
  });

  it("a_new_card_is_read_when_core_opens_it_and_an_answered_card_leaves_on_the_next_read", async () => {
    const r = await rig([]);
    expect(r.pushes).toEqual([[]]);
    r.set([card("c1")]);
    r.fireOpened();
    await r.settle();
    expect(r.pushes.at(-1)?.map((i) => i.id)).toEqual(["agent-cards:c1"]);
    // The same list read again is not pushed again.
    const n = r.pushes.length;
    r.fireTick();
    await r.settle();
    expect(r.pushes.length).toBe(n);
    // Answered in the app: gone from core's list, gone from the inbox.
    r.set([]);
    r.fireTick();
    await r.settle();
    expect(r.pushes.at(-1)).toEqual([]);
    r.stop();
    expect(r.off).toEqual({ event: 1, timer: 1 });
  });

  it("a_card_with_a_deadline_says_when_it_ends", async () => {
    const ends = new Date(2026, 11, 17, 14, 5).getTime();
    const r = await rig([card("gw1", { expiresAtMs: ends })]);
    const detail = r.pushes[0][0].detail;
    const hhmm = new Date(ends).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    expect(detail).toContain(`until ${hhmm}`);
    expect(detail).toContain("refused");
    expect(detail).not.toContain("paused until you answer");
    expect(detail.length).toBeLessThanOrEqual(180);
    r.stop();
  });

  it("the_agent_sessions_source_is_no_longer_registered", async () => {
    const { registeredInboxSources } = await import("./inboxSlice");
    await import("./sources");
    const ids = registeredInboxSources().map((s) => s.id);
    expect(ids).toContain("agent-cards");
    expect(ids).not.toContain("agent-sessions");
  });

  it("a_card_id_that_is_not_a_plain_key_is_left_out", async () => {
    const r = await rig([card("bad id <x>"), card("ok-1")]);
    expect(r.pushes[0].map((i) => i.id)).toEqual(["agent-cards:ok-1"]);
    r.stop();
  });

  it("a_failed_read_keeps_what_the_inbox_shows", async () => {
    const { createAgentCardsSource } = await import("./sources/agentCards");
    const pushes: InboxItem[][] = [];
    const src = createAgentCardsSource({
      cards: async () => {
        throw new Error("no backend");
      },
      onOpened: async () => () => undefined,
      every: () => () => undefined,
    });
    const stop = src.start((items) => pushes.push(items));
    for (let i = 0; i < 5; i++) await Promise.resolve();
    expect(pushes).toEqual([]);
    stop();
  });

  it("the_waiting_item_passes_the_inbox_checks_and_reaches_the_os_router", async () => {
    const { bridge } = await import("../bridge");
    vi.spyOn(bridge.acp, "permissionCards").mockResolvedValue([card("c9")]);
    vi.spyOn(bridge.acp, "onApprovalRequested").mockResolvedValue(() => undefined);
    vi.spyOn(bridge.services, "onAlert").mockRejectedValue(new Error("unavailable"));
    const waiting = vi.spyOn(bridge.notify, "waiting").mockResolvedValue(null as never);
    vi.spyOn(bridge.notify, "post").mockResolvedValue({ kind: "shown" });
    const { agentCardsSource } = await import("./sources/agentCards");
    const { pushItems, inboxItems, WAITING_SOURCES } = await import("./inboxSlice");
    const { createOsRouter } = await import("./osRouter");
    expect(WAITING_SOURCES).toContain("agent-cards");
    const route = createOsRouter(bridge.notify);
    route(inboxItems());
    const stop = agentCardsSource.start((items) => {
      pushItems("agent-cards", items);
      route(inboxItems());
    });
    for (let i = 0; i < 10; i++) await Promise.resolve();
    expect(inboxItems().map((i) => i.id)).toContain("agent-cards:c9");
    expect(waiting).toHaveBeenLastCalledWith(["agent-cards:c9"]);
    stop();
  });
});
