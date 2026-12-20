// =====================================================================
// citrate-core — recovery guardians for the member account (GUARDIANS-064, 0.6.4)
//
// Optional, never part of onboarding: pay -> KYC -> member token -> bond never waits on it.
// A guardian is another member, named by their member account address. Core reads that
// account's key pair from the network and sets it as a guardian of this member's account in one
// sponsored, member-approved call (rotate on the account itself). Any `threshold` of the
// guardians can together start moving the account to new keys; that waits 14 days, and this
// device can stop it in that time. Names stay on this device.
//
// Data sources (Rule 7): every figure is core's (`pq_guardians_status`, which reads the member
// account and each guardian's account over the checked chain RPC); approval and sending reuse
// the member-account call path (`sign_approve`, `pq_call_submit`, `pq_call_status`).
// =====================================================================
import { approvePqCall, cancelPqCall, pqCallStatus, toPqCallError, type PqCallIo, type PqCallReady, type PqCallSent, type PqCallStatus } from "./pqCall";

/** Mirrors Rust `GuardianView`. */
export interface GuardianView {
  keyHash: string;
  cosigner: string;
  address: string | null;
  name: string | null;
  stillMatches: boolean | null;
}

/** Mirrors Rust `GuardiansStatus`. */
export interface GuardiansStatus {
  available: boolean;
  reason: string | null;
  account: string | null;
  deployed: boolean;
  guardians: GuardianView[];
  threshold: number;
  recoveryDelaySecs: number;
  pendingRecovery: { configHash: string; executeAfterSecs: number } | null;
  summary: string;
  myGuardianAddress: string | null;
}

/** Mirrors Rust `GuardianCandidate`. */
export interface GuardianCandidate {
  address: string;
  keyHash: string;
  cosigner: string;
}

/** One guardian the member is adding. */
export interface GuardianDraft {
  address: string;
  name: string;
}

export const MIN_GUARDIANS = 2;
export const MAX_GUARDIANS = 5;
/** The slots the setup opens with: three people, any two. */
export const DEFAULT_SLOTS = 3;

/** Core's default: two of two or three, a majority of four or five (Rust `default_threshold`). */
export function defaultThreshold(n: number): number {
  if (n < MIN_GUARDIANS) return 0;
  return Math.max(2, Math.floor(n / 2) + 1);
}

export const WHAT_GUARDIANS_DO =
  "Recovery guardians are people you trust who also use Citrate. If you lose this device, enough of them together can move your member account to your new device. Nothing moves for 14 days, and in that time this device can stop it. Guardians cannot spend from your account, and setting them up is optional.";

export const HOW_TO_GET_AN_ADDRESS =
  "Ask each person for the guardian address shown on their Citrate Core under Wallet, Recovery guardians. It is their member account address.";

export const RECOVERY_LATER =
  "Starting a recovery from a new device arrives in a later Core update. The guardians you set now are the ones who will be able to approve it.";

/** The headline the card shows; core's summary unless the account is not readable yet. */
export function cardHeadline(s: GuardiansStatus | null): string {
  if (!s) return "Reading your guardians…";
  if (!s.available) return "Recovery guardians are not available on this network.";
  if (!s.account) return "Your member account is created with your membership mint. You can add guardians after that.";
  if (!s.deployed) return "Your member account goes on the network with your membership mint. You can add guardians after that.";
  return s.summary;
}

/** "Any 2 of your 3 guardians", "Both of your 2 guardians". */
export function planLine(n: number, threshold: number): string {
  if (n === 0) return "No guardians.";
  if (threshold === n) return n === 2 ? "Both of your 2 guardians are needed." : `All ${n} of your guardians are needed.`;
  return `Any ${threshold} of your ${n} guardians can help.`;
}

/** The waiting recovery, in plain words, with its date in the member's locale. */
export function pendingLine(executeAfterSecs: number, nowSecs: number): string {
  const when = new Date(executeAfterSecs * 1000).toLocaleString();
  if (executeAfterSecs <= nowSecs) {
    return `A recovery of this account was started and can be finished now (since ${when}). If you did not ask your guardians for this, stop it right away.`;
  }
  return `A recovery of this account was started. It can finish after ${when}. If you did not ask your guardians for this, stop it.`;
}

/** Checks a draft list before core is asked (core checks again against the network). */
export function draftProblem(drafts: GuardianDraft[], ownAccount: string | null): string | null {
  const filled = drafts.filter((d) => d.address.trim() !== "");
  if (filled.length < MIN_GUARDIANS) return `Add at least ${MIN_GUARDIANS} guardians. A single guardian can never start a recovery.`;
  if (filled.length > MAX_GUARDIANS) return `At most ${MAX_GUARDIANS} guardians here.`;
  const seen = new Set<string>();
  for (const d of filled) {
    const a = d.address.trim().toLowerCase();
    if (!/^0x[0-9a-f]{40}$/.test(a)) return `"${d.address.trim()}" is not an address (0x followed by 40 hex digits).`;
    if (ownAccount && a === ownAccount.toLowerCase()) return "That is your own member account. A guardian must be someone else.";
    if (seen.has(a)) return "The same address is listed twice.";
    seen.add(a);
  }
  return null;
}

/** A short form of a long hex value for display. */
export function shortAddr(a: string): string {
  return a.length > 14 ? `${a.slice(0, 6)}…${a.slice(-4)}` : a;
}

const DESKTOP_ONLY = "Recovery guardians are set up in the desktop app.";

export async function loadGuardians(io: PqCallIo): Promise<GuardiansStatus> {
  if (io.mode !== "tauri") {
    return { available: false, reason: DESKTOP_ONLY, account: null, deployed: false, guardians: [], threshold: 0, recoveryDelaySecs: 0, pendingRecovery: null, summary: "", myGuardianAddress: null };
  }
  return io.invoke<GuardiansStatus>("pq_guardians_status");
}

export async function checkGuardian(io: PqCallIo, address: string): Promise<GuardianCandidate> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<GuardianCandidate>("pq_guardians_check", { address: address.trim() });
}

/** Build the setup (signs nothing); the member approves it with {@link approveGuardianCall}. */
export async function prepareGuardians(io: PqCallIo, drafts: GuardianDraft[], threshold?: number): Promise<PqCallReady> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  const guardians = drafts.filter((d) => d.address.trim() !== "").map((d) => ({ address: d.address.trim(), name: d.name.trim() }));
  try {
    return await io.invoke<PqCallReady>("pq_guardians_prepare", threshold === undefined ? { guardians } : { guardians, threshold });
  } catch (err) {
    throw toPqCallError(err);
  }
}

/** Build the stop of a waiting recovery (signs nothing). */
export async function prepareStopRecovery(io: PqCallIo): Promise<PqCallReady> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  try {
    return await io.invoke<PqCallReady>("pq_guardians_stop_recovery_prepare");
  } catch (err) {
    throw toPqCallError(err);
  }
}

/** The member approved: sign with the wallet key and the member key, then send (pq_call_submit). */
export function approveGuardianCall(io: PqCallIo, r: PqCallReady): Promise<PqCallSent> {
  return approvePqCall(io, r, false);
}

/** The member declined: nothing is signed. */
export function cancelGuardianCall(io: PqCallIo, r: PqCallReady): Promise<void> {
  return cancelPqCall(io, r);
}

export function guardianCallStatus(io: PqCallIo, hash: string): Promise<PqCallStatus> {
  return pqCallStatus(io, hash);
}

/** One line after sending, from the call's status. */
export function sentLine(s: PqCallStatus | null, hash: string): string {
  if (!s || s.state === "pending") return `Sent (operation ${shortAddr(hash)}). Waiting for the network to include it.`;
  if (s.state === "refused") return `The network refused it: ${s.message}. Nothing changed. You can try again.`;
  if (s.state === "nonceUsed") return "An operation from your account was included; reading your guardians again.";
  return s.success ? "Done. Your guardians are updated on the network." : "The network included it, but it reverted: nothing changed. You can try again.";
}
