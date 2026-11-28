// =====================================================================
// citrate-core: the setup slice (L3-WP04)
//
// The framework's only state of its own: which cards the member dismissed or snoozed, which cards
// already celebrated, and the agent's current suggestions. A card's status is never stored here;
// it always comes from the card's data source (progress.ts).
// Registered with the L0 slice registry (src/shell/slices/registry.ts) in device scope:
// dismissed, snoozed and celebrated persist under citrate-core.v60.l3.setup; offers are session
// only. A saved entry is checked field by field after restore, so a hand-edited entry keeps only
// well-formed ids and times.
// =====================================================================
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";
import { CARD_ID_RE } from "./registry";
import type { CardStatus } from "./types";

export interface SetupOffer {
  id: string;
  /** Plain text, 1 to 140 characters (offer.ts plainReason). */
  reason: string;
  at: number;
}

export interface SetupSliceState {
  dismissed: string[];
  /** Card id to the time (unix ms) the snooze ends. */
  snoozed: Record<string, number>;
  celebrated: string[];
  offers: SetupOffer[];
}

const ids = (v: unknown): string[] => (Array.isArray(v) ? [...new Set(v.filter((x): x is string => typeof x === "string" && CARD_ID_RE.test(x)))] : []);

function times(v: unknown): Record<string, number> {
  const out: Record<string, number> = {};
  if (v == null || typeof v !== "object" || Array.isArray(v)) return out;
  for (const [k, t] of Object.entries(v)) if (CARD_ID_RE.test(k) && typeof t === "number" && Number.isFinite(t)) out[k] = t;
  return out;
}

export const setupSlice = registerSlice({
  id: "l3.setup",
  lane: "L3",
  slice: createSlice<SetupSliceState>({ dismissed: [], snoozed: {}, celebrated: [], offers: [] }),
  persist: { scope: "device", keys: ["dismissed", "snoozed", "celebrated"], storageKey: "citrate-core.v60.l3.setup" },
});

// The registry checks only the JSON kind of a restored value; check the contents here.
{
  const s = setupSlice.get();
  setupSlice.set({ dismissed: ids(s.dismissed), snoozed: times(s.snoozed), celebrated: ids(s.celebrated) });
}

export const setupActions = {
  dismiss(id: string): void {
    if (!setupSlice.get().dismissed.includes(id)) setupSlice.set((s) => ({ dismissed: [...s.dismissed, id] }));
  },
  restore(id: string): void {
    setupSlice.set((s) => {
      const snoozed = { ...s.snoozed };
      delete snoozed[id];
      return { dismissed: s.dismissed.filter((x) => x !== id), snoozed };
    });
  },
  isDismissed(id: string): boolean {
    return setupSlice.get().dismissed.includes(id);
  },
  snooze(id: string, until: number): void {
    setupSlice.set((s) => ({ snoozed: { ...s.snoozed, [id]: until } }));
  },
  isSnoozed(id: string, now: number): boolean {
    const until = setupSlice.get().snoozed[id];
    return typeof until === "number" && now < until;
  },
  /** True exactly once per card: the first time its status is "done". Records it (persisted). */
  takeCelebration(id: string, status: CardStatus): boolean {
    if (status !== "done" || setupSlice.get().celebrated.includes(id)) return false;
    setupSlice.set((s) => ({ celebrated: [...s.celebrated, id] }));
    return true;
  },
};
