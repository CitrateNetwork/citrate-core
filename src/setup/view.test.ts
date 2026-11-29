// L3-WP04b: what the pill, the modal and the rail show. Every card is evaluated over the full
// registry and only then filtered for display, so a prerequisite that sits in another setup, or
// on a card hidden while high control is off, is still read from its own data source.
import { describe, expect, it } from "vitest";
import { createSetupRegistry } from "./registry";
import type { SetupSliceState } from "./setupSlice";
import { card, ctxFor, done, todo } from "./testCards";
import type { CardProgress } from "./types";
import { setupView } from "./view";

const empty = (over: Partial<SetupSliceState> = {}): SetupSliceState => ({ dismissed: [], snoozed: {}, celebrated: [], offers: [], ...over });
const st = (status: CardProgress["status"]): CardProgress => ({ status, detail: "Detail.", source: "test fixture state", pct: null });

describe("setup view", () => {
  it("prerequisite_in_another_setup_is_read_from_the_full_registry", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { setup: "first-run", order: 1, progress: () => todo("local node RPC") }));
    r.register(card("first-deploy", { setup: "build", order: 2, requires: ["node-synced"] }));
    const v = setupView(r.list(), ctxFor(), { highControl: true, state: empty(), setup: "build" });
    expect(v.entries.map((e) => e.def.id)).toEqual(["first-deploy"]);
    const p = v.entries[0].p;
    expect(p.status).toBe("blocked");
    expect(p.detail).toBe('Finish "Card node-synced" first.');
    expect(p.detail).not.toMatch(/does not have/);
  });

  it("prerequisite_hidden_while_high_control_is_off_is_still_evaluated", () => {
    const r = createSetupRegistry();
    r.register(card("pick-rpc", { order: 1, highControlOnly: true, progress: () => done("rpc settings") }));
    r.register(card("first-deploy", { setup: "build", order: 2, requires: ["pick-rpc"], progress: () => todo("deploy records") }));
    r.register(card("join-group", { setup: "network", order: 3, requires: ["pick-rpc"], progress: () => todo("comms roster") }));
    const v = setupView(r.list(), ctxFor(), { highControl: false, state: empty() });
    expect(v.entries.map((e) => e.def.id)).toEqual(["first-deploy", "join-group"]);
    expect(v.entries.map((e) => e.p.status)).toEqual(["todo", "todo"]);
    expect(v.count).toEqual({ done: 0, total: 2 });
  });

  it("a_card_waiting_on_a_hidden_high_control_card_says_how_to_reach_it", () => {
    const r = createSetupRegistry();
    r.register(card("pick-rpc", { order: 1, title: "Pick an RPC", highControlOnly: true }));
    r.register(card("first-deploy", { setup: "build", order: 2, requires: ["pick-rpc"] }));
    const off = setupView(r.list(), ctxFor(), { highControl: false, state: empty() });
    expect(off.entries[0].p.detail).toBe('Finish "Pick an RPC" first. It shows when high control is on.');
    const on = setupView(r.list(), ctxFor(), { highControl: true, state: empty() });
    expect(on.entries.find((e) => e.def.id === "first-deploy")?.p.detail).toBe('Finish "Pick an RPC" first.');
  });

  it("count_uses_visible_cards_and_a_hidden_card_still_counts", () => {
    const r = createSetupRegistry();
    r.register(card("a-done", { order: 1, progress: () => done() }));
    r.register(card("b-todo", { order: 2 }));
    r.register(card("c-hidden", { order: 3 }));
    r.register(card("d-done-hidden", { order: 4, progress: () => done() }));
    r.register(card("e-high", { order: 5, highControlOnly: true, progress: () => done() }));
    const state = empty({ dismissed: ["c-hidden", "d-done-hidden"] });
    expect(setupView(r.list(), ctxFor(), { highControl: false, state }).count).toEqual({ done: 2, total: 4 });
    expect(setupView(r.list(), ctxFor(), { highControl: true, state }).count).toEqual({ done: 3, total: 5 });
    // Hiding every card never makes the pill disappear or read as finished.
    const allHidden = empty({ dismissed: ["a-done", "b-todo", "c-hidden", "d-done-hidden"] });
    expect(setupView(r.list(), ctxFor(), { highControl: false, state: allHidden }).count).toEqual({ done: 2, total: 4 });
  });

  it("offers_come_first_with_their_reason_and_stay_todo", () => {
    const r = createSetupRegistry();
    r.register(card("node-synced", { order: 1 }));
    r.register(card("connect-accounts", { setup: "build", order: 2, title: "Connect GitHub", agentOfferable: true }));
    r.register(card("join-group", { setup: "network", order: 3, agentOfferable: true, progress: () => done() }));
    const offers = [
      { id: "connect-accounts", reason: "You asked me to open a pull request.", at: 1 },
      { id: "join-group", reason: "Done already.", at: 2 },
      { id: "not-registered", reason: "Gone.", at: 3 },
    ];
    const v = setupView(r.list(), ctxFor(), { highControl: false, state: empty({ offers }) });
    expect(v.offered.map((e) => [e.def.title, e.offer?.reason, e.p.status])).toEqual([["Connect GitHub", "You asked me to open a pull request.", "todo"]]);
    expect(v.next.map((e) => e.def.id)).toEqual(["node-synced"]);
    // The member's choice wins: a hidden or snoozed card is not pushed back by a suggestion.
    for (const state of [empty({ offers, dismissed: ["connect-accounts"] }), empty({ offers, snoozed: { "connect-accounts": 5_000 } })]) {
      expect(setupView(r.list(), ctxFor(1_000), { highControl: false, state }).offered).toEqual([]);
    }
  });

  it("next_is_at_most_two_cards_a_member_can_act_on", () => {
    const r = createSetupRegistry();
    r.register(card("a-done", { order: 1, progress: () => done() }));
    r.register(card("b-off", { order: 2, progress: () => st("unavailable") }));
    r.register(card("c-hidden", { order: 3 }));
    r.register(card("d-later", { order: 4 }));
    r.register(card("e-running", { order: 5, progress: () => st("running") }));
    r.register(card("f-blocked", { order: 6, progress: () => st("blocked") }));
    r.register(card("g-todo", { order: 7 }));
    r.register(card("h-todo", { order: 8 }));
    const state = empty({ dismissed: ["c-hidden"], snoozed: { "d-later": 5_000 } });
    expect(setupView(r.list(), ctxFor(1_000), { highControl: false, state }).next.map((e) => e.def.id)).toEqual(["e-running", "g-todo"]);
    // The snooze ends.
    expect(setupView(r.list(), ctxFor(6_000), { highControl: false, state }).next.map((e) => e.def.id)).toEqual(["d-later", "e-running"]);
  });

  it("groups_follow_the_setup_order_and_skip_empty_setups", () => {
    const r = createSetupRegistry();
    r.register(card("train-together", { setup: "train", order: 1 }));
    r.register(card("node-synced", { setup: "first-run", order: 2 }));
    r.register(card("link-machine", { setup: "network", order: 3 }));
    const v = setupView(r.list(), ctxFor(), { highControl: false, state: empty() });
    expect(v.groups.map((g) => [g.label, g.entries.map((e) => e.def.id)])).toEqual([
      ["First run", ["node-synced"]],
      ["Network", ["link-machine"]],
      ["Train together", ["train-together"]],
    ]);
  });
});
