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
// eth_getBalance), pq_call_prepare (chain RPC, sponsor, bundler), pq_call_submit (bundler
// eth_sendUserOperation), pq_call_status (bundler eth_getUserOperationReceipt).
// =====================================================================
import type { CeremonyView } from "../bridge/types";

/** Mirrors Rust `PqCallAccount`. */
export interface PqCallAccount {
  available: boolean;
  reason: string | null;
  address: string | null;
  deployed: boolean;
  balanceWei: string | null;
  wallet: string | null;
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
}

/** Mirrors Rust `PqCallStatus` (the mint's shape). */
export type PqCallStatus =
  | { state: "pending" }
  | { state: "included"; success: boolean; transactionHash: string; blockNumber: string };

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

/** What the member approves, one line each, in plain words; every value is core's. */
export function callSummary(r: PqCallReady, label: string): string[] {
  const transfer = r.data === "0x";
  const lines = transfer
    ? [`Send ${saltText(r.valueWei)} SALT from your member account ${r.account} to ${r.to}.`]
    : [
        `${label}: call ${r.to} from your member account ${r.account} (calldata ${r.data.slice(0, 10)}, ${(r.data.length - 2) / 2} bytes).`,
        r.valueWei === "0" ? "It moves no SALT." : `It sends ${saltText(r.valueWei)} SALT with the call.`,
      ];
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
export async function preparePqCall(io: PqCallIo, to: string, valueWei: string, data: string): Promise<PqCallReady> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<PqCallReady>("pq_call_prepare", { to, valueWei, data });
}

/** The member approved: the ceremony signs with the wallet key, then core finishes and sends. */
export async function approvePqCall(io: PqCallIo, r: PqCallReady, rawAck: boolean): Promise<string> {
  const sig = await io.invoke<{ sigHex: string }>("sign_approve", { id: r.ceremony.id, rawAck });
  const sent = await io.invoke<{ userOpHash: string }>("pq_call_submit", { ceremonyId: r.ceremony.id, sigHex: sig.sigHex });
  return sent.userOpHash;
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

/** One line for the status after sending. */
export function callStatusLine(label: string, s: PqCallStatus | null, hash: string): string {
  if (!s || s.state === "pending") return `${label} sent (operation ${hash}). Waiting for it to be included in a block.`;
  if (s.success) return `${label} included in block ${s.blockNumber} (transaction ${s.transactionHash}).`;
  return `${label} was included in block ${s.blockNumber} (transaction ${s.transactionHash}), but the call reverted: nothing it would have done happened.`;
}
