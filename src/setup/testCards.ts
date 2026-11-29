// Test-only fixtures for src/setup/*.test.ts (never imported by app code).
import type { CardContext, CardProgress, SetupCardDef } from "./types";
import { freshState } from "../shell/state";

export function ctxFor(now = 1_000): CardContext {
  return { s: freshState("p1"), slices: {}, now };
}

export const todo = (source = "test fixture state"): CardProgress => ({ status: "todo", detail: "Not started yet.", source, pct: null });
export const done = (source = "test fixture state"): CardProgress => ({ status: "done", detail: "Finished.", source, pct: null });

/** A valid card; override any field. */
export function card(id: string, over: Partial<SetupCardDef> = {}): SetupCardDef {
  return {
    id,
    setup: "first-run",
    ownerLane: "L3",
    eyebrow: "Node",
    title: `Card ${id}`,
    why: "You get a working node.",
    teach: { changes: "Nothing changes on your computer." },
    order: 10,
    agentOfferable: false,
    progress: () => todo(),
    action: { kind: "route", label: "Open", route: "node/status" },
    ...over,
  };
}
