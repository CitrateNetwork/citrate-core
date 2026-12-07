// L8-WP11a test fixtures: Train together answers in the shape fl_together_rounds returns
// (src/bridge/lanes/l8.ts). Test fixtures only (Rule 1): no surface imports this file.
import type { RoundCatalogEntry, TogetherRounds } from "../../bridge/lanes/l8";
import type { PayoutsGateStatus } from "../networkState";
import type { TrainTogetherState } from "../together/trainTogetherSlice";

export function entry(patch: Partial<RoundCatalogEntry> = {}): RoundCatalogEntry {
  return {
    roundId: "r-public-1",
    title: "Citrate public round",
    kind: "open",
    groupHash: null,
    baseModelSha256: "0x" + "a".repeat(64),
    startAdapterSha256: "0x" + "b".repeat(64),
    dataClass: "text",
    loraRank: 8,
    minParticipants: 2,
    opensAt: 1_790_000_000,
    closesAt: 1_790_600_000,
    leaseHours: 6,
    frlClusterId: "0x" + "c".repeat(64),
    ordinal: 1,
    configHash: "0x" + "d".repeat(64),
    terms: null,
    ...patch,
  };
}

export const TERMS = { url: "https://citrate.ai/fl/terms/r-public-1", sha256: "0x" + "e".repeat(64) };

export function listed(rounds: RoundCatalogEntry[]): TogetherRounds {
  return { state: "listed", operator: "Citrate", coordinatorUrl: "https://fl.citrate.ai", issuedAt: 1_790_000_100, rounds };
}

export const DARK: PayoutsGateStatus = { open: false, reason: "this network's profile does not open payouts" };

/** Every rounds answer the view and the card must handle, by name. */
export const ROUND_STATES: Record<string, TrainTogetherState["rounds"]> = {
  notRead: { status: "notRead" },
  loading: { status: "loading" },
  failed: { status: "failed", reason: "the browser preview cannot read or verify a coordinator's signed round list" },
  notPublished: { status: "ready", value: { state: "notPublished", reason: "the r1007 profile names no flCoordinator yet" } },
  networkNotReady: { status: "ready", value: { state: "networkNotReady", reason: "no active network profile" } },
  unreachable: { status: "ready", value: { state: "unreachable", operator: "Citrate", reason: "could not reach the coordinator (timed out)" } },
  notTrusted: { status: "ready", value: { state: "notTrusted", operator: "Citrate", reason: "the list is signed by another key" } },
  noOpenRound: { status: "ready", value: listed([entry({ roundId: "r-coop", title: "Cooperative round", kind: "cooperative" })]) },
  openNoTerms: { status: "ready", value: listed([entry()]) },
  openTerms: { status: "ready", value: listed([entry({ terms: TERMS })]) },
};

/** Every payouts answer. */
export const PAYOUT_STATES: Record<string, TrainTogetherState["payouts"]> = {
  notRead: { status: "notRead" },
  loading: { status: "loading" },
  failed: { status: "failed", reason: "the payouts gate is read by the desktop app" },
  dark: { status: "ready", value: DARK },
  open: { status: "ready", value: { open: true, reason: null } },
};
