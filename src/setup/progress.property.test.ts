// L3-WP04 (property-based-testing): count invariants over many random card sets, with a seeded
// generator so a failure reproduces. For any set of cards, any statuses and any requires graph:
//   - done never exceeds total, and total equals the number of cards given;
//   - done equals the number of cards whose own data source says "done";
//   - a card that is not "done" never becomes "done" through the framework, and a "done" card
//     never loses it;
//   - list order puts every registered prerequisite before the card that needs it.
import { describe, expect, it } from "vitest";
import { evaluateCards, setupCount } from "./progress";
import { createSetupRegistry } from "./registry";
import { card, ctxFor } from "./testCards";
import type { CardStatus } from "./types";

// mulberry32: small, seeded, deterministic.
function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const STATUSES: CardStatus[] = ["todo", "running", "done", "blocked", "unavailable"];

describe("setup count invariants", () => {
  it("count_invariants_hold_for_random_card_sets", () => {
    for (let seed = 1; seed <= 300; seed++) {
      const rand = rng(seed);
      const n = 1 + Math.floor(rand() * 14);
      const own = new Map<string, CardStatus>();
      const r = createSetupRegistry();
      // Requires only point at earlier ids, so the graph is acyclic; registration order is shuffled.
      const defs = Array.from({ length: n }, (_, i) => {
        const id = `c-${i}`;
        const status = STATUSES[Math.floor(rand() * STATUSES.length)];
        own.set(id, status);
        const requires = Array.from({ length: i }, (_, j) => `c-${j}`).filter(() => rand() < 0.25);
        if (rand() < 0.1) requires.push("not-in-this-build");
        return card(id, {
          order: Math.floor(rand() * 5),
          requires,
          progress: () => ({ status, detail: "Detail.", source: "seeded fixture", pct: null }),
        });
      });
      for (let i = defs.length - 1; i > 0; i--) {
        const j = Math.floor(rand() * (i + 1));
        [defs[i], defs[j]] = [defs[j], defs[i]];
      }
      for (const d of defs) r.register(d);

      const cards = r.list();
      const ctx = ctxFor(seed);
      const count = setupCount(cards, ctx);
      const ownDone = [...own.values()].filter((s) => s === "done").length;
      expect(count.total, `seed ${seed}`).toBe(n);
      expect(count.done, `seed ${seed}`).toBe(ownDone);
      expect(count.done, `seed ${seed}`).toBeLessThanOrEqual(count.total);

      const out = evaluateCards(cards, ctx);
      for (const [id, st] of own) {
        const got = out.get(id)?.status;
        if (st === "done") expect(got, `seed ${seed} ${id}`).toBe("done");
        else expect(got, `seed ${seed} ${id}`).not.toBe("done");
      }

      const ids = cards.map((c) => c.id);
      for (const c of cards) {
        for (const req of c.requires ?? []) {
          if (ids.includes(req)) expect(ids.indexOf(req), `seed ${seed} ${req} before ${c.id}`).toBeLessThan(ids.indexOf(c.id));
        }
      }
    }
  });
});
