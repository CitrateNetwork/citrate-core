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

/** Mirrors Rust `PqMintStatus`. */
export type PqMintStatus =
  | { state: "pending" }
  | { state: "included"; success: boolean; transactionHash: string; blockNumber: string };

const DESKTOP_ONLY = "The membership mint runs in the desktop app.";

/** What the member approves, one line each, in plain words. Nothing here is a guess: every value
 * comes from core's prepared operation. */
export function mintSummary(r: PqMintReady): string[] {
  const lines = [
    `Mint your Citrate membership to your member account ${r.account} (an ERC-4337 account that your ML-DSA-65 member key and your wallet key sign for).`,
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

/** The member approved: the ceremony signs with the wallet key, then core finishes and registers. */
export async function approvePqBind(io: StarkIo, r: PqBindReady): Promise<boolean> {
  if (!r.ceremony) return r.bound;
  const sig = await io.invoke<{ sigHex: string }>("sign_approve", { id: r.ceremony.id, rawAck: false });
  const done = await io.invoke<PqBindReady>("membership_pq_bind_submit", {
    ceremonyId: r.ceremony.id,
    sigHex: sig.sigHex,
  });
  return done.bound;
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
export async function approvePqMint(io: StarkIo, r: PqMintReady): Promise<string> {
  const sig = await io.invoke<{ sigHex: string }>("sign_approve", { id: r.ceremony.id, rawAck: false });
  const sent = await io.invoke<{ userOpHash: string }>("membership_pq_mint_submit", {
    ceremonyId: r.ceremony.id,
    sigHex: sig.sigHex,
  });
  return sent.userOpHash;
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
  return io.invoke<PqMintStatus>("membership_pq_mint_status", { userOpHash });
}

/** One line for the status after sending. */
export function statusLine(s: PqMintStatus | null, hash: string): string {
  if (!s || s.state === "pending") return `Sent (operation ${hash}). Waiting for it to be included in a block.`;
  if (s.success) return `Minted in block ${s.blockNumber} (transaction ${s.transactionHash}).`;
  return `Included in block ${s.blockNumber} (transaction ${s.transactionHash}), but the mint call reverted: no membership was minted.`;
}
