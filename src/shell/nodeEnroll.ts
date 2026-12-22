// =====================================================================
// citrate-core — L0-WP36 (PRODUCE-EARN-064): TOK1B producer enrollment, the app side.
//
// On a TOK1B network a member's node earns only when its proposer key is bound to the member's
// token in ValidatorRegistryV2 and the node mines to the member account (core
// src-tauri/src/lanes/l0/node_enroll.rs explains the chain rule). Core reads where enrollment
// stands (node_enroll_status) and builds each registry call with the node's own keys
// (node_enroll_next_call); the member approves each call in the wallet review like any
// member-account call (pq_call_prepare, HIC-1). Nothing here signs or sees a key.
//
// Enrollment needs a live member token only (not the bond), so it follows the mint directly.
// Unverified members keep a full node that does not produce; the card shows the sentence core
// returns ("Not producing: verify your ID to start producing and earning.").
//
// Data sources (Rule 7): node_enroll_status (MemberSBTv2, ValidatorRegistryV2 and eth_getCode of
// the P-256 verifier over the active profile's checked RPC; the node's proposer key, public part
// only), node_enroll_next_call (the same reads plus the node binary's `validator pq-keygen`).
// =====================================================================

import { publishEnrollStatus } from "../wallet/memberChain";

/** Mirrors Rust `EnrollState` (kebab-case). */
export type EnrollState =
  | "not-this-network"
  | "no-member-token"
  | "token-not-live"
  | "node-key-missing"
  | "network-not-open"
  | "node-of-another-token"
  | "keys-on-another-node"
  | "register-node"
  | "bind-keys"
  | "enrolled";

/** Mirrors Rust `EnrollStatus`. */
export interface EnrollStatus {
  state: EnrollState;
  /** Core's sentence for the node card. */
  sentence: string;
  /** "registerNode" | "bindKeys" when an approval is next. */
  step: string | null;
  holder: string | null;
  tokenId: string | null;
  edKey: string | null;
  nodeId: string | null;
  verifierDeployed: boolean | null;
  /** The ValidatorRegistryV2 read from the token (`slasher()`). */
  registry?: string | null;
}

/** Mirrors Rust `EnrollCall`: the input of pq_call_prepare. */
export interface EnrollCall {
  step: string;
  to: string;
  valueWei: string;
  data: string;
}

export interface EnrollIo {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
}

export async function readEnrollStatus(io: EnrollIo): Promise<EnrollStatus> {
  const status = await io.invoke<EnrollStatus>("node_enroll_status");
  // UI-RECONCILE-066: the setup cards read the last answer (slice l0.memberChain).
  publishEnrollStatus(status);
  return status;
}

export function nextEnrollCall(io: EnrollIo): Promise<EnrollCall> {
  return io.invoke<EnrollCall>("node_enroll_next_call");
}

/** The wallet review's title for a registry call. */
export function enrollReviewLabel(step: string): string {
  return step === "registerNode"
    ? "Producer enrollment · register this node (1 of 2)"
    : "Producer enrollment · bind this node's keys";
}

/**
 * The key under which an approval for this status is offered once per app session, or null when
 * no approval is due. Keyed by token, node and step, so step 2 is offered after step 1 lands and a
 * dismissed review is not re-opened by every poll.
 */
export function enrollOfferKey(s: EnrollStatus): string | null {
  if (!s.step || !s.tokenId || !s.nodeId) return null;
  return `${s.tokenId}:${s.nodeId}:${s.step}`;
}

/** The node may be armed to produce: the chain shows it enrolled. */
export function mayArm(s: EnrollStatus | null): boolean {
  return s?.state === "enrolled";
}

/** Short progress words for the onboarding surface: token -> enrolled -> earning. */
export function enrollProgress(s: EnrollStatus | null): "unknown" | "no-token" | "enrolling" | "enrolled" | "blocked" {
  if (!s) return "unknown";
  switch (s.state) {
    case "no-member-token":
    case "not-this-network":
      return "no-token";
    case "register-node":
    case "bind-keys":
    case "node-key-missing":
    case "network-not-open":
      return "enrolling";
    case "enrolled":
      return "enrolled";
    default:
      return "blocked";
  }
}

// ---------------------------------------------------------------------------------------------
// The enrollment driver. The Store supplies its member-account path through `EnrollHost` (an
// instance field there, so the Store's method surface does not change; SEAM-STORE).

/** What the driver needs from the Store. Nothing here signs: `prepare` builds the operation and
 *  `openReview` shows it for the member's approval (HIC-1). */
export interface EnrollHost {
  /** The member-account call path, or null when this network sends from the wallet key (no
   *  member account route) or this is not the desktop app. */
  pqIo(): Promise<EnrollIo | null>;
  /** Why a new member-account call must wait for an earlier one, or null. */
  earlierBlocks(io: EnrollIo): Promise<string | null>;
  /** pq_call_prepare for the call. */
  prepare(io: EnrollIo, call: EnrollCall): Promise<unknown>;
  /** Open the wallet review for the prepared call. */
  openReview(label: string, ready: unknown): void;
  /** A wallet review is open (the poll never opens a second one over it). */
  reviewOpen(): boolean;
  armed(): boolean;
  /** Arm the producer (the backend gate decides). */
  arm(): Promise<boolean>;
  now(): number;
}

/** Mirrors the onboarding hook contract (src/onboarding/onboardingHooks.ts, CORE-ONBOARD-064). */
export type EnrollHookPhase = "idle" | "running" | "needs-approval" | "done" | "failed" | "unavailable";
export interface EnrollHookState {
  phase: EnrollHookPhase;
  text: string;
  detail?: string | null;
}

export interface NodeEnrollment {
  /** The node poll's pass, at most once a minute (auto mode). */
  tick(): Promise<void>;
  /** Read, arm when enrolled, else open the next approval. Null off a member-account network. */
  enrollNodeIfReady(opts?: { auto?: boolean }): Promise<EnrollStatus | null>;
  /** The onboarding "producer-enrollment" hook: read() and run(). */
  hook: { read(): Promise<EnrollHookState>; run(): Promise<void> };
}

/** The onboarding phase for an enrollment status. `pendingReview`: this step's review is open. */
export function hookPhaseOf(s: EnrollStatus, pendingReview: boolean): EnrollHookPhase {
  switch (s.state) {
    case "enrolled":
      return "done";
    case "register-node":
    case "bind-keys":
      return pendingReview ? "needs-approval" : "idle";
    case "no-member-token":
      // The progress surface waits for the token itself; run() then has nothing to do.
      return "idle";
    case "node-key-missing":
    case "network-not-open":
      return "running";
    case "not-this-network":
      return "unavailable";
    default:
      return "failed";
  }
}

const TICK_MS = 60_000;

export function createNodeEnrollment(host: EnrollHost): NodeEnrollment {
  let readAt = -Infinity;
  let busy = false;
  const offered = new Set<string>();
  let openKey: string | null = null;

  async function enrollNodeIfReady(opts: { auto?: boolean } = {}): Promise<EnrollStatus | null> {
    if (busy) return null;
    busy = true;
    try {
      const io = await host.pqIo();
      if (!io) return null;
      const status = await readEnrollStatus(io);
      if (mayArm(status)) {
        openKey = null;
        if (!host.armed()) await host.arm().catch(() => false);
        return status;
      }
      const key = enrollOfferKey(status);
      if (!key) return status;
      if (opts.auto && (offered.has(key) || host.reviewOpen())) return status;
      if (await host.earlierBlocks(io)) return status;
      offered.add(key);
      const call = await nextEnrollCall(io);
      const ready = await host.prepare(io, call);
      host.openReview(enrollReviewLabel(call.step), ready);
      openKey = key;
      return status;
    } finally {
      busy = false;
    }
  }

  return {
    async tick() {
      if (busy || host.now() - readAt < TICK_MS) return;
      readAt = host.now();
      await enrollNodeIfReady({ auto: true }).catch(() => null);
    },
    enrollNodeIfReady,
    hook: {
      async read() {
        const io = await host.pqIo();
        if (!io) return { phase: "unavailable", text: "This network or device has no member account for producer enrollment." };
        const s = await readEnrollStatus(io);
        const pending = openKey !== null && openKey === enrollOfferKey(s) && host.reviewOpen();
        return { phase: hookPhaseOf(s, pending), text: s.sentence };
      },
      async run() {
        await enrollNodeIfReady();
      },
    },
  };
}

let active: NodeEnrollment | null = null;

/** Create the driver for the app's Store and keep it as the active one (for the onboarding hook). */
export function activateNodeEnrollment(host: EnrollHost): NodeEnrollment {
  active = createNodeEnrollment(host);
  return active;
}

/** The active driver (the Store's), or null before the Store exists. CORE-ONBOARD registers its
 *  "producer-enrollment" hook as `{ read: () => nodeEnrollment()!.hook.read(), run: ... }`. */
export function nodeEnrollment(): NodeEnrollment | null {
  return active;
}
