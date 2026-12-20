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

export function readEnrollStatus(io: EnrollIo): Promise<EnrollStatus> {
  return io.invoke<EnrollStatus>("node_enroll_status");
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
