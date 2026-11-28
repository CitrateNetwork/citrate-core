// L3-WP04a red commit: the progress interface only (bodies land in the green commit).
import type { AppState } from "../shell/state";
import type { CardContext, CardProgress, SetupCardDef } from "./types";

export function cardContext(s: AppState, now: number): CardContext {
  return { s, slices: {}, now };
}
export function cardProgress(def: SetupCardDef, ctx: CardContext): CardProgress {
  return def.progress(ctx);
}
export function evaluateCards(_cards: SetupCardDef[], _ctx: CardContext): Map<string, CardProgress> {
  return new Map();
}
export function setupCount(_cards: SetupCardDef[], _ctx: CardContext): { done: number; total: number } {
  return { done: 0, total: 0 };
}
export function pillLabel(_c: { done: number; total: number }): string {
  return "";
}
