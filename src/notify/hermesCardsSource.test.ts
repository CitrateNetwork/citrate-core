// 0.6.3 (AI-6 notify half, owner D6): a Hermes run that waits on its own approval card reaches the
// inbox and the OS notification. BDD (AUTONOMY-REVIEW 3.9) "A held call waits instead of failing":
// given the member is away and Hermes is at Ask each time, when a card has waited, then the run is
// parked, not declined, and a notification links to the card.
//
// Data sources (Rule 7): core's `hermes_sessions_waiting`, which reads the Hermes sidecar's
// `GET /sessions` (`waitingForMember`, citrate-agent-runtime #166), faked here in its shape; the OS
// path is bridge.notify, spied, as in agentCardsSource.test.ts.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HermesWaiting } from "../bridge/lanes/l1";
import type { InboxItem } from "./types";

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

afterEach(() => {
  vi.restoreAllMocks();
});

const w = (sessionId: string, waiting = 1): HermesWaiting => ({ sessionId, waiting });

/** A source over a waiting list the test controls, with the timer and the clock in hand. */
async function rig(list: HermesWaiting[]) {
  const { createHermesCardsSource } = await import("./sources/hermesCards");
  let current = list;
  let tick: (() => void) | null = null;
  let clock = 1_700_000_000_000;
  const off = { timer: 0 };
  const src = createHermesCardsSource({
    waiting: async () => current,
    every: (cb) => {
      tick = cb;
      return () => void (off.timer += 1);
    },
    now: () => clock,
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
    set: (l: HermesWaiting[]) => (current = l),
    advance: (ms: number) => (clock += ms),
    fireTick: async () => {
      tick?.();
      await settle();
    },
  };
}

describe("hermes-cards inbox source (AI-6 notify half)", () => {
  it("a_session_with_a_waiting_card_is_one_sticky_waiting_item_that_opens_the_chat", async () => {
    const r = await rig([w("s1-ab")]);
    expect(r.pushes.length).toBe(1);
    const [item] = r.pushes[0];
    expect(item).toMatchObject({
      id: "hermes-cards:s1-ab",
      kind: "waiting",
      sticky: true,
      read: false,
      route: "agent/chat",
      sourceId: "hermes-cards",
      title: "Hermes is waiting for your approval",
      at: 1_700_000_000_000,
    });
    expect(item.detail).toContain("paused until you answer its approval card");
    expect(item.detail).not.toMatch(/approve now|sign now/i);
    expect(item.detail).not.toContain("—");
    expect(item.title.length).toBeLessThanOrEqual(64);
    expect(item.detail.length).toBeLessThanOrEqual(180);
    r.stop();
  });

  it("several_cards_in_one_session_are_one_item_that_counts_them", async () => {
    const r = await rig([w("s1", 3)]);
    expect(r.pushes[0].length).toBe(1);
    expect(r.pushes[0][0].detail).toContain("its 3 approval cards");
    r.stop();
  });

  it("an_answered_card_leaves_on_the_next_read_and_the_same_list_is_not_pushed_again", async () => {
    const r = await rig([]);
    expect(r.pushes).toEqual([[]]);
    r.set([w("s1")]);
    await r.fireTick();
    expect(r.pushes.at(-1)?.map((i) => i.id)).toEqual(["hermes-cards:s1"]);
    const n = r.pushes.length;
    await r.fireTick();
    expect(r.pushes.length).toBe(n);
    // A second card in the same session changes the item's text.
    r.set([w("s1", 2)]);
    await r.fireTick();
    expect(r.pushes.length).toBe(n + 1);
    expect(r.pushes.at(-1)?.[0].detail).toContain("its 2 approval cards");
    // Answered in the app: the sidecar counts 0, the session is not listed, the item goes.
    r.set([]);
    await r.fireTick();
    expect(r.pushes.at(-1)).toEqual([]);
    r.stop();
    expect(r.off).toEqual({ timer: 1 });
  });

  it("the_item_keeps_the_time_the_session_was_first_seen_waiting", async () => {
    const r = await rig([w("s1")]);
    r.advance(60_000);
    r.set([w("s1", 2), w("s2")]);
    await r.fireTick();
    const items = r.pushes.at(-1) ?? [];
    expect(items.find((i) => i.id === "hermes-cards:s1")?.at).toBe(1_700_000_000_000);
    expect(items.find((i) => i.id === "hermes-cards:s2")?.at).toBe(1_700_000_060_000);
    // Once a session stops waiting, its next wait is a new one.
    r.set([w("s2")]);
    await r.fireTick();
    r.advance(1_000);
    r.set([w("s1"), w("s2")]);
    await r.fireTick();
    expect(r.pushes.at(-1)?.find((i) => i.id === "hermes-cards:s1")?.at).toBe(1_700_000_061_000);
    r.stop();
  });

  it("a_session_id_that_is_not_a_plain_key_or_a_zero_count_is_left_out", async () => {
    const r = await rig([w("bad id <x>"), w("zero", 0), w("nan", Number.NaN), w("ok-1")]);
    expect(r.pushes[0].map((i) => i.id)).toEqual(["hermes-cards:ok-1"]);
    r.stop();
  });

  it("a_failed_read_keeps_what_the_inbox_shows", async () => {
    const { createHermesCardsSource } = await import("./sources/hermesCards");
    const pushes: InboxItem[][] = [];
    const src = createHermesCardsSource({
      waiting: async () => {
        throw new Error("the Hermes sidecar answered 503 to its session list");
      },
      every: () => () => undefined,
      now: () => 0,
    });
    const stop = src.start((items) => pushes.push(items));
    for (let i = 0; i < 5; i++) await Promise.resolve();
    expect(pushes).toEqual([]);
    stop();
  });

  it("nothing_is_pushed_after_stop", async () => {
    const r = await rig([]);
    r.stop();
    r.set([w("s1")]);
    await r.fireTick();
    expect(r.pushes).toEqual([[]]);
  });

  it("the_source_is_registered_beside_agent_cards", async () => {
    const { registeredInboxSources } = await import("./inboxSlice");
    await import("./sources");
    const ids = registeredInboxSources().map((s) => s.id);
    expect(ids).toContain("hermes-cards");
    expect(ids).toContain("agent-cards");
  });

  it("the_waiting_item_passes_the_inbox_checks_and_reaches_the_os_router", async () => {
    const { bridge } = await import("../bridge");
    vi.spyOn(bridge.acp, "hermesWaiting").mockResolvedValue([w("s9")]);
    vi.spyOn(bridge.services, "onAlert").mockRejectedValue(new Error("unavailable"));
    const waiting = vi.spyOn(bridge.notify, "waiting").mockResolvedValue(null as never);
    vi.spyOn(bridge.notify, "post").mockResolvedValue({ kind: "shown" });
    const { hermesCardsSource } = await import("./sources/hermesCards");
    const { pushItems, inboxItems, WAITING_SOURCES } = await import("./inboxSlice");
    const { createOsRouter } = await import("./osRouter");
    expect(WAITING_SOURCES).toContain("hermes-cards");
    const route = createOsRouter(bridge.notify);
    route(inboxItems());
    const stop = hermesCardsSource.start((items) => {
      pushItems("hermes-cards", items);
      route(inboxItems());
    });
    for (let i = 0; i < 10; i++) await Promise.resolve();
    expect(inboxItems().map((i) => i.id)).toContain("hermes-cards:s9");
    expect(waiting).toHaveBeenLastCalledWith(["hermes-cards:s9"]);
    stop();
  });
});
