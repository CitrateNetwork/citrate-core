// =====================================================================
// citrate-core: what the agent may do with setup cards (L3-WP04; the handlers behind the node MCP
// tools setup_card_offer and setup_cards_list, whose frozen schemas are in the L3 lane file 3.1;
// L1 registers them in the gateway with their HIC policy).
//
// The agent may suggest a card the card's owner marked agentOfferable, with a short plain-text
// reason. It can never complete a card: an offer is stored beside the card, and "done" still
// comes only from the card's own data source. Input comes from the agent, so every field is
// checked as untrusted.
// =====================================================================
import { evaluateCards } from "./progress";
import { setupRegistry, type SetupRegistry } from "./registry";
import { setupSlice, type SetupOffer } from "./setupSlice";
import type { CardContext, CardStatus, SetupCardDef } from "./types";

export const REASON_MAX = 140;

// C0 and C1 controls, zero-width and bidirectional formatting characters.
const INVISIBLE = /[\u0000-\u001f\u007f-\u009f\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/g;

/** Drop markup in one pass: everything from a "<" to the next ">" goes, and neither bracket is ever kept. */
function withoutMarkup(s: string): string {
  let out = "";
  let inTag = false;
  for (const ch of s) {
    if (ch === "<") inTag = true;
    else if (ch === ">") inTag = false;
    else if (!inTag) out += ch;
  }
  return out;
}

/** The reason as plain text: markup and invisible characters removed, spaces collapsed, trimmed. Null if empty or over 140. */
export function plainReason(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const text = withoutMarkup(raw)
    .replace(/\s+/g, " ")
    .replace(INVISIBLE, "")
    .replace(/ {2,}/g, " ")
    .trim();
  return text.length >= 1 && text.length <= REASON_MAX ? text : null;
}

/** setup_card_offer: suggest a card. Returns why when refused. */
export function offerSetupCard(
  input: { id: unknown; reason: unknown },
  deps: { registry?: Pick<SetupRegistry, "get">; now?: number } = {},
): { offered: boolean; why?: string } {
  const registry = deps.registry ?? setupRegistry;
  const def = typeof input?.id === "string" ? registry.get(input.id) : undefined;
  if (!def) return { offered: false, why: "no setup card with that id" };
  if (!def.agentOfferable) return { offered: false, why: "the agent may not suggest this card" };
  const reason = plainReason(input.reason);
  if (reason === null) return { offered: false, why: `the reason must be plain text, 1 to ${REASON_MAX} characters` };
  const offer: SetupOffer = { id: def.id, reason, at: deps.now ?? Date.now() };
  setupSlice.set((s) => ({ offers: [...s.offers.filter((o) => o.id !== def.id), offer] }));
  return { offered: true };
}

/** The agent's current suggestions, oldest first. */
export function activeOffers(): SetupOffer[] {
  return [...setupSlice.get().offers];
}

/** setup_cards_list: what the agent may read about each card (prerequisites read from `all`). */
export function agentCardList(cards: SetupCardDef[], ctx: CardContext, all: SetupCardDef[] = cards): { id: string; title: string; status: CardStatus; detail: string }[] {
  const evaluated = evaluateCards(cards, ctx, all);
  return cards.map((c) => {
    const p = evaluated.get(c.id);
    return { id: c.id, title: c.title, status: p?.status ?? "unavailable", detail: p?.detail ?? "" };
  });
}
