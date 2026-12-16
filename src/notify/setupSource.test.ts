// L3-WP15 inbox source "setup": a card that turns done while the app runs is one "done" item, and
// each agent suggestion is one "setup" item at its own time. Cards already done at start add
// nothing; done, dismissed or unknown cards are never suggested; both open Agent > Setup and
// neither is sticky. Data sources: each card's own progress (evaluateCards) and setupSlice.offers.
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppState } from "../shell/state";
import type { CardProgress, CardStatus, SetupCardDef } from "../setup/types";
import type { SetupOffer } from "../setup/setupSlice";

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

const p = (status: CardStatus, detail = "d"): CardProgress => ({ status, detail, source: "test source", pct: null });

async function harness(initial: Record<string, CardStatus>) {
  const { createSetupSource } = await import("./sources/setup");
  const { pushItems, inboxItems } = await import("./inboxSlice");
  const { card } = await import("../setup/testCards");
  const { freshState } = await import("../shell/state");
  const status: Record<string, CardStatus> = { ...initial };
  const cards: SetupCardDef[] = Object.keys(initial).map((id, n) => card(id, { order: n, title: `Card ${id}`, progress: () => p(status[id], `${id} detail`) }));
  let offers: SetupOffer[] = [];
  let dismissed: string[] = [];
  let now = 1_000;
  const subs = new Set<() => void>();
  const changed = () => subs.forEach((f) => f());
  const src = createSetupSource({
    state: () => freshState("p1") as AppState,
    cards: () => cards,
    offers: () => offers,
    dismissed: () => dismissed,
    subscribe: (fn) => {
      subs.add(fn);
      return () => subs.delete(fn);
    },
    now: () => now,
  });
  const stop = src.start((items) => pushItems("setup", items));
  return {
    inboxItems,
    stop,
    set(id: string, s: CardStatus) {
      status[id] = s;
      changed();
    },
    offer(o: SetupOffer[]) {
      offers = o;
      changed();
    },
    dismiss(ids: string[]) {
      dismissed = ids;
      changed();
    },
    tick(ms: number) {
      now += ms;
    },
  };
}

describe("setup source", () => {
  it("cards_done_at_start_add_nothing", async () => {
    const h = await harness({ "node-synced": "done", "local-model": "todo" });
    expect(h.inboxItems()).toEqual([]);
  });

  it("a_card_turning_done_is_one_done_item", async () => {
    const h = await harness({ "local-model": "running" });
    h.tick(500);
    h.set("local-model", "done");
    expect(h.inboxItems()).toHaveLength(1);
    expect(h.inboxItems()[0]).toMatchObject({ id: "setup:local-model:done:1500", kind: "done", title: "Card local-model is done", detail: "local-model detail", at: 1_500, route: "agent/setup", sourceId: "setup", sticky: false, read: false });
    // Another change while it stays done adds nothing.
    h.set("local-model", "done");
    expect(h.inboxItems()).toHaveLength(1);
  });

  it("done_only_from_the_card_source", async () => {
    const h = await harness({ "train-together": "todo" });
    for (const s of ["running", "blocked", "unavailable", "todo"] as const) h.set("train-together", s);
    expect(h.inboxItems()).toEqual([]);
  });

  it("an_agent_suggestion_is_a_setup_item_at_its_own_time", async () => {
    const h = await harness({ "join-group": "todo", "node-synced": "done", "local-model": "todo" });
    h.offer([
      { id: "join-group", reason: "You asked about <b>sharing</b> work with your team.", at: 700 },
      { id: "node-synced", reason: "Already done.", at: 701 },
      { id: "no-such-card", reason: "Unknown.", at: 702 },
    ]);
    expect(h.inboxItems()).toHaveLength(1);
    expect(h.inboxItems()[0]).toMatchObject({ id: "setup:join-group:offer:700", kind: "setup", title: "Your agent suggests: Card join-group", at: 700, route: "agent/setup", sticky: false });
    expect(h.inboxItems()[0].detail).toBe("You asked about  b sharing /b  work with your team.".replace(/\s+/g, " "));
    // A dismissed card is never suggested.
    h.offer([{ id: "local-model", reason: "Chat offline.", at: 800 }]);
    h.dismiss(["local-model"]);
    expect(h.inboxItems().some((i) => i.id === "setup:local-model:offer:800")).toBe(true);
    h.offer([{ id: "local-model", reason: "Again.", at: 900 }]);
    expect(h.inboxItems().some((i) => i.id === "setup:local-model:offer:900")).toBe(false);
  });

  it("text_is_plain_and_cut_to_the_contract", async () => {
    const h = await harness({ ["x".repeat(40)]: "todo" });
    h.offer([{ id: "x".repeat(40), reason: "r".repeat(400), at: 5 }]);
    const [i] = h.inboxItems();
    expect(i.title.length).toBeLessThanOrEqual(64);
    expect(i.detail.length).toBeLessThanOrEqual(180);
  });

  it("stopped_source_pushes_nothing", async () => {
    const h = await harness({ "local-model": "todo" });
    h.stop();
    h.set("local-model", "done");
    expect(h.inboxItems()).toEqual([]);
  });

  it("registered_with_the_other_sources", async () => {
    await import("./sources");
    const { registeredInboxSources } = await import("./inboxSlice");
    // L3-WP15e adds L8's "train-together" after them (trainTogetherSource.test.ts pins the full list).
    expect(registeredInboxSources().map((s) => s.id).slice(0, 5)).toEqual(["approvals", "node", "setup", "agent", "mentions"]);
  });
});
