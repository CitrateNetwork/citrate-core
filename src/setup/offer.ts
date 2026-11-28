// L3-WP04a red commit: the agent offer interface only (bodies land in the green commit).
import type { SetupRegistry } from "./registry";
import type { SetupOffer } from "./setupSlice";
import type { CardContext, CardStatus, SetupCardDef } from "./types";

export function plainReason(_raw: unknown): string | null {
  return null;
}
export function offerSetupCard(_input: { id: unknown; reason: unknown }, _deps?: { registry?: Pick<SetupRegistry, "get">; now?: number }): { offered: boolean; why?: string } {
  return { offered: false };
}
export function activeOffers(): SetupOffer[] {
  return [];
}
export function agentCardList(_cards: SetupCardDef[], _ctx: CardContext): { id: string; title: string; status: CardStatus; detail: string }[] {
  return [];
}
