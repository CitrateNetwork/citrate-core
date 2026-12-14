// =====================================================================
// citrate-core L8-WP11d: enroll this computer for Train together (the three controls on top of
// L8-WP05's commands, src-tauri/src/lanes/l8/fl_worker_key.rs).
//
//   1. Set up this computer: core makes the worker key once and gives back its address only.
//   2. Link your wallet: core computes the 32-byte binding message; the SignatureCeremony is
//      opened over exactly that message (its decoder's view and id go on the card); the member
//      approves ONE card whose rows are core's fields; only then is that ceremony id approved.
//      Any other answer rejects it. Never raw-acked, never a message the webview built.
//   3. Make my join file: core checks the wallet's signature, then the worker key signs the file.
//      The file is shown and saved exactly as core returned it. Nothing is sent anywhere.
// =====================================================================
import type { SigningDomain } from "../../bridge/domains/signing";
import type { WorkerBindingRequest, WorkerEnrollDomain, WorkerJoinFile } from "../../bridge/lanes/l8";
import type { CeremonyView } from "../../bridge/types";
import type { CerSpec } from "../../shell/state";

/** The origin the ceremony and the card show. */
export const ENROLL_ORIGIN = "Train together";

/** The join file's device name bound (fl_worker_key.rs `MAX_LABEL_BYTES`). */
export const MAX_LABEL_BYTES = 64;

export type LinkOutcome =
  | { kind: "linked"; binding: WorkerBindingRequest; signature: string }
  | { kind: "declined" }
  | { kind: "failed"; reason: string };

export interface LinkDeps {
  enroll: Pick<WorkerEnrollDomain, "workerBindingRequest">;
  signing: Pick<SigningDomain, "request" | "approve" | "reject">;
  /** The approval card (store.requestSig): resolves "approved" only when the member approved. */
  requestSig: (spec: CerSpec) => Promise<string>;
}

const ADDRESS = /^0x[0-9a-f]{40}$/;
const DIGEST = /^0x[0-9a-f]{64}$/;
const ZERO32 = "0x" + "0".repeat(64);

const why = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The card the member approves: core's fields, and the ceremony's own decoded action and id. */
export function bindingCard(b: WorkerBindingRequest, view: { id: string; decoded: { action: string } }): CerSpec {
  return {
    origin: ENROLL_ORIGIN,
    requester: "This computer",
    title: "Link your wallet to this computer",
    chainless: true,
    rows: [
      { k: "What this does", v: "Your wallet signs, once, that this computer's training key works for it, so a round's operator can admit this computer. No transaction is sent." },
      { k: "Chain", v: String(b.chainId) },
      { k: "WorkMarket", v: b.market },
      { k: "This computer", v: b.device },
      { k: "Wallet", v: b.wallet },
      { k: "Your wallet signs", v: `${view.decoded.action} (ceremony ${view.id})` },
      { k: "Message", v: b.digest },
    ],
    cost: "none, no funds move",
    sponsor: "your explicit decision",
    sponsorColor: "var(--tx-3)",
  };
}

/** Step 2: link `wallet` (this app's wallet) to this computer's worker key. */
export async function linkWallet(d: LinkDeps, wallet: string): Promise<LinkOutcome> {
  const w = wallet.trim().toLowerCase();
  if (!ADDRESS.test(w)) return { kind: "failed", reason: "there is no wallet in this app yet, so there is nothing to link" };
  let b: WorkerBindingRequest;
  try {
    b = await d.enroll.workerBindingRequest(w);
  } catch (e) {
    return { kind: "failed", reason: why(e) };
  }
  // Core's answer must be for this wallet and well formed before anything is put in front of the
  // member or the signer.
  if (b.wallet.toLowerCase() !== w || !ADDRESS.test(b.market) || !ADDRESS.test(b.device) || !DIGEST.test(b.digest) || b.digest === ZERO32) {
    return { kind: "failed", reason: "core's binding answer did not match this wallet, so nothing was signed" };
  }
  let view: CeremonyView;
  try {
    view = await d.signing.request({ origin: ENROLL_ORIGIN, kind: "personal_sign", chainId: b.chainId, raw: b.digest });
  } catch (e) {
    return { kind: "failed", reason: why(e) };
  }
  const release = () => d.signing.reject(view.id).catch(() => undefined);
  if (view.requiresRawAck) {
    await release();
    return { kind: "failed", reason: "the signing ceremony could not show this message, so it was not signed" };
  }
  const answer = await d.requestSig(bindingCard(b, view));
  if (answer !== "approved") {
    await release();
    return { kind: "declined" };
  }
  try {
    const sig = await d.signing.approve(view.id, false);
    return { kind: "linked", binding: b, signature: sig.sigHex };
  } catch (e) {
    await release();
    return { kind: "failed", reason: why(e) };
  }
}

/** Why a join file cannot be made yet, or null. Core checks everything again. */
export function joinProblem(a: { ledger: string | null; clusterId: string; label: string }): string | null {
  if (!a.ledger || !ADDRESS.test(a.ledger.toLowerCase())) return "this network's address book has no FederatedRoundLedger, so a join file cannot be made";
  const c = a.clusterId.trim().toLowerCase();
  if (!DIGEST.test(c) || c === ZERO32) return "the round's cluster id is 0x and 64 hex characters, not zero";
  const bytes = new TextEncoder().encode(a.label).length;
  if (!a.label.trim() || bytes > MAX_LABEL_BYTES) return `name this computer (1 to ${MAX_LABEL_BYTES} bytes)`;
  return null;
}

/** The join file as text: core's object, pretty-printed, nothing added or dropped. */
export function joinFileText(f: WorkerJoinFile): string {
  return JSON.stringify(f, null, 2) + "\n";
}

/** A download name from the device name: lowercase letters, digits and dashes only. */
export function joinFileName(label: string): string {
  const slug = label
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);
  return `join-${slug || "this-computer"}.json`;
}
