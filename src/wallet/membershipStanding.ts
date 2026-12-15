// =====================================================================
// citrate-core: the member's own membership standing (L0-WP29, owner decision D4)
//
// Citrate's sponsor answers every KYC or membership refusal with one code, so a third party
// learns nothing about a member. Core asks identity with the member's OWN session which
// situation is theirs and says that, with the next step. The mapping from a standing to its
// sentence is ONE function, in core (src-tauri/src/lanes/l0/membership_standing.rs `copy_for`);
// this file holds the wire types and thin calls and writes no member-facing sentence of its own.
//
// Data source (Rule 7): the `membership_standing` command: identity
// GET /membership/standing[/0x<account>] and GET /membership/stark/commitment (the member's own
// session), the chain (eth_getCode of the member account, balanceOf on the membership contract)
// and whether this device holds a member key. A pure read.
//
// An identity service without the standing route gives `copy: null`: nothing is shown and
// nothing is guessed.
// =====================================================================

/** Mirrors Rust `membership_standing::Kyc`. */
export type StandingKyc =
  | "not_started"
  | "started"
  | "pending"
  | "needs_review"
  | "rejected"
  | "revoked"
  | "expired"
  | "not_adult"
  | "no_person"
  | "person_revoked"
  | "verified"
  | "unknown";

/** Mirrors Rust `StandingCopy`: the sentence, the next step, and a stable code for support. */
export interface StandingCopy {
  code: string;
  text: string;
  next: string | null;
  ok: boolean;
}

/** Mirrors Rust `Facts`. `null` is "not read", never "no". */
export interface StandingFacts {
  signedIn: boolean;
  kyc: StandingKyc;
  memberKey: boolean | null;
  account: "bound" | "not_bound" | "conflict" | "unknown";
  deployed: boolean | null;
  commitment: "none" | "queued" | "committed" | "revoked" | "unknown";
  minted: boolean | null;
}

/** Mirrors Rust `StandingView`. */
export interface StandingView {
  /** False on a network with no member accounts. */
  applies: boolean;
  /** Null when core does not know enough to say. */
  copy: StandingCopy | null;
  facts: StandingFacts;
  /** The sponsor's own code from the last refused mint, for a details field only. */
  detail: string | null;
}

export interface StandingIo {
  mode: "sim" | "tauri";
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
}

export async function defaultStandingIo(): Promise<StandingIo> {
  const { BRIDGE_MODE } = await import("../bridge/mode");
  const { invoke } = await import("../bridge/tauri/invoke");
  return { mode: BRIDGE_MODE, invoke: (cmd, args) => invoke(cmd, args) };
}

/**
 * The signed-in member's standing, or null when there is none to show: outside the desktop app,
 * on a network with no member accounts, when core does not know enough to say, or when the read
 * failed. Never throws: a status line that cannot be read is simply not shown.
 */
export async function loadMembershipStanding(io: StandingIo): Promise<StandingView | null> {
  if (io.mode !== "tauri") return null;
  try {
    const v = await io.invoke<StandingView>("membership_standing");
    return v && v.applies && v.copy ? v : null;
  } catch {
    return null;
  }
}

/** Standing codes whose next step is to verify (again): the surface offers the verify action. */
const VERIFY_CODES = new Set(["kyc_not_started", "kyc_started", "kyc_rejected", "kyc_revoked", "kyc_expired", "kyc_not_adult", "kyc_no_person"]);

/** Whether the next step for this standing is the identity verification flow. */
export function standingNeedsVerify(v: StandingView | null): boolean {
  return !!v?.copy && VERIFY_CODES.has(v.copy.code);
}

/**
 * Whether a refusal's details are the sponsor's KYC or membership code (for a surface that
 * shows its own refusal, such as the starter card, and wants the standing beside it).
 */
export function isKycRefusal(detail: string | null | undefined): boolean {
  return !!detail && detail.startsWith("sponsor:") && detail.split(/\s+/).includes("kyc_refused");
}
