// L3-WP15 inbox source "setup". Data sources (Rule 7): each setup card's own progress source,
// evaluated over app state and every registered slice exactly as the setup pill does
// (src/setup/progress.ts evaluateCards), and the agent's suggestions in the setup slice
// (setupSlice.offers, session only; L3-WP14 adds the setup_card_offer tool that writes them).
//   - A card that turns done while the app runs is one "done" item ("<title> is done"), at the
//     time the change was seen (a card carries no time of its own). Cards already done when the
//     source starts add nothing, so a launch never floods the inbox.
//   - Each suggestion is one "setup" item at the suggestion's own time, with its reason. A card
//     that is done, dismissed or unknown is never suggested.
// Both open Agent > Setup. Neither is sticky: only core-backed approvals wait on the member.
import { store } from "../../shell/store";
import type { AppState } from "../../shell/state";
import { registeredSlices } from "../../shell/slices/registry";
import { cardContext, evaluateCards } from "../../setup/progress";
import { listSetupCards } from "../../setup/registry";
import { setupSlice, type SetupOffer } from "../../setup/setupSlice";
import type { CardStatus, SetupCardDef } from "../../setup/types";
import type { InboxItem, InboxSource } from "../types";

export const SETUP_ROUTE = "agent/setup";

const cut = (t: string, n: number) => (t.length <= n ? t : t.slice(0, n - 1).trimEnd() + "…");
const plain = (t: string) => t.replace(/[<>]/g, " ").replace(/\s+/g, " ").trim();

export interface SetupSourceDeps {
  state: () => AppState;
  cards: () => SetupCardDef[];
  offers: () => readonly SetupOffer[];
  dismissed: () => readonly string[];
  /** Calls `fn` whenever app state, a registered slice or the setup slice changes. */
  subscribe: (fn: () => void) => () => void;
  now: () => number;
}

/** One check: the items for cards that turned done since `last`, and the suggestions. */
export function setupItems(
  last: Map<string, CardStatus> | null,
  cards: SetupCardDef[],
  statuses: Map<string, { status: CardStatus; detail: string }>,
  offers: readonly SetupOffer[],
  dismissed: readonly string[],
  now: number,
): { items: InboxItem[]; seen: Map<string, CardStatus> } {
  const items: InboxItem[] = [];
  const seen = new Map<string, CardStatus>();
  for (const c of cards) {
    const p = statuses.get(c.id);
    if (!p) continue;
    seen.set(c.id, p.status);
    const before = last?.get(c.id);
    if (last !== null && p.status === "done" && before !== undefined && before !== "done") {
      items.push({
        id: `setup:${c.id}:done:${now}`,
        kind: "done",
        title: cut(plain(`${c.title} is done`), 64),
        detail: cut(plain(p.detail), 180),
        at: now,
        route: SETUP_ROUTE,
        sourceId: "setup",
        sticky: false,
        read: false,
      });
    }
  }
  for (const o of offers) {
    const c = cards.find((x) => x.id === o.id);
    if (!c || dismissed.includes(c.id) || statuses.get(c.id)?.status === "done") continue;
    const reason = plain(o.reason);
    items.push({
      id: `setup:${c.id}:offer:${o.at}`,
      kind: "setup",
      title: cut(plain(`Your agent suggests: ${c.title}`), 64),
      detail: cut(reason || plain(c.why), 180),
      at: o.at,
      route: SETUP_ROUTE,
      sourceId: "setup",
      sticky: false,
      read: false,
    });
  }
  return { items, seen };
}

export function createSetupSource(deps: SetupSourceDeps): InboxSource {
  return {
    id: "setup",
    start(push) {
      let last: Map<string, CardStatus> | null = null;
      const pushed = new Set<string>();
      const check = () => {
        const cards = deps.cards();
        const now = deps.now();
        const evaluated = evaluateCards(cards, cardContext(deps.state(), now), cards);
        const { items, seen } = setupItems(last, cards, evaluated, deps.offers(), deps.dismissed(), now);
        last = seen;
        // History items: each is pushed once; a later push of the same id would only repeat it.
        const fresh = items.filter((i) => !pushed.has(i.id));
        for (const i of fresh) pushed.add(i.id);
        if (fresh.length > 0) push(fresh);
      };
      check();
      return deps.subscribe(check);
    },
  };
}

export const setupSource: InboxSource = createSetupSource({
  state: () => store.getSnapshot(),
  cards: () => listSetupCards(),
  offers: () => setupSlice.get().offers,
  dismissed: () => setupSlice.get().dismissed,
  subscribe: (fn) => {
    // Not the inbox's own slice: this source writes it, and a write is not a setup change.
    const offs = [store.subscribe(fn), ...registeredSlices().filter((r) => r.id !== "l3.inbox").map((r) => r.slice.subscribe(fn))];
    return () => offs.forEach((off) => off());
  },
  now: () => Date.now(),
});
