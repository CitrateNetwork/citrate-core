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

/** The member's data for a round (fl_together_consent.rs `DataChoice`). */
export type DataChoice = { kind: "conversations"; max: number } | { kind: "dataset"; dataset: string; version: number };

/** A compute share preset (fl_work.rs `ShareLevel`). */
export type ShareLevel = "light" | "balanced" | "full";

/** What the member picked in the three steps (`TogetherChoice`). */
export interface TogetherChoice {
  roundId: string;
  data: DataChoice;
  share: ShareLevel;
}

/** The round as the member reviewed it (`ReviewedRound`). */
export interface ReviewedRound {
  roundId: string;
  /** Who runs the coordinator, from the verified round list (`flCoordinator.operator`, #1468). */
  operator: string;
  title: string;
  dataClass: string;
  baseModelSha256: string;
  startAdapterSha256: string;
  configHash: string;
  leaseHours: number;
  closesAt: number;
}

/** The one card (`TogetherPlan`): the member agrees to exactly `words`; core keeps the plan. */
export interface TogetherPlan {
  round: ReviewedRound;
  data: DataChoice;
  share: ShareLevel;
  words: string[];
  createdAt: number;
  /** `0x` + 64 hex: SHA-256 over the round, data, share and words. */
  consentHash: string;
}

/** What an approved card wrote (`TogetherReceipt`). */
export interface TogetherReceipt {
  roundId: string;
  consentHash: string;
  /** True only when the training worker is installed; never in this build. */
  trainingScheduled: boolean;
  note: string;
}

/** What a stop did (`WithdrawReceipt`): every failed step, and notes such as no worker running. */
export interface TogetherWithdrawn {
  roundId: string;
  problems: string[];
  notes: string[];
}

/** What the coordinator reports about one round (src-tauri/src/lanes/l8/fl_round_detail.rs), or why it is unknown. */
export type CoordinatorReport =
  | { leased: number; submitted: number; verified: number; rejected: number; bundlePublished: boolean; readAt: number }
  | { unknown: string };

/** What the chain records for one round (FederatedRoundLedger.getRound), or why it is unknown. */
export type ChainRecord =
  | { status: "absent" | "committed" | "accepted" | "rejected"; block: number; deadlineBlock?: number; recordDigest?: string }
  | { unknown: string };

/** One event from this computer's training worker (fl_worker_events.rs). */
export interface WorkerEvent {
  seq: number;
  at: number;
  roundId: string | null;
  kind: "registered" | "leased" | "declined" | "trained" | "submitted" | "verified" | "rejected" | "stopped";
  detail: string;
  leaseId?: string;
  deltaHash?: string;
}

/** One listed round's live view: each outside source checked on its own. */
export interface RoundDetail {
  entry: RoundCatalogEntry;
  coordinator: CoordinatorReport;
  frl: ChainRecord;
  /** The worker's events for this round; empty while the worker is not in this build. */
  mine: WorkerEvent[];
  /** In the coordinator's list read now; false when core used the entry it saw while the round
   *  was listed (the round has closed, or the list could not be read). */
  listed: boolean;
}

export interface TrainTogetherDomain {
  /**
   * The rounds a member can join, public round first, or why none.
   * Data source: command `fl_together_rounds` (the active profile's flCoordinator, its signed
   * GET /v1/rounds verified in core, the per-network replay floor).
   */
  rounds(): Promise<TogetherRounds>;
  /**
   * The one card for a choice; writes nothing. Data source: command `fl_together_plan` (the
   * verified round list read now; core keeps the plan).
   */
  plan(choice: TogetherChoice): Promise<TogetherPlan>;
  /**
   * Write the approved card's records, all or none. Only the core-rendered card's approve calls
   * this, with the hash of the card it showed. Data source: command `fl_together_consent_apply`.
   */
  apply(consentHash: string): Promise<TogetherReceipt>;
  /** Stop taking part in a round (no card). Data source: command `fl_together_withdraw`. */
  withdraw(roundId: string): Promise<TogetherWithdrawn>;
  /**
   * One listed round's live view. Data source: command `fl_round_detail` (the signed round list
   * read now, the coordinator's signed GET /v1/rounds/{id}, FederatedRoundLedger.getRound on the
   * profile's pinned ledger at one block).
   */
  roundDetail(roundId: string): Promise<RoundDetail>;
}
