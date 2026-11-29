// L3-WP04: the agent may suggest a card (setup_card_offer) and list cards (setup_cards_list).
// An offer never completes a card: "done" comes only from the card's own data source.
import { beforeEach, describe, expect, it } from "vitest";
import { agentCardList, activeOffers, offerSetupCard, plainReason } from "./offer";
import { cardProgress } from "./progress";
import { createSetupRegistry } from "./registry";
import { setupSlice } from "./setupSlice";
import { card, ctxFor, todo } from "./testCards";

const registry = () => {
  const r = createSetupRegistry();
  r.register(card("connect-accounts", { title: "Connect GitHub", agentOfferable: true, progress: () => todo("L6 connections read") }));
  r.register(card("membership", { title: "Membership", agentOfferable: false }));
  return r;
};

beforeEach(() => setupSlice.set({ offers: [] }));

describe("agent card offers", () => {
  it("offer_unknown_id_refused", () => {
    const r = registry();
    for (const id of ["no-such-card", "", 7, null, undefined]) {
      const out = offerSetupCard({ id, reason: "It helps." }, { registry: r, now: 1 });
      expect(out.offered).toBe(false);
      expect(out.why).toBeTruthy();
    }
    expect(activeOffers()).toEqual([]);
  });

  it("offer_non_offerable_refused", () => {
    const out = offerSetupCard({ id: "membership", reason: "Pay now." }, { registry: registry(), now: 1 });
    expect(out).toEqual({ offered: false, why: "the agent may not suggest this card" });
    expect(activeOffers()).toEqual([]);
  });

  it("offer_never_sets_done", () => {
    const r = registry();
    const out = offerSetupCard({ id: "connect-accounts", reason: "You asked to open a pull request." }, { registry: r, now: 10 });
    expect(out).toEqual({ offered: true });
    expect(activeOffers()).toEqual([{ id: "connect-accounts", reason: "You asked to open a pull request.", at: 10 }]);
    const def = r.list().find((c) => c.id === "connect-accounts");
    if (!def) throw new Error("fixture card missing");
    expect(cardProgress(def, ctxFor()).status).toBe("todo");
    expect(agentCardList(r.list(), ctxFor())).toEqual([
      { id: "connect-accounts", title: "Connect GitHub", status: "todo", detail: "Not started yet." },
      { id: "membership", title: "Membership", status: "todo", detail: "Not started yet." },
    ]);
    expect(Object.keys(setupSlice.get()).sort()).toEqual(["celebrated", "dismissed", "offers", "snoozed"]);
  });

  it("a_second_offer_for_a_card_replaces_the_first", () => {
    const r = registry();
    offerSetupCard({ id: "connect-accounts", reason: "First." }, { registry: r, now: 1 });
    offerSetupCard({ id: "connect-accounts", reason: "Second." }, { registry: r, now: 2 });
    expect(activeOffers()).toEqual([{ id: "connect-accounts", reason: "Second.", at: 2 }]);
  });

  it("offer_reason_trimmed_plain_text", () => {
    expect(plainReason("   Connect GitHub   so I can\n\topen the PR.  ")).toBe("Connect GitHub so I can open the PR.");
    expect(plainReason("<b>Click</b> <a href='x'>here</a>")).toBe("Click here");
    expect(plainReason("<<script>script>alert(1)<</script>/script>ok")).toBe("scriptalert(1)/scriptok");
    expect(plainReason("<scr<script>ipt>x")).toBe("iptx");
    for (const s of ["<<b>>", "a<b", "x>y<z", "<<<>>>"]) expect(plainReason(s) ?? "").not.toMatch(/[<>]/);
    expect(plainReason("a\u202Eevil\u0000\u200B")).toBe("aevil");
    expect(plainReason("open \u200B the PR")).toBe("open the PR");
    expect(plainReason("x".repeat(140))).toHaveLength(140);
    expect(plainReason("x".repeat(141))).toBeNull();
    expect(plainReason("   ")).toBeNull();
    expect(plainReason(42)).toBeNull();

    const r = registry();
    expect(offerSetupCard({ id: "connect-accounts", reason: " " }, { registry: r, now: 1 })).toEqual({ offered: false, why: "the reason must be plain text, 1 to 140 characters" });
    expect(offerSetupCard({ id: "connect-accounts", reason: "  <i>Needed</i> for   your PR.  " }, { registry: r, now: 3 })).toEqual({ offered: true });
    expect(activeOffers()[0].reason).toBe("Needed for your PR.");
  });
  it("agent_list_reads_prerequisites_from_the_full_list", () => {
    const r = registry();
    r.register(card("node-synced", { setup: "first-run", order: 0, title: "Sync your node", progress: () => todo("local node RPC") }));
    r.register(card("first-deploy", { setup: "build", order: 5, requires: ["node-synced"], progress: () => todo("deploy records") }));
    expect(agentCardList(r.list("build"), ctxFor(), r.list()).find((c) => c.id === "first-deploy")).toEqual({
      id: "first-deploy",
      title: "Card first-deploy",
      status: "blocked",
      detail: 'Finish "Sync your node" first.',
    });
  });
});
