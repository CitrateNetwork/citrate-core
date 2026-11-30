// L8 bridge namespace `bridge.trainTogether` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// the guided train-together flow, the coordinator and the worker. L8 owns this file and its two impls, src/bridge/tauri/l8.ts and
// src/bridge/sim/l8.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member names its data source (Rule 7) and lands with both impls: the tauri one invokes a
// registered L8 command, the sim one answers honestly or throws `Unavailable` (src/bridge/types.ts),
// never an invented value (Rule 1). Types only in this file.

/** A hash-pinned reference to a round's published terms. `null` on a round: not published yet. */
export interface RoundTerms {
  url: string;
  /** `0x` + 64 lowercase hex: the SHA-256 the terms document must have. */
  sha256: string;
}

/** One round, as the coordinator signed it (src-tauri/src/lanes/l8/fl_catalog.rs). */
export interface RoundCatalogEntry {
  roundId: string;
  title: string;
  kind: "open" | "cooperative" | "group";
  groupHash: string | null;
  baseModelSha256: string;
  startAdapterSha256: string;
  dataClass: string;
  loraRank: number;
  minParticipants: number;
  opensAt: number;
  closesAt: number;
  leaseHours: number;
  frlClusterId: string;
  ordinal: number;
  configHash: string;
  terms: RoundTerms | null;
}

/** What Train together can list (src-tauri/src/lanes/l8/fl_together.rs `TogetherRounds`). */
export type TogetherRounds =
  | { state: "notPublished"; reason: string }
  | { state: "networkNotReady"; reason: string }
  | { state: "unreachable"; operator: string; reason: string }
  | { state: "notTrusted"; operator: string; reason: string }
  | { state: "listed"; operator: string; coordinatorUrl: string; issuedAt: number; rounds: RoundCatalogEntry[] };

export interface TrainTogetherDomain {
  /**
   * The rounds a member can join, public round first, or why none.
   * Data source: command `fl_together_rounds` (the active profile's flCoordinator, its signed
   * GET /v1/rounds verified in core, the per-network replay floor).
   */
  rounds(): Promise<TogetherRounds>;
}
