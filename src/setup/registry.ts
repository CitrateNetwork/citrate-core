// L3-WP04a red commit: the registry interface only (bodies land in the green commit).
import type { SetupCardDef, SetupId } from "./types";

export interface SetupRegistry {
  register(def: SetupCardDef): void;
  list(setup?: SetupId): SetupCardDef[];
  get(id: string): SetupCardDef | undefined;
}

export function createSetupRegistry(): SetupRegistry {
  return { register: () => undefined, list: () => [], get: () => undefined };
}

const shared = createSetupRegistry();
export function registerSetupCard(def: SetupCardDef): void {
  shared.register(def);
}
export function listSetupCards(setup?: SetupId): SetupCardDef[] {
  return shared.list(setup);
}
export function visibleSetupCards(cards: SetupCardDef[], _opts: { highControl: boolean }): SetupCardDef[] {
  return cards;
}
