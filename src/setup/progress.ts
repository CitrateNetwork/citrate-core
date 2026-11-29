// =====================================================================
// citrate-core: setup card progress (L3-WP04)
//
// A card's status comes only from its own `progress`, which reads named state (Rule 7) and does
// no I/O. This module never trusts it blindly:
//   - a progress that throws or returns a malformed value reads "unavailable", never "done";
//   - a progress that names no data source reads "unavailable" (Rule 7);
//   - "unavailable" always says what is missing and never carries a percentage;
//   - a card whose prerequisite is not done reads "blocked", unless its own source says done or
//     unavailable (finishing the prerequisite would not make a missing feature appear).
// The pill counts only "done" (setupCount); "running", "blocked" and "unavailable" never count.
// =====================================================================
import type { AppState } from "../shell/state";
import { registeredSlices } from "../shell/slices/registry";
import type { CardContext, CardProgress, CardSlices, CardStatus, SetupCardDef } from "./types";

const STATUSES: readonly CardStatus[] = ["todo", "running", "done", "blocked", "unavailable"];

/** The context every card's progress reads: app state, a snapshot of every registered slice, now. */
export function cardContext(s: AppState, now: number): CardContext {
  const slices: Record<string, object> = {};
  for (const r of registeredSlices()) slices[r.id] = r.slice.get();
  return { s, slices: slices as CardSlices, now };
}

const unavailable = (detail: string, source: string): CardProgress => ({ status: "unavailable", detail, source, pct: null });

/** One card's progress, checked. Never throws. */
export function cardProgress(def: SetupCardDef, ctx: CardContext): CardProgress {
  let p: unknown;
  try {
    p = def.progress(ctx);
  } catch (e) {
    return unavailable(`This step could not read its state (${e instanceof Error ? e.message : String(e)}).`, `${def.id} progress`);
  }
  const v = p as Partial<CardProgress> | null;
  const pctOk = v != null && (v.pct === null || (typeof v.pct === "number" && Number.isFinite(v.pct) && v.pct >= 0 && v.pct <= 1));
  if (v == null || !STATUSES.includes(v.status as CardStatus) || typeof v.detail !== "string" || typeof v.source !== "string" || !pctOk) {
    return unavailable("This step reported a state this build does not understand.", `${def.id} progress`);
  }
  const source = v.source.trim();
  if (source === "") return unavailable("This step does not name its data source, so it cannot be shown as done.", `${def.id} progress`);
  if (v.status === "unavailable") {
    const detail = v.detail.trim() || `Not available in this build: ${source} did not say what is missing.`;
    return unavailable(detail, source);
  }
  return { status: v.status as CardStatus, detail: v.detail, source, pct: v.pct as number | null };
}

/**
 * The progress of each of `cards`, with "blocked" applied where a prerequisite is not done.
 * Prerequisites are read from `all` as well (the full registry when `cards` is filtered for
 * display), so a step in another setup, or one hidden while high control is off, is evaluated
 * from its own source instead of reading as missing.
 */
export function evaluateCards(cards: SetupCardDef[], ctx: CardContext, all: SetupCardDef[] = cards): Map<string, CardProgress> {
  const known = new Map<string, SetupCardDef>();
  for (const c of [...cards, ...all]) if (!known.has(c.id)) known.set(c.id, c);
  const own = new Map([...known.values()].map((c) => [c.id, cardProgress(c, ctx)]));
  const out = new Map<string, CardProgress>();
  for (const c of cards) {
    const p = own.get(c.id) as CardProgress;
    const unmet = (c.requires ?? []).filter((r) => own.get(r)?.status !== "done");
    if (p.status === "done" || p.status === "unavailable" || unmet.length === 0) {
      out.set(c.id, p);
      continue;
    }
    const first = known.get(unmet[0]);
    const detail = first ? `Finish "${first.title}" first.` : `Waits on a step this build does not have (${unmet[0]}).`;
    out.set(c.id, { status: "blocked", detail, source: p.source, pct: null });
  }
  return out;
}

/** How many of `cards` are done, out of how many (prerequisites read from `all`). */
export function setupCount(cards: SetupCardDef[], ctx: CardContext, all: SetupCardDef[] = cards): { done: number; total: number } {
  const evaluated = evaluateCards(cards, ctx, all);
  let done = 0;
  for (const c of cards) if (evaluated.get(c.id)?.status === "done") done++;
  return { done, total: cards.length };
}

/** The header pill text, e.g. "Setup 3/9". */
export function pillLabel(c: { done: number; total: number }): string {
  return `Setup ${c.done}/${c.total}`;
}
