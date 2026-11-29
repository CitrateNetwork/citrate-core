// L3-WP04: a card's progress comes only from its data source. The pill counts only "done"; an
// "unavailable" card says what is missing; every card names its source (Rule 7); and reading
// progress never reaches the bridge, the network or storage.
import { afterEach, describe, expect, it, vi } from "vitest";

const io = vi.hoisted(() => ({ invoke: 0, bridge: 0 }));
vi.mock("../bridge/tauri/invoke", () => ({
  invoke: (...args: unknown[]) => {
    io.invoke++;
    return Promise.reject(new Error(`progress must not invoke ${String(args[0])}`));
  },
}));
vi.mock("../bridge", () => ({
  bridge: new Proxy(
    {},
    {
      get(_t, prop) {
        io.bridge++;
        throw new Error(`progress must not read bridge.${String(prop)}`);
      },
    },
  ),
}));

import { cardContext, cardProgress, evaluateCards, pillLabel, setupCount } from "./progress";
import { createSetupRegistry, listSetupCards, registerSetupCard } from "./registry";
import "./setupSlice";
import { card, ctxFor, done, todo } from "./testCards";
import type { CardProgress, CardStatus } from "./types";

afterEach(() => vi.restoreAllMocks());

const withStatus = (status: CardStatus, detail = "Some detail.", source = "test fixture state"): CardProgress => ({ status, detail, source, pct: null });

describe("setup progress", () => {
  it("only_done_counts", () => {
    const r = createSetupRegistry();
    const statuses: CardStatus[] = ["done", "done", "done", "running", "unavailable", "blocked", "todo", "todo", "running"];
    statuses.forEach((st, i) => r.register(card(`card-${i}`, { order: i, progress: () => withStatus(st) })));
    const count = setupCount(r.list("first-run"), ctxFor());
    expect(count).toEqual({ done: 3, total: 9 });
    expect(pillLabel(count)).toBe("Setup 3/9");
  });

  it("a_card_waiting_on_an_unfinished_card_is_blocked_and_not_counted", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { order: 1, progress: () => todo("local node RPC") }));
    r.register(card("first-deploy", { order: 2, requires: ["node-synced"], progress: () => todo("deploy records") }));
    const out = evaluateCards(r.list(), ctxFor());
    expect(out.get("first-deploy")?.status).toBe("blocked");
    expect(out.get("first-deploy")?.detail).toContain("Card node-synced");
    expect(out.get("first-deploy")?.source).toBe("deploy records");
    expect(setupCount(r.list(), ctxFor())).toEqual({ done: 0, total: 2 });
  });

  it("a_done_source_wins_over_an_unfinished_prerequisite", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { order: 1, progress: () => todo() }));
    r.register(card("first-deploy", { order: 2, requires: ["node-synced"], progress: () => done("deploy records") }));
    expect(evaluateCards(r.list(), ctxFor()).get("first-deploy")?.status).toBe("done");
  });

  it("unavailable_wins_over_blocked", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { order: 1, progress: () => todo("local node RPC") }));
    r.register(card("train-together", { order: 2, requires: ["node-synced"], progress: () => withStatus("unavailable", "Not available in this build: rounds are off.", "L8 round predicate") }));
    expect(evaluateCards(r.list(), ctxFor()).get("train-together")).toEqual({ status: "unavailable", detail: "Not available in this build: rounds are off.", source: "L8 round predicate", pct: null });
  });

  it("unavailable_names_what_is_missing", () => {
    const silent = card("train-together", { progress: () => withStatus("unavailable", "  ", "L8 round predicate") });
    const p = cardProgress(silent, ctxFor());
    expect(p.status).toBe("unavailable");
    expect(p.detail.trim().length).toBeGreaterThan(0);
    expect(p.detail).toContain("L8 round predicate");
    expect(p.pct).toBeNull();

    const said = card("train-together", { progress: () => ({ status: "unavailable", detail: "Not available in this build: rounds are off.", source: "L8 round predicate", pct: 0.5 }) });
    expect(cardProgress(said, ctxFor())).toEqual({ status: "unavailable", detail: "Not available in this build: rounds are off.", source: "L8 round predicate", pct: null });
  });

  it("a_progress_that_throws_reads_unavailable_never_done", () => {
    const broken = card("local-model", {
      progress: () => {
        throw new Error("model state unreadable");
      },
    });
    const p = cardProgress(broken, ctxFor());
    expect(p.status).toBe("unavailable");
    expect(p.detail).toContain("model state unreadable");
    expect(p.pct).toBeNull();
  });

  it("a_malformed_progress_reads_unavailable", () => {
    const cases: unknown[] = [
      null,
      { status: "finished", detail: "x", source: "s", pct: null },
      { status: "done", detail: "x", source: "s", pct: 2 },
      { status: "done", detail: "x", source: "s", pct: Number.NaN },
      { status: "done", detail: 3, source: "s", pct: null },
    ];
    for (const c of cases) {
      const p = cardProgress(card("odd-card", { progress: () => c as CardProgress }), ctxFor());
      expect(p.status).toBe("unavailable");
      expect(p.pct).toBeNull();
    }
    const ok = cardProgress(card("odd-card", { progress: () => ({ status: "running", detail: "Downloading.", source: "model.status()", pct: 0.25 }) }), ctxFor());
    expect(ok).toEqual({ status: "running", detail: "Downloading.", source: "model.status()", pct: 0.25 });
  });

  it("every_card_names_a_source", () => {
    // Rule 7 tripwire over every card registered in this process, plus a card that names none.
    registerSetupCard(card("wp04-source-check", { progress: () => done("test fixture state") }));
    const ctx = ctxFor();
    expect(listSetupCards().length).toBeGreaterThan(0);
    for (const def of listSetupCards()) {
      const p = cardProgress(def, ctx);
      expect(p.source.trim(), `card ${def.id} names no data source`).not.toBe("");
    }
    const nameless = cardProgress(card("nameless", { progress: () => done("   ") }), ctx);
    expect(nameless.status).toBe("unavailable");
    expect(nameless.detail).toMatch(/does not name its data source/);
  });

  it("progress_is_pure", () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(() => Promise.reject(new Error("no fetch from progress")));
    const getItem = vi.spyOn(Storage.prototype, "getItem");
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    const r = createSetupRegistry();
    r.register(card("node-synced", { order: 1, progress: () => done("local node RPC") }));
    r.register(card("first-deploy", { order: 2, requires: ["node-synced"], progress: () => todo("deploy records") }));
    registerSetupCard(card("wp04-pure-check"));
    const ctx = cardContext(ctxFor().s, 5);
    evaluateCards([...r.list(), ...listSetupCards()], ctx);
    setupCount(r.list(), ctx);
    for (const def of listSetupCards()) cardProgress(def, ctx);
    expect(io).toEqual({ invoke: 0, bridge: 0 });
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(getItem).not.toHaveBeenCalled();
    expect(setItem).not.toHaveBeenCalled();
  });

  it("card_context_snapshots_registered_slices", () => {
    const ctx = cardContext(ctxFor().s, 42);
    expect(ctx.now).toBe(42);
    expect(ctx.slices["l3.setup"]).toBeDefined();
  });
  it("a_prerequisite_in_another_setup_is_named_when_evaluated_over_the_full_list", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { setup: "first-run", order: 1, progress: () => todo("local node RPC") }));
    r.register(card("pick-rpc", { setup: "first-run", order: 2, highControlOnly: true, progress: () => done("rpc settings") }));
    r.register(card("first-deploy", { setup: "build", order: 3, requires: ["node-synced"], progress: () => todo("deploy records") }));
    r.register(card("verify-deploy", { setup: "build", order: 4, requires: ["pick-rpc"], progress: () => todo("deploy records") }));
    const out = evaluateCards(r.list("build"), ctxFor(), r.list());
    expect(out.get("first-deploy")).toEqual({ status: "blocked", detail: 'Finish "Card node-synced" first.', source: "deploy records", pct: null });
    expect(out.get("verify-deploy")?.status).toBe("todo");
    expect([...out.keys()]).toEqual(["first-deploy", "verify-deploy"]);
    expect(setupCount(r.list("build"), ctxFor(), r.list())).toEqual({ done: 0, total: 2 });
  });
});
