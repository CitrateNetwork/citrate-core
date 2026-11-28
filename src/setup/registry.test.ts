// L3-WP04: the setup card registry. Lanes register cards; the registry refuses a duplicate or
// malformed card, orders cards so a card's prerequisites come first, and hides high-control-only
// cards when high control is off.
import { describe, expect, it } from "vitest";
import { createSetupRegistry, listSetupCards, registerSetupCard, visibleSetupCards } from "./registry";
import { card } from "./testCards";

describe("setup card registry", () => {
  it("duplicate_id_throws", () => {
    const r = createSetupRegistry();
    r.register(card("local-model"));
    expect(() => r.register(card("local-model", { title: "Another" }))).toThrow(/already registered/);
    expect(r.list().filter((c) => c.id === "local-model")).toHaveLength(1);
    expect(r.list()[0].title).toBe("Card local-model");
  });

  it("duplicate_id_throws_on_the_shared_registry", () => {
    registerSetupCard(card("wp04-shared-dup"));
    expect(() => registerSetupCard(card("wp04-shared-dup"))).toThrow(/already registered/);
    expect(listSetupCards().filter((c) => c.id === "wp04-shared-dup")).toHaveLength(1);
  });

  it("malformed_cards_are_refused_and_nothing_registers", () => {
    const r = createSetupRegistry();
    const bad = [
      card("Local_Model"),
      card("-lead"),
      card("ok-id", { setup: "later" as never }),
      card("ok-id", { ownerLane: "L0" as never }),
      card("ok-id", { title: "  " }),
      card("ok-id", { why: "" }),
      card("ok-id", { eyebrow: "" }),
      card("ok-id", { teach: { changes: "" } }),
      card("ok-id", { order: Number.NaN }),
      card("ok-id", { requires: ["ok-id"] }),
      card("ok-id", { requires: ["Not Kebab"] }),
      card("ok-id", { progress: undefined as never }),
      card("ok-id", { action: { kind: "route", label: "Open", route: "" } }),
      card("ok-id", { action: { kind: "launch" } as never }),
    ];
    for (const def of bad) expect(() => r.register(def)).toThrow();
    expect(r.list()).toHaveLength(0);
  });

  it("requires_orders_cards", () => {
    const r = createSetupRegistry();
    // Registered out of order, with orders that would put the dependent first.
    r.register(card("first-deploy", { order: 1, requires: ["local-model", "node-synced"] }));
    r.register(card("local-model", { order: 30, requires: ["node-synced"] }));
    r.register(card("control-level", { order: 5 }));
    r.register(card("node-synced", { order: 20 }));
    const ids = r.list().map((c) => c.id);
    expect(ids).toEqual(["control-level", "node-synced", "local-model", "first-deploy"]);
    for (const c of r.list()) for (const req of c.requires ?? []) expect(ids.indexOf(req)).toBeLessThan(ids.indexOf(c.id));
  });

  it("requires_cycle_is_refused", () => {
    const r = createSetupRegistry();
    r.register(card("a-card", { requires: ["b-card"] }));
    expect(() => r.register(card("b-card", { requires: ["a-card"] }))).toThrow(/cycle/);
    expect(r.list().map((c) => c.id)).toEqual(["a-card"]);
  });

  it("requires_on_an_unregistered_card_keeps_order_by_order", () => {
    const r = createSetupRegistry();
    r.register(card("b-card", { order: 2, requires: ["not-in-this-build"] }));
    r.register(card("a-card", { order: 1 }));
    expect(r.list().map((c) => c.id)).toEqual(["a-card", "b-card"]);
  });

  it("duplicate_requires_entries_keep_the_card_listed", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { order: 1 }));
    r.register(card("first-deploy", { order: 2, requires: ["node-synced", "node-synced"] }));
    expect(r.list().map((c) => c.id)).toEqual(["node-synced", "first-deploy"]);
  });

  it("high_control_only_hidden_when_off_for_any_truthy_flag", () => {
    const r = createSetupRegistry();
    r.register(card("journal-tour", { highControlOnly: "yes" as never }));
    expect(visibleSetupCards(r.list(), { highControl: false })).toEqual([]);
  });

  it("high_control_only_hidden_when_off", () => {
    const r = createSetupRegistry();
    r.register(card("journal-tour", { highControlOnly: true, order: 1 }));
    r.register(card("node-synced", { order: 2 }));
    expect(visibleSetupCards(r.list(), { highControl: false }).map((c) => c.id)).toEqual(["node-synced"]);
    expect(visibleSetupCards(r.list(), { highControl: true }).map((c) => c.id)).toEqual(["journal-tour", "node-synced"]);
  });

  it("list_by_setup", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { setup: "first-run", order: 2 }));
    r.register(card("first-deploy", { setup: "build", order: 1 }));
    r.register(card("join-group", { setup: "network", order: 1 }));
    r.register(card("control-level", { setup: "first-run", order: 1 }));
    expect(r.list("first-run").map((c) => c.id)).toEqual(["control-level", "node-synced"]);
    expect(r.list("build").map((c) => c.id)).toEqual(["first-deploy"]);
    expect(r.list("train")).toEqual([]);
    expect(r.list()).toHaveLength(4);
  });

  it("list_returns_a_copy", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced"));
    const out = r.list();
    out.pop();
    expect(r.list()).toHaveLength(1);
  });
});
