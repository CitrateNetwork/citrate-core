// =====================================================================
// citrate-core — PQ-SEND PS-2 (0.6.1): value sends and contract calls from the member account
//
// On a TOK1B network the wallet key (an EOA) moves no value and pays no fee, so Send, the
// contract reader's writes and FL join/withdraw go from the member's post-quantum account:
// core (src-tauri/src/lanes/l0/pq_call.rs) checks the call against the chain, builds it, has
// Citrate's sponsor pay the fee and opens ONE personal_sign ceremony over the operation's hash.
// This file holds the wire types, the plain-language lines the member approves (HIC-1) and thin
// calls. It never sees a key: the wallet signs inside the ceremony approval, and the ML-DSA-65
// member key signs in core only after core checked that wallet signature over the same hash.
//
// Data sources (Rule 7): pq_call_account (profile pqAccounts + chain RPC eth_getCode /
// eth_getBalance, and core's own record of unresolved calls), pq_call_prepare (chain RPC, sponsor,
// bundler), pq_call_submit (bundler eth_sendUserOperation), pq_call_status (bundler
// eth_getUserOperationReceipt). Missing receipts can also be recovered from the active
// chain's EntryPoint event, transaction receipt and canonical block (pq_receipt.rs).
//
// SEND-FIX (0.6.2). The wallet says the real reason a send cannot go (B1: no member account yet),
// never that an EOA pays gas on a member-account network (B2), and shows a Receive address only
// when it can receive (B3). A refusal is core's plain sentence; the service's own code travels
// beside it as `detail` for a details field and is never part of the sentence (B8). A send whose
// bundler answer was lost comes back as sent but not `confirmed`: the wallet follows its hash to
// a real outcome and a new call waits until then, so it cannot go out twice (LASTWORK F-11).
// =====================================================================
import type { CeremonyView } from "../bridge/types";
import { timeoutSentence, type PqSettled } from "./pqHold";

/** Mirrors Rust `PqCallAccount`. */
export interface PqCallAccount {
  available: boolean;
  reason: string | null;
  address: string | null;
  deployed: boolean;
  balanceWei: string | null;
  wallet: string | null;
  /** A call from this account that was sent with no known outcome (core's record), if any. */
  unresolved?: PqUnresolved | null;
  /** Earlier calls whose final outcome core has read (SEND-FIX2): each is shown once. */
  settled?: PqSettled[] | null;
}

/** Mirrors Rust `PqUnresolvedView`. */
export interface PqUnresolved {
  userOpHash: string;
  to: string;
  valueWei: string;
  transfer: boolean;
  sentAtSecs: number;
  /** The bundler accepted it and it is waiting for a block (SEND-FIX2). */
  accepted?: boolean;
  /** Seconds until it can no longer be included, at the latest: the hold ends by then. */
  endsInSecs?: number;
  /** False when core could not reach the bundler or the network on this read. */
  checked?: boolean;
}

/** Mirrors Rust `PqCallSent`. */
export interface PqCallSent {
  userOpHash: string;
  /** False when core sent the operation but could not read the bundler's answer. */
  confirmed: boolean;
  /** Core's sentence when `confirmed` is false. */
  note: string | null;
  /** The service's own code or text, for a details field. */
  detail: string | null;
}

/** A refusal from core: the plain sentence as `message`, the service's own code as `detail`. */
export class PqCallError extends Error {
  readonly detail: string | null;
  constructor(message: string, detail: string | null) {
    super(message);
    this.name = "PqCallError";
    this.detail = detail;
  }
}

/** Core rejects with `{ message, detail }` (Rust `CallRefusal`), an Error, or a string. */
export function toPqCallError(err: unknown): PqCallError {
  if (err instanceof PqCallError) return err;
  // SEND-FIX2 S4: a webview deadline that ran out is said in plain words; the raw text (the
  // command's name and the milliseconds) is the detail, never the sentence.
  if (err instanceof Error && err.name === "InvokeTimeout") {
    return new PqCallError(timeoutSentence((err as { command?: string }).command), err.message);
  }
  if (err && typeof err === "object") {
    const o = err as { message?: unknown; detail?: unknown };
    if (typeof o.message === "string") return new PqCallError(o.message, typeof o.detail === "string" && o.detail ? o.detail : null);
  }
  return new PqCallError(typeof err === "string" ? err : String(err), null);
}

/**
 * How the active network sends for this device (from one pq_call_account read):
 * - `unread`: not read yet, or the read failed. Nothing is assumed.
 * - `none`: the network has no member-account stack; the wallet key sends and pays gas.
 * - `no-account`: member accounts are needed and this device has none yet (made by the mint).
 * - `not-deployed`: the member account exists on this device but is not on the network yet.
 * - `ready`: the member account is on the network.
 */
export type PqRoute = "unread" | "none" | "no-account" | "not-deployed" | "ready";

export function pqRouteOf(acct: PqCallAccount | null): PqRoute {
  if (!acct) return "unread";
  if (!acct.available) return "none";
  if (!acct.address) return "no-account";
  return acct.deployed ? "ready" : "not-deployed";
}

/**
 * The route the Wallet may draw from: the stored one only once the wallet key and the balances
 * have been read on this network (the same read folds the route). Before that, and after a
 * network switch until the first read lands, it is `unread`, so the Wallet never shows the
 * previous network's way of sending or a receive address that may not hold value here.
 */
export function routeShown(route: PqRoute, walletRead: boolean): PqRoute {
  return walletRead ? route : "unread";
}

/** B1: why Send cannot go from this device right now. */
export const NO_MEMBER_ACCOUNT = "Sending needs your member account, and this device does not have one yet. Mint your membership first (Identity tab): the mint creates your member account.";
export const ACCOUNT_NOT_ON_NETWORK = "Your member account is not on the network yet, so it holds nothing to send. It is created by your first sponsored operation (the membership mint).";

/**
 * The reason Send is not available, or null when it can be tried. Checked before any balance
 * comparison, so a member with no member account is never told they exceed a balance (B1).
 */
export function sendBlocker(route: PqRoute, unresolved: { hash: string } | null): string | null {
  if (unresolved) {
    return `An earlier send (operation ${unresolved.hash}) has no confirmed outcome yet. A new send waits until it is known, so nothing goes out twice.`;
  }
  if (route === "no-account") return NO_MEMBER_ACCOUNT;
  if (route === "not-deployed") return ACCOUNT_NOT_ON_NETWORK;
  return null;
}

/**
 * The balance a typed amount is checked against: the balance of the account that will pay.
 * `ready`: the member account's (`liquid`). `none`: the wallet key's (`liquid`). Otherwise null:
 * the wallet does not know which account pays or it holds nothing, so core decides.
 */
export function payerBalance(route: PqRoute, liquid: number): number | null {
  return route === "ready" || route === "none" ? liquid : null;
}

/** B2: the line beside the Send button in the desktop app. Never claims an EOA pays gas here. */
export function sendHint(route: PqRoute): string {
  switch (route) {
    case "none":
      return "gas is paid from this wallet";
    case "ready":
      return "sent from your member account · the network fee is sponsored for members";
    case "no-account":
    case "not-deployed":
      return "sends go from your member account · the network fee is sponsored for members";
    case "unread":
      return "how this network sends is not read yet";
  }
}

/** B3: what Receive shows. An address only when value sent to it can arrive. */
export type ReceiveView = { kind: "address"; label: string; address: string } | { kind: "not-ready"; reason: string } | { kind: "unread" };

export function receiveView(route: PqRoute, pqAddr: string, walletKey: string): ReceiveView {
  switch (route) {
    case "none":
      return walletKey ? { kind: "address", label: "Wallet key on this device", address: walletKey } : { kind: "unread" };
    case "ready":
      return pqAddr ? { kind: "address", label: "Your member account", address: pqAddr } : { kind: "unread" };
    case "not-deployed":
      return {
        kind: "not-ready",
        reason:
          "Your member account is not on the network yet. It is created by your first sponsored operation (the membership mint). Until then a send to it is refused, so no address is shown.",
      };
    case "no-account":
      return {
        kind: "not-ready",
        reason:
          "On this network SALT is held by member accounts, and this device has no member account yet. The wallet key cannot receive SALT here. Mint your membership first (Identity tab).",
      };
    case "unread":
      return { kind: "unread" };
  }
}

/** Mirrors Rust `PqCallReady`. */
export interface PqCallReady {
  ceremony: CeremonyView;
  account: string;
  to: string;
  valueWei: string;
  data: string;
  deploying: boolean;
  paymaster: string;
  maxCostWei: string;
  userOpHash: string;
  expiresInSecs: number;
  /** Core's review of the call. Absent only from a core older than this field: a contract call
   *  without it is treated as raw (`reviewView`). */
  review?: CallReview;
}

/** Mirrors Rust `CallReview`: the call as core's transaction decoder reads it, or the raw call. */
export interface CallReview {
  /** The decoded action, or "Unrecognized". */
  action: string;
  destination: string;
  valueWei: string;
  selector: string | null;
  /** The whole calldata (`0x` for a plain send). */
  data: string;
  /** Core could not decode the call: approving needs the explicit raw acknowledgement. */
  requiresRawAck: boolean;
  /** Who asked, from core's closed list: "local-user", "agent:hermes" or "unknown requester". */
  origin: string;
}

/** Who proposed a call, as the webview names it to core (core maps anything else to unknown). */
export type CallOrigin = "agent:hermes";

/** Mirrors Rust `PqCallStatus` (the mint's shape). */
export type PqCallStatus =
  | { state: "pending" }
  | { state: "included"; success: boolean; transactionHash: string; blockNumber: string }
  // The network refused the bundle that carried the operation (the bundler's -32004 answer).
  // `dropped`: the bundler will not send it again. `message` is core's plain reason.
  | { state: "refused"; dropped: boolean; message: string; detail: string | null }
  // The bundler says it dropped the operation, but core read the account and its operation
  // number is used: an operation was included. Never shown as dropped (SEND-FIX2 round 2).
  | { state: "nonceUsed" };

export interface PqCallIo {
  mode: "sim" | "tauri";
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
}

export async function defaultPqCallIo(): Promise<PqCallIo> {
  const { BRIDGE_MODE } = await import("../bridge/mode");
  const { invoke } = await import("../bridge/tauri/invoke");
  return { mode: BRIDGE_MODE, invoke: (cmd, args) => invoke(cmd, args) };
}

const DESKTOP_ONLY = "Sending from your member account runs in the desktop app.";

/** SALT (18 decimals) from a decimal wei string, for display. Null when it is not a wei amount. */
export function saltFromWei(wei: string | null): number | null {
  if (wei === null || !/^\d+$/.test(wei)) return null;
  return Number(BigInt(wei)) / 1e18;
}

/** Exact SALT text for a wei amount (no float rounding), e.g. "1.5". */
export function saltText(wei: string): string {
  if (!/^\d+$/.test(wei)) return wei;
  const v = BigInt(wei);
  const whole = v / 10n ** 18n;
  const frac = (v % 10n ** 18n).toString().padStart(18, "0").replace(/0+$/, "");
  return frac ? `${whole}.${frac}` : whole.toString();
}

/** Whether the member must acknowledge raw data before approving: core says so, and a contract
 *  call that came back with no review at all is raw too (never shown as decoded). */
function isRaw(r: PqCallReady): boolean {
  return r.review ? r.review.requiresRawAck : r.data !== "0x";
}

/**
 * The ceremony view the wallet review draws for a member-account call. The ceremony itself signs
 * the operation's hash; what the member reads is the call inside it, as core decoded it: action,
 * target, value and who asked. A call core could not decode keeps `requiresRawAck`, so the review
 * shows the raw-data state and Approve waits for the acknowledgement (core's submit checks it
 * again).
 */
export function reviewView(r: PqCallReady): CeremonyView {
  const transfer = r.data === "0x";
  const raw = isRaw(r);
  const action = r.review?.action ?? (transfer ? `Send ${saltText(r.valueWei)} SALT to ${r.to}` : "Unrecognized");
  return {
    ...r.ceremony,
    origin: r.review?.origin ?? r.ceremony.origin,
    decoded: { action, destination: r.review?.destination ?? r.to, cost: `${saltText(r.review?.valueWei ?? r.valueWei)} SALT sent with the call; the network fee is sponsored` },
    requiresRawAck: raw,
  };
}

/** What the member approves, one line each, in plain words; every value is core's. */
export function callSummary(r: PqCallReady, label: string): string[] {
  const transfer = r.data === "0x";
  const lines: string[] = [];
  if (transfer) {
    lines.push(`Send ${saltText(r.valueWei)} SALT from your member account ${r.account} to ${r.to}.`);
  } else if (isRaw(r)) {
    // Never dressed as legible: the target, the value, the selector and every byte, as they are.
    lines.push(
      `Core cannot decode this call, so the raw data is shown. Target ${r.to}, from your member account ${r.account}.`,
      `Its calldata ${r.review?.selector ?? r.data.slice(0, 10)}, ${(r.data.length - 2) / 2} bytes, as it is: ${r.data}`,
      `The requester calls it "${label}". That name is theirs, not core's reading of the data.`,
      r.valueWei === "0" ? "It moves no SALT." : `It sends ${saltText(r.valueWei)} SALT with the call.`,
    );
  } else {
    lines.push(
      `${label}: ${r.review?.action ?? ""} Target ${r.to}, from your member account ${r.account}.`,
      r.valueWei === "0" ? "It moves no SALT." : `It sends ${saltText(r.valueWei)} SALT with the call.`,
    );
  }
  if (r.review && r.review.origin !== "local-user") lines.push(`Asked for by: ${r.review.origin}.`);
  lines.push(`Citrate's sponsor (paymaster ${r.paymaster}) pays the network fee. You pay no fee.`);
  if (r.deploying) lines.push("This first operation also creates your member account on the network.");
  lines.push(
    `Approving signs operation ${r.userOpHash} with your wallet key and this device's ML-DSA-65 member key, then sends it. The Signature Ceremony shows the same hash.`,
  );
  return lines;
}

export async function loadPqCallAccount(io: PqCallIo): Promise<PqCallAccount> {
  if (io.mode !== "tauri") {
    return { available: false, reason: DESKTOP_ONLY, address: null, deployed: false, balanceWei: null, wallet: null };
  }
  return io.invoke<PqCallAccount>("pq_call_account");
}

/** Check and build one call; returns it pending the member's approval. Signs nothing. */
export async function preparePqCall(io: PqCallIo, to: string, valueWei: string, data: string, origin?: CallOrigin): Promise<PqCallReady> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  try {
    // `origin` is named only when an agent proposed the call; without it core reads the member.
    return await io.invoke<PqCallReady>("pq_call_prepare", origin ? { to, valueWei, data, origin } : { to, valueWei, data });
  } catch (err) {
    throw toPqCallError(err);
  }
}

/**
 * The member approved: the ceremony signs with the wallet key, then core finishes and sends.
 *
 * Resolves with what is known: `confirmed` when the bundler accepted the operation, not confirmed
 * when core sent it but read no answer (LASTWORK F-11). A submit that outlives the webview's own
 * deadline is the same case seen from here: core may still be sending, so it is reported as sent
 * but unconfirmed under the hash the member approved, never as failed. Rejects only when nothing
 * went out: the signature was not made, or the bundler answered with a refusal.
 */
export async function approvePqCall(io: PqCallIo, r: PqCallReady, rawAck: boolean): Promise<PqCallSent> {
  let sig: { sigHex: string };
  try {
    sig = await io.invoke<{ sigHex: string }>("sign_approve", { id: r.ceremony.id, rawAck });
  } catch (err) {
    throw toPqCallError(err);
  }
  try {
    const sent = await io.invoke<Partial<PqCallSent> & { userOpHash: string }>("pq_call_submit", rawAck ? { ceremonyId: r.ceremony.id, sigHex: sig.sigHex, rawAck: true } : { ceremonyId: r.ceremony.id, sigHex: sig.sigHex });
    return { userOpHash: sent.userOpHash, confirmed: sent.confirmed ?? true, note: sent.note ?? null, detail: sent.detail ?? null };
  } catch (err) {
    if (err instanceof Error && err.name === "InvokeTimeout") {
      return {
        userOpHash: r.userOpHash,
        confirmed: false,
        note: `The call was signed and handed to Core to send, but Core did not answer in time. It may have been accepted. Core is checking operation ${r.userOpHash} and will show the outcome. Do not send it again until then.`,
        detail: err.message,
      };
    }
    throw toPqCallError(err);
  }
}

/** The member declined: reject the ceremony and drop the prepared call. Nothing was signed. */
export async function cancelPqCall(io: PqCallIo, r: PqCallReady): Promise<void> {
  try {
    await io.invoke("sign_reject", { id: r.ceremony.id });
  } finally {
    await io.invoke("pq_call_cancel", { ceremonyId: r.ceremony.id });
  }
}

export async function pqCallStatus(io: PqCallIo, userOpHash: string): Promise<PqCallStatus> {
  return io.invoke<PqCallStatus>("pq_call_status", { userOpHash });
}

/** One line for a call that was sent but whose bundler answer core could not read. */
export function unconfirmedLine(label: string, hash: string): string {
  return `${label} was sent, but its outcome is not confirmed yet (operation ${hash}). Core is checking. Do not send it again until the outcome shows.`;
}

/** One line for the status after sending. */
export function callStatusLine(label: string, s: PqCallStatus | null, hash: string): string {
  if (!s || s.state === "pending") return `${label} sent (operation ${hash}). Waiting for it to be included in a block.`;
  if (s.state === "refused") {
    return s.dropped
      ? `${label} was refused by the network and the bundler dropped it: ${s.message}. Operation ${hash} will not be sent again and nothing moved. You can start again.`
      : `${label} was refused by the network on its last try (${s.message}). The bundler still holds operation ${hash} and will try again. Do not send it again.`;
  }
  if (s.state === "nonceUsed") {
    return `${label}: an operation from your member account was included after operation ${hash} was sent. Core could not verify the outcome of that specific operation. Check your balance and activity, and send again only if you mean to send a second time.`;
  }
  if (s.success) return `${label} included in block ${s.blockNumber} (transaction ${s.transactionHash}).`;
  return `${label} was included in block ${s.blockNumber} (transaction ${s.transactionHash}), but the call reverted: nothing it would have done happened.`;
}
