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

/** This computer's FL worker key, address only (src-tauri/src/lanes/l8/fl_worker_key.rs `WorkerKeyStatus`). */
export interface WorkerKeyStatus {
  /** `0x` + 40 lowercase hex: this computer's address on a round roster. */
  address: string;
  /** When the key was made, ms since the epoch. */
  createdAt: number;
}

/** What the member wallet signs, once, to link it to this computer's worker key (`BindingRequest`). */
export interface WorkerBindingRequest {
  chainId: number;
  /** The address book's WorkMarket the binding names. */
  market: string;
  /** This computer's worker key address. */
  device: string;
  wallet: string;
  /** `0x` + 64 hex: the 32-byte message for `personal_sign`, computed in core. */
  digest: string;
}

/** The join file v1 exactly as core signs it (`JoinRequest`; citrate-compute-pool's JSON names). */
export interface WorkerJoinFile {
  v: number;
  chain_id: number;
  ledger: string;
  cluster_id: string;
  device: string;
  label: string;
  /** Unix seconds. */
  issued_at: number;
  binding: { wallet: string; market: string; signature: string };
  signature: string;
}

/** What a join file is made for: a round's ledger and cluster, this computer's name, and the
 *  wallet's binding signature from the signing ceremony. */
export interface WorkerJoinArgs {
  chainId: number;
  ledger: string;
  clusterId: string;
  label: string;
  wallet: string;
  bindingSignature: string;
}

/** L8-WP11d: the three enrollment steps for this computer (L8-WP05 commands). */
export interface WorkerEnrollDomain {
  /** This computer's worker key address, or null before it is set up. Data source: command
   *  `fl_worker_key_status` (`<app data>/fl-work/worker-key.sealed`). */
  workerKeyStatus(): Promise<WorkerKeyStatus | null>;
  /** Make this computer's worker key, once; only its address comes back. Data source: command
   *  `fl_worker_key_create` (OS RNG, sealed under the work key). */
  workerKeyCreate(): Promise<WorkerKeyStatus>;
  /** The message `wallet` signs to link itself to this computer. Signs nothing. Data source:
   *  command `fl_worker_binding_request` (the worker key and the build's address book). */
  workerBindingRequest(wallet: string): Promise<WorkerBindingRequest>;
  /** The join file, signed by this computer's worker key after core checks the wallet's
   *  signature. Sends nothing. Data source: command `fl_worker_join_request`. */
  workerJoinRequest(args: WorkerJoinArgs): Promise<WorkerJoinFile>;
}

export interface TrainTogetherDomain extends WorkerEnrollDomain {
  /**
   * The rounds a member can join, public round first, or why none.
   * Data source: command `fl_together_rounds` (the active profile's flCoordinator, its signed
   * GET /v1/rounds verified in core, the per-network replay floor).
   */
  rounds(): Promise<TogetherRounds>;
}
