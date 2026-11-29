// =====================================================================
// citrate-core: what the setup pill, modal and rail show (L3-WP04b, lanes/L3 section L3-WP04)
//
// Every registered card is evaluated over the full registry first; only then is the list
// filtered for display (one setup, high-control-only cards hidden while high control is off).
// So a prerequisite that sits in another setup, or on a hidden card, is read from its own data
// source and named by its title, never "a step this build does not have".
//   - count: the visible cards whose data source says done, out of every visible card (a card
//     the member hid still counts, so the pill never claims a finish that did not happen);
//   - offered: the agent's suggestions for visible cards that are not done, hidden or snoozed
//     (the member's choice wins over a suggestion), oldest first;
//   - next: up to two visible cards to act on now (todo or running, not hidden, not snoozed,
//     not already offered).
// =====================================================================
import { useEffect, useReducer } from "react";
import type { AppState } from "../shell/state";
import { registeredSlices } from "../shell/slices/registry";
import { cardContext, evaluateCards } from "./progress";
import { listSetupCards, visibleSetupCards } from "./registry";
import { setupSlice, type SetupOffer, type SetupSliceState } from "./setupSlice";
import type { CardContext, CardProgress, SetupCardDef, SetupId } from "./types";

export const SETUP_LABELS: Readonly<Record<SetupId, string>> = { "first-run": "First run", build: "Build", network: "Network", train: "Train together" };

export interface SetupEntry {
  def: SetupCardDef;
  p: CardProgress;
  dismissed: boolean;
  snoozed: boolean;
  offer: SetupOffer | null;
}

export interface SetupView {
  entries: SetupEntry[];
  groups: { setup: SetupId; label: string; entries: SetupEntry[] }[];
  count: { done: number; total: number };
  offered: SetupEntry[];
  next: SetupEntry[];
}

export function setupView(all: SetupCardDef[], ctx: CardContext, opts: { highControl: boolean; state: SetupSliceState; setup?: SetupId }): SetupView {
  const evaluated = evaluateCards(all, ctx, all);
  const shown = visibleSetupCards(all, opts).filter((c) => opts.setup === undefined || c.setup === opts.setup);
  const { dismissed, snoozed, offers } = opts.state;
  const entries: SetupEntry[] = shown.map((def) => {
    const until = snoozed[def.id];
    return {
      def,
      p: evaluated.get(def.id) as CardProgress,
      dismissed: dismissed.includes(def.id),
      snoozed: typeof until === "number" && ctx.now < until,
      offer: offers.find((o) => o.id === def.id) ?? null,
    };
  });
  // A card waiting on a high-control-only card the member cannot see says how to reach it.
  const hidden = new Set(all.filter((c) => !shown.includes(c) && c.highControlOnly && !opts.highControl).map((c) => c.id));
  for (const e of entries) {
    if (e.p.status !== "blocked") continue;
    const first = (e.def.requires ?? []).find((r) => evaluated.get(r)?.status !== "done");
    if (first && hidden.has(first)) e.p = { ...e.p, detail: `${e.p.detail} It shows when high control is on.` };
  }
  const count = { done: entries.filter((e) => e.p.status === "done").length, total: entries.length };
  const byId = new Map(entries.map((e) => [e.def.id, e]));
  const offered = [...offers]
    .sort((a, b) => a.at - b.at)
    .map((o) => byId.get(o.id))
    .filter((e): e is SetupEntry => e !== undefined && e.p.status !== "done" && !e.dismissed && !e.snoozed);
  const next = entries
    .filter((e) => (e.p.status === "todo" || e.p.status === "running") && !e.dismissed && !e.snoozed && !offered.includes(e))
    .slice(0, 2);
  const groups = (Object.keys(SETUP_LABELS) as SetupId[])
    .map((setup) => ({ setup, label: SETUP_LABELS[setup], entries: entries.filter((e) => e.def.setup === setup) }))
    .filter((g) => g.entries.length > 0);
  return { entries, groups, count, offered, next };
}

/** The live view: re-renders when app state or any registered slice changes. */
export function useSetupView(s: AppState, highControl: boolean): SetupView {
  const state = setupSlice.use();
  const [, changed] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    const offs = registeredSlices().map((r) => r.slice.subscribe(changed));
    return () => offs.forEach((off) => off());
  }, []);
  // Re-render when the earliest snooze ends, so the card comes back on time.
  const now = Date.now();
  const ends = Object.values(state.snoozed).filter((t) => t > now);
  const soonest = ends.length > 0 ? Math.min(...ends) : null;
  useEffect(() => {
    if (soonest === null) return;
    const t = setTimeout(changed, Math.min(soonest - Date.now() + 50, 2 ** 31 - 1));
    return () => clearTimeout(t);
  }, [soonest]);
  return setupView(listSetupCards(), cardContext(s, now), { highControl, state });
}
