// =====================================================================
// citrate-core: starter SALT for testing the network (FAUCET, owner decision D1, 2026-12-14)
//
// A new member's account starts with nothing it can send. Citrate's identity service sends a
// small fixed amount once per verified member to the member account it has on record. Core only
// asks (src-tauri/src/lanes/l0/starter_salt.rs): it names no recipient and no amount, signs
// nothing and holds no faucet key. The state and its sentence are core's; this file holds the
// wire type and thin calls.
//
// Data sources (Rule 7): starter_salt_status (identity API, GET /faucet/starter, the signed-in
// member's session), starter_salt_claim (identity API, POST /faucet/starter). The balance the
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

/** The short heading for a state. */
export function starterHeading(v: StarterView): string {
  switch (v.state) {
    case "eligible":
      return "Get starter SALT";
    case "pending":
      return "Starter SALT requested";
    case "sent":
      return "Starter SALT received";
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

/** The sentence for a failed call. Core's own sentences pass through; the bridge's deadline (a slow
 *  identity answer) gets plain words, because the request may already be recorded. */
export function starterErrorText(e: unknown): string {
  const m = e instanceof Error ? e.message : typeof e === "string" ? e : String(e);
  return /timed out after \d+ms/.test(m)
    ? "Citrate's identity service is taking longer than usual. If your request was recorded it is never paid twice. Check again in a minute."
    : m;
}
