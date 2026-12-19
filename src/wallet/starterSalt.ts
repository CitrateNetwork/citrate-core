// =====================================================================
// citrate-core: starter SALT for testing the network (FAUCET, owner decision D1, 2026-12-14)
//
// A new member's account starts with nothing it can send. Citrate's identity service sends a
// small fixed amount once per verified member to the member account it has on record, or, when
// identity runs its daily mode (FAUCET-064), once per verified member per rolling 24 hours: the
// card then reads "Daily SALT", says when to come back in local time, and reads again then. Core only
// asks (src-tauri/src/lanes/l0/starter_salt.rs): it names no recipient and no amount, signs
// nothing and holds no faucet key. The state and its sentence are core's; this file holds the
// wire type and thin calls.
//
// Data sources (Rule 7): starter_salt_status (identity API, GET /faucet/starter, the signed-in
// member's session), starter_salt_claim (identity API, POST /faucet/starter); `daily` and
// `nextEligibleAt` come from the same answers (identity's `period` and `nextEligibleAt`). The balance the
// Wallet shows stays the Wallet's own chain read.
// =====================================================================

export type StarterState =
  | "eligible"
  | "notVerified"
  | "noAccount"
  | "accountNotActive"
  | "notMember"
  | "pending"
  | "sent"
  | "refused"
  | "paused"
  | "empty"
  | "unavailable";

/** Mirrors Rust `StarterView`. */
export interface StarterView {
  state: StarterState;
  amountWei: string | null;
  account: string | null;
  txHash: string | null;
  reason: string | null;
  canClaim: boolean;
  message: string;
  /** identity offers the claim once a day (daily SALT), not once per member. */
  daily?: boolean;
  /** Daily SALT: when the next claim opens (ISO 8601, UTC), after a paid or closed claim. */
  nextEligibleAt?: string | null;
}

export interface StarterIo {
  mode: "sim" | "tauri";
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
}

export async function defaultStarterIo(): Promise<StarterIo> {
  const { BRIDGE_MODE } = await import("../bridge/mode");
  const { invoke } = await import("../bridge/tauri/invoke");
  return { mode: BRIDGE_MODE, invoke: (cmd, args) => invoke(cmd, args) };
}

/** Where the signed-in member's starter SALT stands. Null outside the desktop app: there is no
 *  identity session to ask with, and no made-up state is shown in its place. */
export async function loadStarterSalt(io: StarterIo): Promise<StarterView | null> {
  if (io.mode !== "tauri") return null;
  return io.invoke<StarterView>("starter_salt_status");
}

/** Ask for the starter SALT. Sends no address and no amount; a repeat is never paid twice. */
export async function claimStarterSalt(io: StarterIo): Promise<StarterView> {
  if (io.mode !== "tauri") throw new Error("Starter SALT is requested from the desktop app.");
  return io.invoke<StarterView>("starter_salt_claim");
}

/** The card is shown for every state a member can act on or needs to know; it stays out of the way
 *  when identity does not offer starter SALT. */
export function showsStarterCard(v: StarterView | null): boolean {
  return v !== null && v.state !== "unavailable";
}

/** A claim that is on its way is asked about again; every other state is final until the member acts. */
export function shouldPoll(v: StarterView | null): boolean {
  return v !== null && v.state === "pending";
}

/** What the card holds: the last answer, an error to show beside it, and whether identity has
 *  said starter SALT is offered (the latest answer was a state a member can read). */
export interface StarterCardState {
  view: StarterView | null;
  error: string | null;
  offered: boolean;
}

export const STARTER_CARD_START: StarterCardState = { view: null, error: null, offered: false };

/** An answer replaces the state and clears any error. */
export function afterStarterAnswer(_c: StarterCardState, v: StarterView | null): StarterCardState {
  return { view: v, error: null, offered: showsStarterCard(v) };
}

/** A failed call is shown only beside a state the card already has. Until identity has said
 *  starter SALT is offered (first read failed, signed out, session expired, route absent) there is
 *  nothing to warn about, so the card stays absent. */
export function afterStarterFailure(c: StarterCardState, e: unknown): StarterCardState {
  return c.offered ? { ...c, error: starterErrorText(e) } : { ...c, error: null };
}

/** `0x1234…abcd`. */
export function shortAccount(a: string): string {
  return a.length > 12 ? a.slice(0, 6) + "…" + a.slice(-4) : a;
}

/** Where the paid account is, as this screen can tell: the member account the Wallet shows
 *  (`here`), another one (`elsewhere`), or the Wallet has none to compare (`unknown`). */
export type StarterWhere = "here" | "elsewhere" | "unknown";

/** Which account identity pays, and whether it is the one this Wallet shows. Null when identity
 *  named no account. */
export function starterAccountNote(v: StarterView, walletAccount: string | null): { where: StarterWhere; text: string } | null {
  if (!showsStarterCard(v) || !v.account) return null;
  const onRecord = shortAccount(v.account);
  if (!walletAccount) return { where: "unknown", text: `Member account on record: ${onRecord}.` };
  if (walletAccount.toLowerCase() === v.account.toLowerCase()) {
    return { where: "here", text: `Member account on record: ${onRecord}, the one this Wallet shows.` };
  }
  const shown = shortAccount(walletAccount);
  return {
    where: "elsewhere",
    text:
      v.state === "sent"
        ? `It was sent to ${onRecord}. This Wallet shows a different member account (${shown}), so the balance on this screen does not change.`
        : `Citrate has ${onRecord} on record as your member account. This Wallet shows a different member account (${shown}), so the balance on this screen will not change.`,
  };
}

/** The short heading for a state. A payment reads as received only when it went to the member
 *  account this Wallet shows. */
export function starterHeading(v: StarterView, where: StarterWhere = "here"): string {
  if (v.daily) {
    switch (v.state) {
      case "eligible":
        return "Daily SALT";
      case "pending":
        return "Daily SALT requested";
      case "sent":
        return where === "here" ? "Daily SALT received" : "Daily SALT sent";
      case "paused":
        return "Daily SALT is paused";
      case "empty":
        return "The faucet is empty";
      case "refused":
        return "Daily SALT not sent";
      default:
        return "Daily SALT";
    }
  }
  switch (v.state) {
    case "eligible":
      return "Get starter SALT";
    case "pending":
      return "Starter SALT requested";
    case "sent":
      return where === "here" ? "Starter SALT received" : "Starter SALT sent";
    case "paused":
      return "Starter SALT is paused";
    case "empty":
      return "The faucet is empty";
    case "refused":
      return "Starter SALT not sent";
    case "unavailable":
      return "Starter SALT not available";
    default:
      return "Starter SALT";
  }
}

/** The claim button's words. */
export function starterClaimLabel(v: StarterView): string {
  return v.daily ? "Get daily SALT" : "Get starter SALT";
}

/** When the next daily claim opens, in milliseconds, or null when there is none to wait for. */
function nextOpensAt(v: StarterView): number | null {
  if (!v.daily || !v.nextEligibleAt || (v.state !== "sent" && v.state !== "refused")) return null;
  const t = Date.parse(v.nextEligibleAt);
  return Number.isFinite(t) ? t : null;
}

/** "at 9:30 AM", with "tomorrow" or the weekday when it is not today, in the member's own time. */
export function localWhen(ms: number, nowMs: number = Date.now()): string {
  const at = new Date(ms);
  const now = new Date(nowMs);
  const time = at.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(at) - day(now)) / 86_400_000);
  if (days <= 0) return `at ${time}`;
  if (days === 1) return `at ${time} tomorrow`;
  return `at ${time} on ${at.toLocaleDateString([], { weekday: "long" })}`;
}

/** Daily SALT, after a payment: "Come back at …", or null when the member may already ask (or
 *  identity runs the once-per-member mode). */
export function starterComeBack(v: StarterView, nowMs: number, fmt: (ms: number) => string = (ms) => localWhen(ms, nowMs)): string | null {
  const t = nextOpensAt(v);
  return t !== null && t > nowMs ? `Come back ${fmt(t)}.` : null;
}

/** The shortest wait before the card reads again for the next daily claim: the card's own poll
 *  interval (StarterSaltCard STARTER_POLL_MS). A device clock that runs ahead of identity's sees
 *  the next time as already past; without this floor the card would ask identity every second
 *  until the clocks agree. */
export const STARTER_REOPEN_FLOOR_MS = 30_000;

/** How long until the card should read again because the next daily claim opens (a second after
 *  it does, and never sooner than {@link STARTER_REOPEN_FLOOR_MS}), or null when there is nothing
 *  to wait for. */
export function starterReopenInMs(v: StarterView, nowMs: number): number | null {
  const t = nextOpensAt(v);
  return t === null ? null : Math.max(STARTER_REOPEN_FLOOR_MS, t - nowMs + 1_000);
}

/** The sentence for a failed call. Core's own sentences pass through; the bridge's deadline (a slow
 *  identity answer) gets plain words, because the request may already be recorded. */
export function starterErrorText(e: unknown): string {
  const m = e instanceof Error ? e.message : typeof e === "string" ? e : String(e);
  return /timed out after \d+ms/.test(m)
    ? "Citrate's identity service is taking longer than usual. If your request was recorded it is never paid twice. Check again in a minute."
    : m;
}
