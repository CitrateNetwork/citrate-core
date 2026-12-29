// UI-02. One manual mint across Setup and Wallet. Save only the public operation locator
// on this network and account, before submit, so loss of the webview cannot turn an unclear
// send into a second approval. Never use this record to establish that a token exists.
// Sources: membership_pq_account, membership_standing (MemberSBTv2.balanceOf),
// membership_node_grant_status (memberOf and NodeGrantPool), membership_pq_mint_status.
import { currentNetKey } from "../shell/netScope";
import type { NodeGrantStatus } from "../wallet/nodeGrant";
import { PQ_HOLD_LONGEST_MS } from "../wallet/pqHold";
import { approvePqMint, loadPqAccount, mintWait, pqMintStatus, type PqMintReady, type PqMintSent } from "./pqMint";
import { isAddress, type StarkIo } from "./starkMembership";
import type { StandingView } from "../wallet/membershipStanding";

export const MINT_PENDING_KEY = "citrate.membership.pending.v1";
export interface PendingMint {
  account: string;
  net: string;
  hash: string;
  sentAtSecs: number;
  validUntilSecs: number;
}

const now = () => Math.floor(Date.now() / 1000);
const matches = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
const unavailable = "Core cannot keep track of a pending mint on this device. Check storage and try again.";
const hashPattern = /^0x[0-9a-f]{64}$/i;

function records(): PendingMint[] {
  try {
    const raw = localStorage.getItem(MINT_PENDING_KEY);
    if (!raw) return [];
    const list: PendingMint[] = JSON.parse(raw);
    if (Array.isArray(list) && list.every((r) =>
      typeof r.net === "string" && typeof r.account === "string" && isAddress(r.account)
      && typeof r.hash === "string" && hashPattern.test(r.hash)
      && Number.isSafeInteger(r.sentAtSecs) && r.sentAtSecs > 0
      && Number.isSafeInteger(r.validUntilSecs) && r.validUntilSecs >= 0)) return list;
  } catch { /* fail closed below */ }
  throw new Error(unavailable);
}

export function pendingMint(account: string): PendingMint | undefined {
  return records().find((r) => r.net === currentNetKey() && matches(r.account, account));
}

function save(list: PendingMint[]): void {
  try {
    if (list.length) localStorage.setItem(MINT_PENDING_KEY, JSON.stringify(list));
    else localStorage.removeItem(MINT_PENDING_KEY);
    if (localStorage.getItem(MINT_PENDING_KEY) === (list.length ? JSON.stringify(list) : null)) return;
  } catch { /* fail closed below */ }
  throw new Error(unavailable);
}

export function forgetMint(hash: string): void {
  const list = records();
  const keep = list.filter((r) => r.net !== currentNetKey() || r.hash !== hash);
  if (keep.length !== list.length) save(keep);
}

/** The scheduler must not race manual approval or relay a second mint after restart. */
let sending = false;
let session = 0;
let automaticPending = false;
export const mintSession = () => session;
export function resetMintSession(): void {
  session++;
  automaticPending = false;
}
export function noteAutomaticMint(pending: boolean): void {
  automaticPending = pending;
}
export async function withMintLock<T>(run: () => Promise<T>): Promise<T> {
  if (sending) throw new Error("Core is already checking a membership operation. Check again in a moment.");
  sending = true;
  try { return await run(); } finally { sending = false; }
}

/** Re-read the actual account and token just before either preparation or explicit approval. */
export async function requireUnminted(io: StarkIo, account: string): Promise<void> {
  const scope = session;
  if (automaticPending) throw new Error("Citrate is already making your member token. Check setup for its status.");
  if (!isAddress(account) || !matches((await loadPqAccount(io)).address ?? "", account))
    throw new Error("Your member account changed. Reopen membership setup to review it.");
  if (pendingMint(account)) throw new Error("A mint is already pending. Check its status before trying again.");
  const standing = await io.invoke<StandingView>("membership_standing");
  const f = standing.facts;
  if (f.minted === true) throw new Error("Your member token is already on the network. Check setup for your node bond.");
  if (!standing.applies || !f.signedIn || f.kyc !== "verified" || f.account !== "bound" || f.commitment !== "committed" || f.minted !== false)
    throw new Error("Core could not confirm your verification, account link and token status. Check again before minting.");
  const grant = await io.invoke<NodeGrantStatus>("membership_node_grant_status", { account });
  if (scope !== session || automaticPending) throw new Error("Membership changed. Check setup again.");
  if (!grant.available)
    throw new Error("Core could not check your node bond. Check again before minting.");
  if (grant.tokenId !== null || grant.bondStatus !== "none")
    throw new Error("The network already has a member token or bond for this account. Check setup for its status.");
}

export async function sendReviewedMint(io: StarkIo, ready: PqMintReady, active: () => boolean): Promise<PqMintSent> {
  const scope = session;
  return withMintLock(async () => {
    await requireUnminted(io, ready.account);
    if (!active() || scope !== session || !hashPattern.test(ready.userOpHash)) throw new Error("Reopen setup to review the current mint.");
    const pending: PendingMint = {
      account: ready.account, net: currentNetKey(), hash: ready.userOpHash, sentAtSecs: now(), validUntilSecs: 0,
    };
    let submitted = false;
    try {
      const result = await approvePqMint(io, ready, () => {
        if (!active() || scope !== session) throw new Error("Setup closed before sending. Review the mint again.");
        save([...records(), pending]);
        submitted = true;
      });
      // Logout clears the key. A late reply must never put it back.
      if (result.validUntilSecs && active() && scope === session) {
        save(records().map((r) => r.net === pending.net && r.hash === pending.hash ? { ...r, validUntilSecs: result.validUntilSecs } : r));
      }
      return result;
    } catch (e) {
      if (!submitted) throw e;
      // Native CallRefusal is a definitive refusal. IPC timeouts and interrupted responses
      // are ambiguous. Native also returns outcomeUnknown for unclear bundler replies.
      if (e && typeof e === "object" && !(e instanceof Error) && "message" in e && "detail" in e) {
        if (scope === session) forgetMint(pending.hash);
        throw e;
      }
      return { userOpHash: pending.hash, validUntilSecs: 0, outcomeUnknown: true };
    }
  });
}

function expiredMint(r: PendingMint): boolean {
  return r.validUntilSecs > 0 ? mintWait(r.sentAtSecs, r.validUntilSecs, now()) === "lapsed"
    : (now() - r.sentAtSecs) * 1000 > PQ_HOLD_LONGEST_MS;
}

/** Check an interrupted manual operation before letting the automatic relay run again. */
export async function checkingManualMint(io: StarkIo): Promise<boolean> {
  const scope = session;
  if (!records().some((r) => r.net === currentNetKey())) return false;
  const account = (await loadPqAccount(io)).address;
  if (scope !== session || !account) return true;
  const r = pendingMint(account);
  if (!r) return false;
  const standing = await io.invoke<StandingView>("membership_standing");
  if (scope !== session) return true;
  if (standing.facts.minted === true) {
    forgetMint(r.hash);
    return false;
  }
  const receipt = await pqMintStatus(io, r.hash).catch(() => null);
  if (scope !== session) return true;
  if (receipt?.state === "included" && receipt.success) return true;
  // A local clock jump must never override a live or unread receipt. A missing record
  // releases the hold only past the sponsor deadline with fresh, negative chain reads.
  if (standing.facts.minted === false && (receipt?.state === "included" || receipt?.state === "dropped" ||
      (receipt?.state === "noRecord" && expiredMint(r)))) {
    const grant = await io.invoke<NodeGrantStatus>("membership_node_grant_status", { account });
    if (scope !== session || !grant.available || grant.tokenId !== null || grant.bondStatus !== "none") return true;
    forgetMint(r.hash);
    return false;
  }
  return true;
}
