// =====================================================================
// citrate-core — TOK1B membership mint from the member's PQAccount (ERC-4337, ML-DSA-65 + wallet key; owner R8 item 5)
//
// Core (src-tauri/src/lanes/l0/membership_pq_mint.rs) proves membership on this device, builds the
// mint as a UserOperation from the member's hybrid PQAccount, has Citrate's sponsor pay for it, and
// opens ONE personal_sign ceremony over the operation's hash. This file holds the wire types, the
// plain-language summary the member approves (HIC-1), and thin calls. It never sees a key: the
// wallet signs inside the ceremony approval, and the ML-DSA-65 member key signs in core only after core
// checked that wallet signature over the same hash.
// =====================================================================
import type { CeremonyView } from "../bridge/types";
import { ACTIVE_PROFILE } from "../network/profile";
import { recordUiError } from "../shell/errorRing";
import { toPqCallError } from "../wallet/pqCall";
import { STARK_PROGRESS_EVENT, isAddress, type StarkIo, type StarkStage } from "./starkMembership";

/** Mirrors Rust `PqAccountView`. */
export interface PqAccountView {
  address: string | null;
  guardians: number;
}

/** Mirrors Rust `PqBindReady`: the account's identity binding, done or waiting for approval. */
export interface PqBindReady {
  bound: boolean;
  account: string;
  ceremony: CeremonyView | null;
  digest: string | null;
  expiresInSecs: number;
}

/** Mirrors Rust `PqMintReady`. */
export interface PqMintReady {
  ceremony: CeremonyView;
  account: string;
  deploying: boolean;
  mintContract: string;
  paymaster: string;
  maxCostWei: string;
  userOpHash: string;
  proofBytes: number;
  proveMs: number;
  expiresInSecs: number;
}

/** Mirrors Rust `PqMintSent` (its service `detail` stays in Core's answer, never on the card). */
export interface PqMintSent {
  userOpHash: string;
  /** Unix seconds when the sponsor's approval of the operation ends; 0 when core could not read it. */
  validUntilSecs: number;
  /** UI-RECONCILE-066 (#1989): sent, but the bundler's answer was unclear. Not a failure: the card
   * follows the receipt and the chain. An older Core never sets it (read as false). */
  outcomeUnknown: boolean;
}

/** Mirrors Rust `PqMintStatus`. */
export type PqMintStatus =
  | { state: "pending" }
  | { state: "included"; success: boolean; transactionHash: string; blockNumber: string }
  /** The bundler has no record of the operation (its record does not survive a restart). Not a
   * refusal and not an outcome. `detail` is the bundler's own code and text, for diagnostics. */
  | { state: "noRecord"; detail: string }
  /** The last send was refused for `reason` (core's sentence); the bundler tries again. */
  | { state: "retrying"; reason: string; detail: string }
  /** The bundler dropped the operation for `reason` and will not send it. */
  | { state: "dropped"; reason: string; detail: string }
  /** Not in a block, for a reason this version does not know. */
  | { state: "unexplained"; detail: string };

const DESKTOP_ONLY = "The membership mint runs in the desktop app.";

/** What the member approves, one line each, in plain words. Nothing here is a guess: every value
 * comes from core's prepared operation. */
export function mintSummary(r: PqMintReady): string[] {
  const lines = [
    `Mint your Citrate membership to your member account ${r.account}, which your ML-DSA-65 member key and your wallet key sign for.`,
    `It calls the membership contract ${r.mintContract} with a private membership proof made on this device (${Math.round(r.proofBytes / 1024)} KB, ${r.proveMs} ms).`,
    `Citrate's sponsor (paymaster ${r.paymaster}) pays the network fee. You pay nothing.`,
  ];
  if (r.deploying) lines.push("This first operation also creates your member account on the network.");
  lines.push(
    `Approving signs operation ${r.userOpHash} with your wallet key and this device's ML-DSA-65 member key, then sends it. The Signature Ceremony shows the same hash.`,
  );
  return lines;
}

/** What the member approves to register the account with their identity (HIC-1). Citrate's
 * sponsor pays for the mint only for an account registered with a verified identity. */
export function bindSummary(r: PqBindReady): string[] {
  return [
    `Register your member account ${r.account} with your Citrate identity, so Citrate's sponsor can pay for your membership mint.`,
    "No funds move and nothing is sent to the network: identity checks the account's signature and records the link.",
    `Approving signs ${r.digest ?? ""} with your wallet key and this device's ML-DSA-65 member key. The Signature Ceremony shows the same hash.`,
  ];
}

/** The recovery warning for an account without guardians (ADR PQB-12). */
export const NO_GUARDIANS_WARNING =
  "Your member account has no recovery guardians yet. Its ML-DSA-65 key is kept only in this device's keychain: if that is lost, the account and the membership minted to it cannot be recovered.";

export async function loadPqAccount(io: StarkIo): Promise<PqAccountView> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<PqAccountView>("membership_pq_account");
}

/** Make sure identity holds the account's binding; returns it pending approval when it does not. */
export async function preparePqBind(io: StarkIo): Promise<PqBindReady> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<PqBindReady>("membership_pq_bind_prepare");
}

function checkMembershipRequest(c: CeremonyView): void {
  if (!ACTIVE_PROFILE?.chainId || c.chainId !== ACTIVE_PROFILE.chainId || c.origin !== "local-user" || c.kind !== "personal_sign" || c.requiresRawAck)
    throw new Error("This request does not match the current membership network or approval. Check setup and review again.");
}

/** The member approved: the ceremony signs with the wallet key, then core finishes and registers. */
export async function approvePqBind(io: StarkIo, r: PqBindReady, active: () => boolean = () => true): Promise<boolean> {
  if (!r.ceremony) return r.bound;
  if ((await loadPqAccount(io)).address?.toLowerCase() !== r.account.toLowerCase() || !active())
    throw new Error("Your member account changed. Review the link again.");
  checkMembershipRequest(r.ceremony);
  const sig = await io.invoke<{ sigHex: string }>("sign_approve", { id: r.ceremony.id, rawAck: false });
  if (!active()) throw new Error("The membership session ended. Review the link again.");
  const done = await io.invoke<PqBindReady>("membership_pq_bind_submit", {
    ceremonyId: r.ceremony.id,
    sigHex: sig.sigHex,
  });
  return done.bound && done.account.toLowerCase() === r.account.toLowerCase();
}

/** The member declined: reject the ceremony and drop the pending binding. Nothing was signed. */
export async function cancelPqBind(io: StarkIo, r: PqBindReady): Promise<void> {
  if (!r.ceremony) return;
  try {
    await io.invoke("sign_reject", { id: r.ceremony.id });
  } finally {
    await io.invoke("membership_pq_mint_cancel", { ceremonyId: r.ceremony.id });
  }
}

/** Prove, build and sponsor the mint; returns it pending the member's approval. Always unlistens. */
export async function preparePqMint(
  io: StarkIo,
  attestor: string,
  onStage: (stage: StarkStage) => void,
): Promise<PqMintReady> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  if (!isAddress(attestor)) throw new Error("Enter your attestor's address (0x and 40 hex characters).");
  const unlisten = await io.listen(STARK_PROGRESS_EVENT, onStage);
  try {
    return await io.invoke<PqMintReady>("membership_pq_mint_prepare", { attestor: attestor.trim() });
  } finally {
    unlisten();
  }
}

/** The member approved: the ceremony signs with the wallet key, then core finishes and sends. */
export async function approvePqMint(io: StarkIo, r: PqMintReady, beforeSubmit?: () => void): Promise<PqMintSent> {
  checkMembershipRequest(r.ceremony);
  const sig = await io.invoke<{ sigHex: string }>("sign_approve", { id: r.ceremony.id, rawAck: false });
  beforeSubmit?.();
  const sent = await io.invoke<{ userOpHash: string; validUntilSecs?: number; outcomeUnknown?: boolean }>("membership_pq_mint_submit", {
    ceremonyId: r.ceremony.id,
    sigHex: sig.sigHex,
  });
  return {
    userOpHash: sent.userOpHash,
    validUntilSecs: typeof sent.validUntilSecs === "number" ? sent.validUntilSecs : 0,
    outcomeUnknown: sent.outcomeUnknown === true,
  };
}

/**
 * The line the card shows for a failed step. Core refuses a mint with `{ message, detail }`: the
 * sentence for the member, and the answering service's own code and text. The card has no details
 * field, so the code goes to the local diagnostics ring (it leaves the device only in a report the
 * member builds) and the sentence is shown alone.
 */
export function mintFailure(e: unknown): string {
  const detail = mintFailureDetail(e);
  if (detail) recordUiError("membership mint: " + detail);
  return mintFailureText(e);
}

/** The sentence of [`mintFailure`] alone; records nothing. */
export function mintFailureText(e: unknown): string {
  if (e && typeof e === "object" && !(e instanceof Error) && typeof (e as { message?: unknown }).message !== "string") {
    return "The membership step failed, and Core got no reason it can show.";
  }
  return toPqCallError(e).message;
}

function mintFailureDetail(e: unknown): string | null {
  return e && typeof e === "object" ? toPqCallError(e).detail : null;
}

/** The member declined: reject the ceremony and drop the prepared mint. Nothing was signed. */
export async function cancelPqMint(io: StarkIo, r: PqMintReady): Promise<void> {
  try {
    await io.invoke("sign_reject", { id: r.ceremony.id });
  } finally {
    await io.invoke("membership_pq_mint_cancel", { ceremonyId: r.ceremony.id });
  }
}

export async function pqMintStatus(io: StarkIo, userOpHash: string): Promise<PqMintStatus> {
  // PqMintStatus renames the variant tag, but the native Included fields retain snake_case.
  type Included = { state: "included"; success: boolean; transaction_hash: string; block_number: string };
  const receipt = await io.invoke<PqMintStatus | Included>("membership_pq_mint_status", { userOpHash });
  if (receipt.state !== "included" || !("transaction_hash" in receipt)) return receipt;
  return { state: "included", success: receipt.success, transactionHash: receipt.transaction_hash, blockNumber: receipt.block_number };
}

/** UI-RECONCILE-066: the receipt is asked every 4 s; the chain (identity standing plus
 * MemberSBTv2.balanceOf of the member account) at most this often. */
export const RECEIPT_POLL_MS = 4000;
export const CHAIN_POLL_MS = 12_000;

/** One check of a sent mint (UI-RECONCILE-066). */
export interface MintCheck {
  /** The receipt's answer, or the previous one when the read failed. */
  status: PqMintStatus | null;
  /** The receipt read failed (Citrate's gate refuses an anonymous receipt read with -32001). */
  receiptUnread: boolean;
  /** That failure, for the diagnostics ring and for the line when the chain is unread too. */
  receiptError: unknown;
  /** The chain's answer when it was read: true minted, false not yet, null not read. */
  minted: boolean | null;
}

/**
 * Check a sent mint: its receipt first, then the chain when the receipt does not settle it and the
 * send was unclear or the receipt could not be read. `readMinted` is the chain read (the card passes
 * `membership_standing`'s `facts.minted`); a failed read is null, never "not minted".
 */
export async function checkSentMint(io: StarkIo, hash: string, prev: PqMintStatus | null, unknown: boolean, readMinted: () => Promise<boolean | null>): Promise<MintCheck> {
  let status = prev;
  let receiptUnread = false;
  let receiptError: unknown = null;
  try {
    status = await pqMintStatus(io, hash);
  } catch (e) {
    receiptUnread = true;
    receiptError = e;
  }
  let minted: boolean | null = null;
  const settled = status !== null && (status.state === "included" || status.state === "dropped");
  if (!settled && (unknown || receiptUnread)) {
    minted = await readMinted().catch(() => null);
  }
  return { status, receiptUnread, receiptError, minted };
}

/** How long the card waits before the next check: the chain is asked on the slower clock. */
export function mintPollMs(f: { unknown: boolean; receiptUnread: boolean }): number {
  return f.unknown || f.receiptUnread ? CHAIN_POLL_MS : RECEIPT_POLL_MS;
}

/** What the card knows beside the receipt (UI-RECONCILE-066). */
export interface MintFollow {
  /** The send's answer was unclear. */
  unknown?: boolean;
  /** The receipt could not be read. */
  receiptUnread?: boolean;
  /** The chain shows the token (true), not yet (false), or was not read (null/undefined). */
  minted?: boolean | null;
}

/** After this long without a block the card stops saying only "waiting". */
export const LATE_AFTER_SECS = 300;
/** Past the end of the sponsor's approval, before the card says the mint can no longer be
 * included (this device's clock and the network's may differ). */
export const INCLUSION_SLACK_SECS = 120;
/** The card stops asking for the receipt this long after sending. */
export const STATUS_POLL_MAX_SECS = 900;

/** Where a sent mint that has no receipt stands: within the first minutes, past them, or past the
 * end of the sponsor's approval (the network refuses the operation after that). */
export type MintWait = "waiting" | "late" | "lapsed";

/** `validUntilSecs` 0 means the approval's end was not read: such a mint is never called lapsed. */
export function mintWait(sentAtSecs: number, validUntilSecs: number, nowSecs: number): MintWait {
  if (validUntilSecs > 0 && nowSecs > validUntilSecs + INCLUSION_SLACK_SECS) return "lapsed";
  return nowSecs - sentAtSecs > LATE_AFTER_SECS ? "late" : "waiting";
}

/**
 * One line for the status after sending. A mint with no receipt says what Core knows and no
 * more. An older bundler answers only "no receipt yet", so those lines name no cause; a newer one
 * says when it has no record of the operation, when a send was refused and is tried again, and
 * when the operation was dropped, and the line says that in core's words (`reason`).
 */
export function statusLine(s: PqMintStatus | null, hash: string, wait: MintWait = "waiting", checking = true, follow: MintFollow = {}): string {
  if (follow.minted === true) {
    return "Your member token is on the network: the membership contract shows it on your member account.";
  }
  if (s && s.state === "included") {
    if (s.success) return `Minted in block ${s.blockNumber} (transaction ${s.transactionHash}).`;
    return `Included in block ${s.blockNumber} (transaction ${s.transactionHash}), but the mint call reverted: no membership was minted.`;
  }
  if (s && s.state === "dropped") {
    return `Operation ${hash} was sent, but it will not be included: ${s.reason}. No membership was minted and nothing was charged to you. You can prepare the mint again.`;
  }
  if (wait === "lapsed") {
    const why = s && s.state === "retrying" ? `The last attempt to include it did not go through: ${s.reason}.` : "Citrate's bundler has not reported a reason.";
    return `Operation ${hash} was sent, but Core has not seen it in a block, and the sponsor's approval for it has ended, so it can no longer be included. ${why} Nothing was charged to you. If your membership does not show, prepare the mint again: a mint that did go through cannot be made twice.`;
  }
  const still = checking ? "Core keeps checking." : "Core has stopped checking.";
  if (s && s.state === "noRecord") {
    return `Sent (operation ${hash}). Citrate's bundler has no record of this operation right now (it may have restarted). That is not a refusal: it can still be included until the sponsor's approval for it ends. ${still}`;
  }
  if (s && s.state === "retrying") {
    return `Sent (operation ${hash}), but the last attempt to include it did not go through: ${s.reason}. Citrate's bundler tries again. ${still}`;
  }
  if (s && s.state === "unexplained") {
    return `Sent (operation ${hash}). It is not in a block, and Citrate's bundler gave a reason this version of Core does not know. ${still}`;
  }
  if ((follow.unknown || follow.receiptUnread) && (!s || s.state === "pending")) {
    const why = follow.unknown ? "Citrate's bundler gave no clear answer to the send, so " : "";
    return `Sent (operation ${hash}). ${why}Core is watching the network for your member token; it shows here once the membership contract has it. ${still}`;
  }
  if (wait === "late") {
    return `Sent (operation ${hash}), but it is not in a block after ${Math.round(LATE_AFTER_SECS / 60)} minutes. Citrate's bundler has not reported a reason. It can still be included until the sponsor's approval for it ends. ${checking ? "Core keeps checking." : "Core has stopped checking."}`;
  }
  return `Sent (operation ${hash}). Waiting for it to be included in a block.`;
}

/** The card goes on asking for the receipt: not once the mint is in a block or was dropped, not
 * past the end of the sponsor's approval, and for at most STATUS_POLL_MAX_SECS. "No record" and
 * a refused send that is tried again are waits like any other. */
export function keepChecking(s: PqMintStatus | null, wait: MintWait, sentAtSecs: number, nowSecs: number, minted: boolean | null = null): boolean {
  if (minted === true) return false;
  if (s && (s.state === "included" || s.state === "dropped")) return false;
  return wait !== "lapsed" && nowSecs - sentAtSecs < STATUS_POLL_MAX_SECS;
}

/** The bundler's own code and text for a status that has one (diagnostics ring only). */
export function statusDetail(s: PqMintStatus | null): string | null {
  return s && "detail" in s && typeof s.detail === "string" ? s.detail : null;
}
