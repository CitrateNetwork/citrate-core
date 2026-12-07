// =====================================================================
// citrate-core: the Train together read, slice "l8.trainTogether" (L8-WP11a)
//
// Holds two answers, each as read and nothing else (Rule 1):
//   - rounds: bridge.trainTogether.rounds(), command fl_together_rounds (the active profile's
//     flCoordinator, its signed GET /v1/rounds verified in core, the replay floor);
//   - payouts: core's payouts gate, command fl_payouts_status (readPayoutsGate, the same read the
//     FL network state uses).
// A read that fails keeps its reason; in the browser preview both fail with the preview's reason.
// In memory only: a round list is re-read, never restored from storage. The setup card
// (trainTogetherCard.ts) reads this slice's snapshot; the view (TrainTogetherView.tsx) refreshes it.
// =====================================================================
import { bridge } from "../../bridge";
import type { RoundCatalogEntry, TogetherRounds } from "../../bridge/lanes/l8";
import { isUnavailable } from "../../bridge/types";
import type { CardSlices } from "../../setup/types";
import { createSlice } from "../../shell/slices/createSlice";
import { registerSlice } from "../../shell/slices/registry";
import type { PayoutsGateStatus } from "../networkState";
import { readPayoutsGate } from "../useFlNetworkState";

export type Read<T> = { status: "notRead" } | { status: "loading" } | { status: "ready"; value: T } | { status: "failed"; reason: string };

export interface TrainTogetherState {
  rounds: Read<TogetherRounds>;
  payouts: Read<PayoutsGateStatus>;
}

export interface TrainTogetherReads {
  rounds(): Promise<TogetherRounds>;
  payouts(): Promise<PayoutsGateStatus>;
}

export const TRAIN_TOGETHER_SLICE_ID = "l8.trainTogether";

export const trainTogetherSlice = registerSlice({
  id: TRAIN_TOGETHER_SLICE_ID,
  lane: "L8",
  slice: createSlice<TrainTogetherState>({ rounds: { status: "notRead" }, payouts: { status: "notRead" } }),
});

export const defaultTrainTogetherReads: TrainTogetherReads = {
  rounds: () => bridge.trainTogether.rounds(),
  payouts: readPayoutsGate,
};

/** U+2014, by code so this file carries none. Older Unavailable messages joined their detail with it. */
const DASH = String.fromCharCode(0x2014);
/** Unavailable's fixed prefix (src/bridge/types.ts), then ": " (since #1379) or the older dash. */
const UNAVAILABLE_PREFIX = new RegExp(`^bridge domain "[^"]*" op "[^"]*" is unavailable in this build(?:: | ${DASH} )`);

/** A failure's reason in plain words: Unavailable's detail without its prefix, and no dash. */
function reasonOf(e: unknown): string {
  const m = e instanceof Error ? e.message : String(e);
  const plain = isUnavailable(e) ? m.replace(UNAVAILABLE_PREFIX, "") : m;
  return plain.split(DASH).map((x) => x.trim()).filter(Boolean).join(", ") || "the read failed";
}

let seq = 0;

/** Read both answers again. Only the newest refresh lands. */
export async function refreshTrainTogether(reads: TrainTogetherReads = defaultTrainTogetherReads): Promise<void> {
  const mine = ++seq;
  trainTogetherSlice.set({ rounds: { status: "loading" }, payouts: { status: "loading" } });
  const settle = <T,>(p: () => Promise<T>): Promise<Read<T>> => {
    let started: Promise<T>;
    try {
      started = p();
    } catch (e) {
      started = Promise.reject(e);
    }
    return started.then((value): Read<T> => ({ status: "ready", value }), (e: unknown): Read<T> => ({ status: "failed", reason: reasonOf(e) }));
  };
  const [rounds, payouts] = await Promise.all([settle(reads.rounds), settle(reads.payouts)]);
  if (mine === seq) trainTogetherSlice.set({ rounds, payouts });
}

const RANK: Record<RoundCatalogEntry["kind"], number> = { open: 0, cooperative: 1, group: 2 };

/** The public (open) rounds first, then cooperative, then group; stable within a kind. */
export function orderedRounds(rounds: RoundCatalogEntry[]): RoundCatalogEntry[] {
  return rounds.map((r, i) => [r, i] as const).sort(([a, i], [b, j]) => (RANK[a.kind] ?? 3) - (RANK[b.kind] ?? 3) || i - j).map(([r]) => r);
}

/** Citrate's public round: the first open round of a listed answer, or null. */
export function publicRound(r: TogetherRounds): RoundCatalogEntry | null {
  return r.state === "listed" ? (orderedRounds(r.rounds).find((x) => x.kind === "open") ?? null) : null;
}

const isRead = (v: unknown): boolean => typeof v === "object" && v !== null && typeof (v as { status?: unknown }).status === "string";

/** This slice's state from a setup card's snapshot, or null when missing or malformed. */
export function readTrainTogether(slices: CardSlices): TrainTogetherState | null {
  const s = slices[TRAIN_TOGETHER_SLICE_ID] as Partial<TrainTogetherState> | undefined;
  return s && isRead(s.rounds) && isRead(s.payouts) ? (s as TrainTogetherState) : null;
}
