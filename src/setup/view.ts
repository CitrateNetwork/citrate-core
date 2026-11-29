// citrate-core: what the setup pill, modal and rail show (L3-WP04b). Red-phase interface.
import type { CardProgress, CardContext, SetupCardDef, SetupId } from "./types";
import type { SetupOffer, SetupSliceState } from "./setupSlice";

export interface SetupEntry { def: SetupCardDef; p: CardProgress; dismissed: boolean; snoozed: boolean; offer: SetupOffer | null }
export interface SetupView { entries: SetupEntry[]; groups: { setup: SetupId; label: string; entries: SetupEntry[] }[]; count: { done: number; total: number }; offered: SetupEntry[]; next: SetupEntry[] }

export function setupView(_all: SetupCardDef[], _ctx: CardContext, _opts: { highControl: boolean; state: SetupSliceState; setup?: SetupId }): SetupView {
  return { entries: [], groups: [], count: { done: 0, total: 0 }, offered: [], next: [] };
}
