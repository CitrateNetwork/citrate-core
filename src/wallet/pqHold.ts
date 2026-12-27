// =====================================================================
// citrate-core: SEND-FIX2 (0.6.2): the hold on new member-account calls, and how it ends
//
// While an earlier call from the member account has no known outcome, a new one waits, so the
// same call cannot go out twice (LASTWORK F-11, src-tauri/src/lanes/l0/pq_call.rs). This file
// holds the rules that make that hold end by itself and say when:
//
// - a hold belongs to one network and one member account. It does not hold the form on another
//   network, or for another account;
// - a hold has an end: core's own figure when core listed the call (`endsInSecs`: the end of the
//   sponsor's approval by the network's time), otherwise the sponsor's longest approval after it
//   was sent. Past that moment the form is usable again whatever else happens; core still checks
//   every new call itself before anything is signed (pq_call_prepare);
// - the Send card says that time, and offers "Check again".
//
// Data source (Rule 7): pq_call_account (`unresolved`, `settled`), folded by store.refreshWallet
// into AppState.pqUnresolved. Nothing here reads a clock but the caller's `nowMs`.
// =====================================================================

/** AppState.pqUnresolved: a member-account call sent with no known outcome yet. */
export interface PqHold {
  hash: string;
  to: string;
  valueWei: string;
  transfer?: boolean;
  label: string;
  sentAtMs: number;
  /** Core holds the record (pq_call_account.unresolved); false when only this session knows. */
  fromCore: boolean;
  /** When the hold ends at the latest (this device's clock). Absent: the longest approval after `sentAtMs`. */
  endsAtMs?: number;
  /** The bundler accepted the call and it is waiting for a block. */
  accepted?: boolean;
  /** False when core could not reach the bundler or the network on its last check. */
  checked?: boolean;
  /** The network the call was sent on (AppState.netKey). */
  net?: string;
  /** The member account that sent it. */
  account?: string;
}

/** The sponsor's longest approval (60 min) plus clock slack: the longest any hold lasts. */
export const PQ_HOLD_LONGEST_MS = 62 * 60_000;
/** How often the Wallet asks core to settle a hold while one is shown. */
export const PQ_HOLD_CHECK_MS = 30_000;

/** The moment the hold ends at the latest. */
export function holdEndsAtMs(h: PqHold): number {
  return typeof h.endsAtMs === "number" && Number.isFinite(h.endsAtMs) ? h.endsAtMs : h.sentAtMs + PQ_HOLD_LONGEST_MS;
}

/** Where the Wallet is looking: the active network and the member account read on it ("" = not read). */
export interface HoldScope {
  net: string;
  account: string;
}

/** The hold is for this network and this account (a hold without a scope is treated as local). */
export function holdInScope(h: PqHold, where: HoldScope): boolean {
  if (h.net !== undefined && h.net !== where.net) return false;
  if (h.account !== undefined && where.account && h.account.toLowerCase() !== where.account.toLowerCase()) return false;
  return true;
}

/**
 * The hold that keeps the Send form closed right now, or null. Null for no hold, for a hold of
 * another network or account, and for one past its end: after that moment the form opens again
 * and core alone decides (it refuses a new call itself while the earlier one can still land).
 */
export function holdHere(h: PqHold | null, where: HoldScope, nowMs: number): PqHold | null {
  if (!h || !holdInScope(h, where)) return null;
  return nowMs < holdEndsAtMs(h) ? h : null;
}

/** "about N min", never less than one. */
function aboutMinutes(ms: number): string {
  return `about ${Math.max(1, Math.ceil(ms / 60_000))} min`;
}

/** The clock time of `ms` on this device, hours and minutes. */
function clockTime(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

/** When the hold ends, for the member: a time on this device's clock and how long from now. */
export function holdEndText(h: PqHold, nowMs: number): string {
  const end = holdEndsAtMs(h);
  return `by ${clockTime(end)} at the latest (${aboutMinutes(end - nowMs)} from now)`;
}

/**
 * The Send card's line while a hold applies: what is being waited for, why, when the wait ends
 * at the latest, and that the member can ask again now.
 */
export function holdLine(h: PqHold, nowMs: number): string {
  const what = h.accepted
    ? `Your earlier ${h.label} (operation ${h.hash}) was accepted and is waiting for a block. A new send waits until it is in one, so nothing goes out twice.`
    : `An earlier send (operation ${h.hash}) has no confirmed outcome yet. A new send waits until it is known, so nothing goes out twice.`;
  const reach = h.checked === false ? " On the last check Core could not reach the bundler or the network." : "";
  return `${what} The wait ends ${holdEndText(h, nowMs)}, when that operation can no longer be included. Core checks by itself while the Wallet is open; Check again asks now.${reach}`;
}

/** Mirrors Rust `PqSettledView`: an earlier call's final outcome, shown once. */
export interface PqSettled {
  /** Journal timestamp and verified transaction, absent on older Core versions. */
  sentAtSecs?: number;
  transactionHash?: string | null;
  userOpHash: string;
  to: string;
  valueWei: string;
  transfer: boolean;
  outcome: "included" | "reverted" | "nonce-used" | "lapsed" | "dropped" | string;
  message: string;
  detail: string | null;
}

/** A webview deadline that ran out, in plain words (S4). The raw text stays the detail. */
const TIMEOUT_COPY: Record<string, string> = {
  pq_call_prepare: "Core did not finish preparing this call in time. Nothing was signed or sent. Try again in a moment.",
  pq_call_account: "Core could not read your member account in time. Nothing was signed or sent. Try again in a moment.",
};
const TIMEOUT_OTHER = "Core did not answer in time. Try again in a moment.";

/** The plain sentence for an InvokeTimeout of `command`. */
export function timeoutSentence(command: string | undefined): string {
  return (command && TIMEOUT_COPY[command]) || TIMEOUT_OTHER;
}
