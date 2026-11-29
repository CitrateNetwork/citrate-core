// =====================================================================
// citrate-core: setup checklist cards, the frozen interface (L3-WP04, planset v060
// lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md section 3.1).
//
// Other lanes register their cards against these types. Shapes are frozen: a change here is a
// planset change first. Types only, plus the re-export of the two registry functions the lane
// file names on this module.
// =====================================================================
import type { ComponentType } from "react";
import type { AppState } from "../shell/state";

export type SetupId = "first-run" | "build" | "network" | "train";
export type CardStatus = "todo" | "running" | "done" | "blocked" | "unavailable";

export interface CardProgress {
  status: CardStatus;
  /** One sentence in UI-truth words; "unavailable" says what is missing, never a fake value. */
  detail: string;
  /** Rule 7: the data source that decided `status`, shown under "How we know". */
  source: string;
  /** 0..1 only when measured (download bytes, sync blocks); otherwise null. */
  pct: number | null;
}

export type CardAction =
  | { kind: "route"; label: string; route: string }
  | { kind: "run"; label: string; run: () => Promise<void> }
  | { kind: "modal"; label: string; body: ComponentType<{ onClose: () => void }> };

export type CardOwnerLane = "L1" | "L2" | "L3" | "L4" | "L5" | "L6" | "L7" | "L8";

export interface SetupCardDef {
  /** Stable, kebab-case, e.g. "local-model". */
  id: string;
  setup: SetupId;
  ownerLane: CardOwnerLane;
  /** "Node", "Agent", "Accounts", ... */
  eyebrow: string;
  title: string;
  /** One sentence: what this gives you. */
  why: string;
  teach: { changes: string; learnMore?: { label: string; route: string } };
  order: number;
  /** Card ids that must be done first. */
  requires?: string[];
  highControlOnly?: boolean;
  /** May the agent suggest this card (never complete it). */
  agentOfferable: boolean;
  /** Pure; no I/O. */
  progress: (ctx: CardContext) => CardProgress;
  action: CardAction;
}

/**
 * What a card's `progress` reads. `slices` is a snapshot of every registered slice
 * (src/shell/slices/registry.ts) keyed by its id, e.g. `slices["l5.models"]`; a card casts the
 * entry to its own lane's slice state.
 */
export type CardSlices = Readonly<Record<string, object | undefined>>;

export interface CardContext {
  s: AppState;
  slices: CardSlices;
  now: number;
}

export { registerSetupCard, listSetupCards } from "./registry";
