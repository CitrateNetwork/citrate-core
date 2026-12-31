// L0-WP07b: the CORE-A3 auth actions (sign-in, the claim fold, the entitlement re-checks, sign-out,
// KYC) and the launch-time session resume, moved out of the Store class body into the L3
// membership and onboarding lane. Each Store method of the same name is a one-line delegate to the
// function here, so every call site (`store.authLogin()`) is unchanged. The code is moved as it
// was: `this` became `store`, and the Store's private members are reached through
// storeInternals(store). The pure claim helpers these actions use moved with them from the top of
// store.ts, which re-exports them.
//
// Data sources (Rule 7): the identity authority's claim through bridge.auth (status, refresh,
// login, userinfo, cancelLogin, logout: the Rust OIDC session and the refresh token sealed in the
// custody vault), the live /userinfo re-check (readLiveClaim, actions/l3/membership.ts), and the
// on-chain grant (bridge.membership.grantStatus, chain 40204). Unchanged.
//
// L3-WP19c (core#1754): every read of the live claim goes through liveClaim, so a session the
// authority no longer accepts is renewed once, then waited on, then given up (endSession): signed
// out here, and the sign-in prompt says why. The sealed session is erased in core only when the
// token endpoint refused it; a session that merely could not be renewed stays sealed, as on the
// launch path. Data sources: the same bridge.auth calls, plus bridge.custody.ensureUnlocked (the
// device-bound vault unlock launch already uses) at a sign-in. A refresh needs no unlock from this
// side: core opens a locked vault for the refresh alone and locks it again (kit auth_refresh).

import type { GrantStatus } from "../../../bridge/domains";
import type { AuthStatus } from "../../../bridge/types";
import { BRIDGE_MODE } from "../../../bridge/mode";
import { bridge } from "../../../bridge";
import { InvokeTimeout } from "../../../bridge/tauri/invoke";
import { clearInbox, inboxSlice, pushItems, scopeInboxToIdentity } from "../../../notify/inboxSlice";
import { invalidateGroupActivitySession } from "../../../surfaces/groups/groupActivity";
import { clearClusterSessionView } from "../../slices/cluster";
import { clearGroupSessionView, clearThreadsAtSignOut, groupsSlice } from "../../slices/groups";
import { isGrantOnChain } from "../../grantReads";
import type { AppState } from "../../state";
import type { Store } from "../../store";
import { storeInternals } from "../../storeInternals";
import { clearKycStarted, kycStartInFlight } from "./kycInFlight";
import { startHookIfIdle } from "../../../onboarding/onboardingHooks";
import { readLiveClaim, resetSessionRecovery } from "./membership";
import { classifyRefreshFailure, settleResume, type ResumeEnd } from "../../session/resume";
import { signOutOwed, type SignOutOwed } from "../../session/signOut";
import { clearMemberStorage, retryMemberCleanup } from "../../session/sensitiveData";
import {
  beginSignOutGroupHistoryRemoval,
  cancelSignOutGroupHistoryRemoval,
  claimGroupHistoryAtSignIn,
  eraseGroupHistoryAtSignOut,
  groupHistoryNotRemoved,
  settleOwedGroupHistoryRemoval,
} from "../../session/groupHistoryErase";

/**
 * A3-03 — is an entitlement `expiresAt` claim in the past (or anomalous)?
 * - ABSENT (null/undefined/empty) → NOT expired: the authority legitimately may
 *   not send an expiry; the hard id_token `exp` gate in Rust still bounds the
 *   session.
 * - PRESENT but UNPARSEABLE → treated as EXPIRED (fail-closed): a malformed
 *   expiry on a T1 gating surface is an anomaly, not a licence to keep the tier.
 * - PRESENT + in the past → expired.
 * Accepts an ISO date/datetime OR a unix-epoch numeric string. The authority nests
 * the entitlement expiry as epoch-MILLISECONDS (citrate-identity: `new Date(row).
 * getTime()`), and the Rust seam forwards it verbatim as a digit string — so a bare
 * `Number(x) * 1000` (assuming seconds) mis-scaled a real ms expiry to ~year 58000
 * and NEVER expired. Disambiguate by magnitude: a value already in ms range
 * (>= 1e12, i.e. any time after 2001) is used as-is; a smaller value is seconds.
 */
export function isExpiredClaim(expiresAt: string | null | undefined): boolean {
  if (!expiresAt) return false;
  let ms: number;
  if (/^\d+$/.test(expiresAt)) {
    const n = Number(expiresAt);
    ms = n >= 1e12 ? n : n * 1000; // ms already vs unix-seconds
  } else {
    ms = Date.parse(expiresAt); // ISO date/datetime
  }
  if (!Number.isFinite(ms)) return true; // fail-closed on an unparseable value
  return ms < Date.now();
}

/**
 * Membership-renew SAFEGUARD (Luke, 2026-09-11). A paid member reopened the app and
 * was wrongly shown "renew": the `/userinfo` entitlement re-check on reopen came back
 * THIN for their session (signed in, but no tier claim), so `applyAuthStatus` folded
 * `tier:free + entitlement:lapsed` — even though their on-chain membership SBT and
 * staked grant were fully present. The on-chain SBT is the AUTHORITATIVE membership
 * proof (the `/userinfo` entitlement is a *derived mirror* of it, per
 * citrate-identity/src/entitlements.ts), so a real member must never be pushed to
 * renew because of a transient claim.
 *
 * Returns a patch restoring an ACTIVE paid membership from the on-chain grant, or
 * `null`. Regression guards (all must hold):
 *  - the current entitlement is `lapsed` — nothing to correct otherwise;
 *  - the lapse is NOT from an explicit PAST expiry (`isExpiredClaim(authExpiresAt)`):
 *    a genuinely elapsed year is a REAL lapse and MUST still show renew — this only
 *    rescues the missing/thin-claim case;
 *  - the grant is genuinely on chain AND the SBT is minted (`isGrantOnChain && hasSbt`)
 *    — a live 40204 read, never a client assertion, so a never-paid free account
 *    (no SBT) is never elevated.
 * The restored tier is the paid-member baseline `commercial` (rank > free); a
 * commercial.kyc upgrade still arrives from the next live claim.
 */
export function entitlementSafeguardFromChain(
  st: { tier: string; entitlement: string; authExpiresAt: string | null },
  g: GrantStatus,
): Partial<AppState> | null {
  if (st.entitlement !== "lapsed") return null;
  if (isExpiredClaim(st.authExpiresAt)) return null; // a real expiry — honor the lapse
  if (!isGrantOnChain(g) || !g.hasSbt) return null; // no on-chain membership proof
  return { tier: "commercial", entitlement: "active" };
}

/**
 * v0.5.0-rc.5 FIX 1c: is the member's grant visibly IN FLIGHT on chain while the
 * `/userinfo` tier claim has not caught up?
 *
 * True when the entitlement reads `lapsed` WITHOUT a genuine past expiry, the full
 * on-chain proof (`isGrantOnChain && hasSbt`) is NOT yet there (that case is
 * `entitlementSafeguardFromChain`, which restores `active`), but the chain already
 * shows part of the grant: the member SBT is minted or stake is attributed. The banner
 * then says "activating" instead of the red lapse.
 *
 * Honesty (Rule 1): this never unlocks anything. It only changes the banner from
 * "lapsed" to a neutral notice; `active` still needs the claim or the full chain proof.
 * A malformed stake value fails closed (false).
 */
export function membershipActivatingFromChain(
  st: { entitlement: string; authExpiresAt: string | null },
  g: { attributedStakeWei: string; hasSbt: boolean },
): boolean {
  if (st.entitlement !== "lapsed") return false;
  if (isExpiredClaim(st.authExpiresAt)) return false; // a real expiry is a real lapse
  if (isGrantOnChain(g) && g.hasSbt) return false; // full proof: the safeguard restores active
  if (g.hasSbt) return true;
  try {
    return BigInt(g.attributedStakeWei) > 0n;
  } catch {
    return false;
  }
}

/** FIX 1a: the post-checkout entitlement poll cadence. */
export const ENTITLEMENT_POLL_MS = 10_000;
/**
 * FIX 1a: the poll's bound. Must outlast one 10-minute core-membership grant reconcile
 * (`/api/cron/reconcile-grants`), so a grant the webhook missed is still picked up.
 */
export const ENTITLEMENT_POLL_MAX_MS = 15 * 60_000;
/** FIX 1b: at most one focus/visibility entitlement re-check per 30 s. */
export const FOCUS_RECHECK_MIN_MS = 30_000;

/**
 * Derive a display name + initials from an email local-part. The authority
 * issues NO display-name claim, so `larry@citrate.ai` → { name: "Larry",
 * initials: "LA" } and `ada.lovelace@x.io` → { name: "Ada Lovelace", initials:
 * "AL" }. Used by applyAuthStatus to render a real signed-in user's identity;
 * exported so the derivation is unit-tested independently of the auth plumbing.
 */
export function deriveIdentityFromEmail(email: string): { name: string; initials: string } {
  const local = email.split("@")[0];
  const words = local.split(/[._+-]+/).filter(Boolean);
  const name = words.map((w) => w.charAt(0).toUpperCase() + w.slice(1)).join(" ") || email;
  const fromWords = words.length > 1 ? words.map((w) => w.charAt(0)).join("") : local.slice(0, 2);
  const initials = (fromWords || local.slice(0, 2)).slice(0, 2).toUpperCase();
  return { name, initials };
}

/**
 * Pull the live claim-derived auth status from the bridge and fold it into the
 * entitlement engine (tier/org/role/entitlement) + the KYC S2 state. In a
 * Tauri build this reads the real /userinfo entitlement claim; in web-dev it
 * reads the sim persona. Never throws — an unavailable/failed read leaves the
 * prior state untouched (honest).
 */
export async function refreshAuth(store: Store): Promise<void> {
  if (!store.state.signedIn && !retryMemberCleanup()) return;
  const internals = storeInternals(store);
  try {
    const st = await bridge.auth.status();
    internals.applyAuthStatus(st);
  } catch {
    /* honest no-op: the auth domain reported unavailable / not signed in */
  }
}

/**
 * Re-establish the signed-in session on LAUNCH from the vaulted OIDC refresh
 * token (A3), so a restart keeps the paid tier instead of dropping the member to
 * signed-out → public/free. `bridge.auth.status()` reads only the in-memory
 * session, which is empty on a fresh process; `bridge.auth.refresh()` silently
 * mints a fresh session from the refresh token sealed in the custody vault. That
 * read REQUIRES an unlocked vault (the token is a custody slot), so this must run
 * AFTER `custodyEnsureUnlocked`. A never-signed-in user (no token) or a declined
 * refresh fails gracefully and stays honestly signed out. After a successful
 * refresh we re-check the LIVE entitlement (`authUserinfo`) — the federation RP
 * rule — so the current tier (e.g. a just-raised membership) is folded, not a
 * stale claim.
 */
export async function resumeSession(store: Store): Promise<void> {
  const internals = storeInternals(store);
  // L3-WP08c: a group history removal owed from an earlier sign-out is finished before the sealed
  // session is read, so no history can open first. The sign-in screen says what happened.
  await settleOwedGroupHistoryRemoval();
  if (!retryMemberCleanup()) {
    settleResume(false);
    return;
  }
  let refreshed = false;
  try {
    const st = await bridge.auth.refresh();
    // L3-WP19c: a session renewed at launch starts with no failed rounds behind it.
    resetSessionRecovery(internals.claimSession);
    internals.applyAuthStatus(st);
    refreshed = true;
    // L3-WP02: the gate leaves "Unlocking your session" as soon as the refresh settles.
    settleResume(store.state.signedIn);
  } catch (err) {
    // No vaulted refresh token (never signed in) or the refresh was declined —
    // stay signed out honestly rather than fabricate a session. L3-WP02: the gate says which
    // (a declined refresh is "Your session ended"; no sealed token is a plain sign-in).
    settleResume(false, classifyRefreshFailure(err));
  }
  // Live /userinfo re-check once the session is back, so the freshest entitlement
  // (tier/expiry) is folded. Skipped when there is no session to re-check.
  // WRAPPED: a rejection here must not skip the chain reconcile below. These are
  // independent — the grant is a permissionless chain read that does not need a
  // live session, and letting an auth hiccup suppress it is exactly how a paid
  // member stays stranded (observed 2026-08-05).
  try {
    if (refreshed) await store.authUserinfo();
    else await store.refreshAuth();
  } catch {
    /* honest no-op: entitlement display may lag; the chain read below still runs */
  }
  // The onboarding step state is LOCAL; the grant is on CHAIN. Re-sync them.
  await internals.reconcileOnboardingFromChain();
}

/**
 * CORE-ONBOARD-064 (TIER-064 finding): the S2 state for identity's `kyc_status` claim.
 *
 * identity answers `verified`, `pending` (an engine decision held for review), `revoked`,
 * `expired`, or `none` (no claim: never decided, or the claim is gone). A missing claim
 * (`null`: a login result that carries only id_token claims) says nothing and keeps the local
 * state. Before, only verified/pending/failed/review were mapped, so a member whose verification
 * was withdrawn, had expired, or was never recorded kept a stale local "pending" (or "verified")
 * for good.
 *  - `revoked` / `expired`: the member must verify again, whatever the app showed: "none".
 *  - `none`: clears a local "pending" or "verified", except the "pending" of a verification this
 *    session started within the poll's bound (`inFlight`): identity writes no claim until the case
 *    is decided, so that "pending" is still true.
 * Pure; `failed` / `review` stay as they were mapped.
 */
export function s2FromKycClaim(kycStatus: string | null | undefined, current: AppState["s2"], inFlight: boolean): AppState["s2"] {
  switch (kycStatus) {
    case "verified":
      return "verified";
    case "pending":
      return "pending";
    case "failed":
      return "failed";
    case "review":
      return "review";
    case "revoked":
    case "expired":
      return "none";
    case "none":
      if (current === "verified") return "none";
      if (current === "pending" && !inFlight) return "none";
      return current;
    default:
      return current;
  }
}

/** Fold a claim-derived AuthStatus into AppState (the entitlement engine). */
export function applyAuthStatus(
  store: Store,
  st: {
    signedIn: boolean;
    sub?: string | null;
    email?: string | null;
    walletAddr?: string | null;
    tier: string | null;
    org: string | null;
    role: string | null;
    kycStatus: string | null;
    expiresAt?: string | null;
  },
): void {
  if (!st.signedIn || (!store.state.signedIn && !retryMemberCleanup())) return;
  // L3-WP08c: sealed group history belongs to the member who was signed in. Closed here, before
  // the signed-in state renders, unless it is already open for this member; the claim removes a
  // different member's history before the board opens and keeps the same member's.
  claimGroupHistoryAtSignIn(st.sub ?? null, (text) => store.toast(text));
  // Inbox read IDs and previews belong to one authority identity. An absent identity cannot
  // inherit another account's saved state; a changed claim clears it before the new UI renders.
  // The authority subject is opaque. Without it, discard Inbox read state instead of
  // persisting an email address or attributing one account's rows to another.
  const identityScope = st.sub ? `sub:${st.sub}` : null;
  if (inboxSlice.get().identityScope !== identityScope) {
    invalidateGroupActions(store);
    clearGroupSessionView();
  }
  scopeInboxToIdentity(identityScope);
  const patch: Partial<AppState> = {};
  // Fold the REAL identity so no prototype persona ever surfaces to a signed-in
  // user (Rule 1). The authority issues no display-name claim, so derive a
  // display name + initials from the email local part.
  // Keep a link deliberately opened before first login. A different member
  // must not inherit a prior session's invite, even on direct account changes.
  if (store.state.signedIn && (!st.sub || store.state.authSub !== st.sub)) patch.inviteLink = null;
  patch.signedIn = true;
  patch.authSub = st.sub ?? null;
  patch.authEmail = st.email ?? null;
  if (st.email) {
    const d = deriveIdentityFromEmail(st.email);
    patch.authName = d.name;
    patch.authInitials = d.initials;
  }
  // Q-A.4b item 10 — fold the REAL wallet only from a genuine wallet_address
  // claim, and RECORD that provenance. A signed-in user with no wallet claim
  // keeps walletFromClaim=false, so the S4 onboarding card shows "—"/pending
  // rather than the fabricated persona `makeAddr` hash (Rule 1).
  if (st.walletAddr) {
    patch.walletAddr = st.walletAddr;
    patch.walletFromClaim = true;
  } else {
    patch.walletFromClaim = false;
  }
  // BC-6.3: fold the REAL entitlement expiry verbatim (the Settings billing card
  // renders THIS, an honest "—" when absent — never a hardcoded date). Folded in
  // every branch below, including the expired one (it explains WHY the tier
  // lapsed). `??` normalizes undefined → null.
  patch.authExpiresAt = st.expiresAt ?? null;
  // A3-03: enforce the entitlement expiry at the DECISION point — a claim whose
  // `expiresAt` is in the past is downgraded to the free tier + lapsed, so no
  // gated surface stays unlocked on a stale claim. A valid future expiry keeps
  // the claimed tier and marks the entitlement active.
  if (isExpiredClaim(st.expiresAt)) {
    patch.tier = "free";
    patch.entitlement = "lapsed";
  } else if (st.tier) {
    patch.tier = st.tier;
    patch.entitlement = "active";
    patch.membershipActivating = false; // the claim landed: nothing left to activate
    patch.membershipCheckoutAt = null; // L3-WP19: and no checkout left waiting
  } else {
    // Signed in but the authority granted NO tier — fail closed to free so an
    // ungranted session can never inherit a prior session's persisted paid
    // tier (tier/entitlement are persisted keys).
    patch.tier = "free";
    patch.entitlement = "lapsed";
  }
  patch.org = st.org;
  // The authority may omit the citrate_role claim for a plain member; a
  // signed-in paid account is a "member" by default (never the persona's role).
  patch.citrateRole = st.role || "member";
  // ALF cooperative membership is a CLAIM (DGX_HANDOFF §4.3): alf_member is a
  // citrate_role minted by the authority, never tier-derived. Gates the ALF surface.
  patch.alfMember = patch.citrateRole === "alf_member";
  // KYC claim → the S2 seam's five states (none/pending/verified/failed/review).
  const s2 = s2FromKycClaim(st.kycStatus, store.state.s2, kycStartInFlight(store));
  if (s2 !== store.state.s2) patch.s2 = s2;
  store.setState(patch);
}

// Only the current attempt may fold a claim. The native cancel command targets
// the pending window, so a retry must wait for its acknowledgement before IPC.
type BrowserAttempt = { sent: boolean; cancel?: Promise<boolean> };
const browserAttempts = new WeakMap<Store, BrowserAttempt>();
const cancelling = new WeakMap<Store, Promise<boolean>>();

/** The native decision for the current browser attempt, even if it just settled. */
export function browserCancelResult(store: Store): Promise<boolean> | undefined {
  return browserAttempts.get(store)?.cancel;
}

/** Display only known failure categories, never raw desktop or authority details. */
export function browserSignInProblem(error: unknown): string | null {
  switch (error instanceof Error ? error.message : error) {
    case "auth: sign-in cancelled":
      return null;
    case "auth: could not open a system browser":
      return "Core could not open your browser. Choose another browser or check your default browser in system settings.";
    case "auth: sign-in timed out waiting for the browser":
      return "Sign-in timed out. Close the old tab and try again.";
    case "auth: custody vault locked or unavailable":
      return "Core could not access your local vault. Unlock your system keyring and try again.";
    case "auth: could not reach the authority":
    case "auth: authority unavailable":
      return "Core could not complete sign-in. Check that you can reach auth.citrate.ai and try again.";
    default:
      return "Sign-in could not be completed. Please try again.";
  }
}

/** Run the real loopback-PKCE sign-in (Tauri), then fold in the claim. */
export async function authLogin(store: Store, chooseBrowser = false): Promise<void> {
  if (!store.state.signedIn && !retryMemberCleanup()) throw new Error("Local cleanup is still pending.");
  const internals = storeInternals(store);
  const attempt: BrowserAttempt = { sent: false };
  browserAttempts.set(store, attempt);
  const epoch = internals.claimSession.epoch;
  const requireCurrent = () => {
    if (browserAttempts.get(store) !== attempt || internals.claimSession.epoch !== epoch) {
      throw new Error("auth: sign-in cancelled");
    }
  };
  // L3-WP19c: an ended session is still being wiped in core (endSession). Wait, so that wipe
  // cannot land on the session this sign-in is about to create. Only then: every other sign-in
  // still reaches core in the same tick, so Cancel always has a wait to cancel (rc.5 FIX 2). A
  // Cancel pressed during this wait ends the sign-in here, before core is asked.
  const priorCancel = cancelling.get(store);
  if (priorCancel) await priorCancel;
  if (internals.claimSession.recovery.wiping) await internals.claimSession.recovery.wiping;
  requireCurrent();
  // L3-WP19c: the sign-in seals its refresh token in the custody vault, which locks itself after
  // the auto-lock window. Start the device-bound unlock (the one launch uses) alongside: core needs
  // the vault only after the member comes back from the browser, and without this a sign-in on an
  // app left open finishes in the browser and is then refused. Not awaited (see above); it never
  // throws, and a vault that cannot unlock leaves the sign-in to fail closed in core, as before.
  void store.custodyEnsureUnlocked();
  attempt.sent = true;
  const st = chooseBrowser ? await bridge.auth.login(true) : await bridge.auth.login();
  // A false response may mean the native session already committed. Only the
  // original login result can confirm that and only while it is still current.
  if (attempt.cancel && await attempt.cancel) throw new Error("auth: sign-in cancelled");
  requireCurrent();
  // #825: a refresh from before the last sign-out must not log this new session out.
  internals.claimSession.signIns++;
  // L3-WP19c: a new session has no failed rounds; the live claim may be read again.
  resetSessionRecovery(internals.claimSession);
  internals.applyAuthStatus(st);
  settleResume(store.state.signedIn);
  if (store.state.signedIn) await showLinkEraseNotice(store);
  requireCurrent();
  // The login result may carry only id_token claims (no email/wallet). Fold
  // the live /userinfo immediately so the real identity (email/wallet/tier)
  // is complete on the first render — never a persona fallback for a signed-in
  // user. Best-effort: keep the login-folded state if /userinfo is unavailable.
  try {
    await store.authUserinfo();
  } catch {
    /* honest no-op — the login-folded claim stands */
  }
  requireCurrent();
  // L3-WP19c: the S2 identity poll stops with the session. A member who signs back in while their
  // identity check is still pending gets it back (one poll, bounded; a no-op outside Tauri).
  if (store.state.s2 === "pending") internals.pollKyc();
  // CORE-ONBOARD-064: start the member token step (MEMBER-TOKEN-064's hook, onboarding/onboardingHooks)
  // at sign-in; it waits for ID verification by itself and never blocks sign-in. A no-op without the hook.
  if (store.state.signedIn) void startHookIfIdle("member-token");
  store.save();
}

/** L3-WP08b: when the last sign-out could not erase the group identity link files (Rust retried
 *  once and logged it), say so now: a toast, and an inbox item that stays. Shown once (the read
 *  takes the record). A failed read never blocks sign-in. */
async function showLinkEraseNotice(store: Store): Promise<void> {
  let notice: string | null = null;
  try {
    notice = await bridge.conversations.commsLinkEraseNotice();
  } catch {
    return;
  }
  if (!notice) return;
  store.toast(notice);
  const at = Date.now();
  pushItems("node", [
    { id: `node:link-erase-failed:${at}`, kind: "node", title: "Group identity links were not erased", detail: notice.slice(0, 180), at, route: "groups/chat", sourceId: "node", sticky: false, read: false },
  ]);
}

/**
 * rc.5 FIX 2: abort the in-flight browser sign-in (Cancel while "Waiting for your
 * browser"). The pending `authLogin` then rejects with "sign-in cancelled". Never
 * throws: a failed cancel leaves the 300 s callback timeout as the backstop.
 */
export async function cancelSignIn(store: Store): Promise<void> {
  const attempt = browserAttempts.get(store);
  if (attempt && !attempt.sent) {
    // Cancel during an earlier wipe or cancellation, before this login was sent.
    browserAttempts.delete(store);
    return;
  }
  const pending = cancelling.get(store);
  if (pending) {
    await pending;
    return;
  }
  const cancel = (async () => {
    try {
      return await bridge.auth.cancelLogin();
    } catch {
      return false;
    }
  })();
  if (attempt) attempt.cancel = cancel;
  cancelling.set(store, cancel);
  try {
    await cancel;
  } finally {
    if (cancelling.get(store) === cancel) cancelling.delete(store);
  }
}

/** The state a member without a session is in: free, no membership, no identity (Rule 1). */
function signedOutState(): Partial<AppState> {
  return {
    tier: "free",
    // Coherent free/no-membership state. It matches the expired-claim path
    // (tier:free + entitlement:lapsed); leaving a prior "active" would render a
    // false membership badge on a signed-out/free account (Rule 1).
    entitlement: "lapsed",
    citrateRole: "member",
    membershipActivating: false,
    membershipCheckoutAt: null,
    alfMember: false, // clear the ALF flag on sign-out: a signed-out account is not an ALF member (Rule 1)
    org: null,
    signedIn: false,
    inviteLink: null,
    authSub: null,
    authEmail: null,
    authName: null,
    authInitials: null,
    walletFromClaim: false,
  };
}

// Cancel UI continuations without touching the device's keys, links or mesh.
// Once an approval is with core it can still complete. Never reject it then.
function invalidateGroupActions(store: Store): void {
  invalidateGroupActivitySession();
  clearClusterSessionView();
  store.setState({ people: [], myGroups: [], peopleState: "loading" });
  groupsSlice.set({ creating: false, busyMember: null, sending: false });
  const review = store.state.walletReview;
  if (review?.kind !== "device-link") return;
  store.setState({ walletReview: null });
  if (!review.approving) void bridge.cluster.linkDeviceReject(review.view.id).catch(() => {});
}

/**
 * L3-WP19c (core#1754): the session was given up (readLiveClaim marked it ended). Put the member
 * in the signed-out state and on the sign-in prompt, which says why: "ended" (the token endpoint
 * refused the session) or "notUnlocked" (it could not be renewed from this computer). Runs once
 * per given-up session; a sign-in clears it.
 *
 * Unlike a deliberate sign-out (authLogout) this erases none of the member's local data (inbox,
 * group links, lane slices): the member did not ask to leave, and the same member is expected
 * back. A different member signing in is handled where it always was (applyAuthStatus).
 *
 * Only a refused session ("ended") is wiped in core (bridge.auth.logout: it clears the in-memory
 * access token and the sealed refresh token, and revokes it when it can), best effort and at most
 * once. A session that could not be renewed ("notUnlocked") is NOT wiped: nothing says the
 * authority gave it up, so the sealed session stays where it is, exactly as when a launch resume
 * cannot reach the authority (resumeSession), and the next launch can resume it.
 * Nothing is logged, and no token reaches this side of the bridge.
 */
export function endSession(store: Store, reason: Exclude<ResumeEnd, null>): void {
  const internals = storeInternals(store);
  const session = internals.claimSession;
  if (session.recovery.prompted) return;
  session.recovery.prompted = true;
  if (reason === "ended") {
    session.recovery.wiping = bridge.auth.logout().catch(() => {
      /* best effort: the signed-out state below stands without it */
    });
  }
  store.stopEntitlementPoll();
  // A claim read still in flight must fold nothing (as on sign-out).
  session.epoch++;
  // core#584: a Billing checkout attempt still checking for a held grant opens nothing now.
  internals.billingAttempt++;
  invalidateGroupActions(store);
  store.setState({ ...signedOutState(), billingChecking: false });
  settleResume(false, reason);
  store.save();
}

/**
 * L3-WP19c (core#1754): the one way this module reads the live claim. readLiveClaim renews an
 * expired session once and refuses locally while a failed round is waited out or after the
 * session is given up; when it is given up, the member is signed out and prompted (endSession).
 * The refresh token is a custody slot and the vault locks itself after the auto-lock window (30
 * minutes by default) while the access token lasts an hour, so on an app left open the refresh
 * meets a locked vault. Core handles that inside the refresh (kit auth_refresh, L0-WP29): it opens
 * a locked vault with the device-bound unlock for the refresh alone and locks it again, so a
 * refresh from a timer does not leave the vault open behind it. Nothing is unlocked from this side,
 * and a vault that cannot be opened is a failed round like any other.
 */
async function liveClaim(store: Store): Promise<AuthStatus> {
  const session = storeInternals(store).claimSession;
  try {
    return await readLiveClaim(
      {
        userinfo: () => bridge.auth.userinfo(),
        refresh: () => bridge.auth.refresh(),
        logout: () => bridge.auth.logout(),
      },
      session,
    );
  } catch (err) {
    const ended = session.recovery.ended;
    if (ended) endSession(store, ended);
    throw err;
  }
}

/**
 * Live /userinfo entitlement re-check, folded into the entitlement engine. L3-WP19c: through
 * liveClaim, so the onboarding polls and the payout check renew an expired session once and can
 * never read a dead one without end.
 */
export async function authUserinfo(store: Store): Promise<void> {
  const internals = storeInternals(store);
  const attempt = browserAttempts.get(store);
  const { epoch, signIns } = internals.claimSession;
  const st = await liveClaim(store);
  if (browserAttempts.get(store) !== attempt || internals.claimSession.epoch !== epoch ||
      internals.claimSession.signIns !== signIns) return;
  internals.applyAuthStatus(st);
}

/**
 * v0.5.0-rc.5 FIX 1: re-read the entitlement from BOTH sources and fold them in one
 * synchronous step (no lapsed flash between the claim and the chain read):
 *  - the live `/userinfo` claim (`applyAuthStatus`);
 *  - while the claim does not read active, the on-chain grant (Tauri, with a wallet):
 *    the full proof restores `active` via `entitlementSafeguardFromChain` (the same
 *    rule the launch reconcile uses); partial evidence marks "activating".
 * A chain read failure folds the claim alone (honest). Throws only if `/userinfo`
 * itself fails, so callers decide whether that is fatal.
 */
export async function refreshEntitlement(store: Store): Promise<void> {
  const internals = storeInternals(store);
  // L3-WP19: a 401 (the hour-long access token expired on a node left open) renews the session
  // from the vaulted refresh token and reads again, instead of failing every poll until restart.
  // L3-WP19c: and a session that cannot be renewed is ended, not read again every tick.
  const st = await liveClaim(store);
  let grant: GrantStatus | null = null;
  const member = st.walletAddr || store.state.walletAddr;
  const claimActive = !!st.tier && !isExpiredClaim(st.expiresAt);
  if (BRIDGE_MODE === "tauri" && member && !claimActive) {
    try {
      grant = await bridge.membership.grantStatus(member);
    } catch {
      grant = null; // transient RPC error: fold the claim alone, never fabricate
    }
  }
  // L3-WP19: signed out while the chain was read: fold nothing (never re-sign the member in).
  if (!store.state.signedIn) return;
  internals.applyAuthStatus(st);
  if (!grant) return;
  const guard = entitlementSafeguardFromChain(store.state, grant);
  if (guard) {
    store.setState({ ...guard, membershipActivating: false });
    store.save();
    return;
  }
  const activating = membershipActivatingFromChain(store.state, grant);
  if (activating !== store.state.membershipActivating) store.setState({ membershipActivating: activating });
}

/**
 * FIX 1a: after a membership checkout opens (from ANY entry point: onboarding S3,
 * Settings renew, the lapsed banner), poll the entitlement every ~10 s until it reads
 * active, for at most ~15 min. Single instance: a second checkout only extends the
 * window. Cancelled on sign-out. Tauri only (the sim has no server to wait for).
 */
export function startEntitlementPoll(store: Store): void {
  const internals = storeInternals(store);
  if (BRIDGE_MODE !== "tauri") return;
  internals.entitlementPollDeadline = Date.now() + ENTITLEMENT_POLL_MAX_MS;
  if (internals.entitlementPollTimer) return;
  internals.entitlementPollTimer = setTimeout(() => void internals.entitlementPollTick(), ENTITLEMENT_POLL_MS);
}

/** FIX 1a: is the post-checkout entitlement poll running? */
export function entitlementPollActive(store: Store): boolean {
  const internals = storeInternals(store);
  return internals.entitlementPollTimer !== null;
}

/** FIX 1a: cancel the post-checkout entitlement poll (sign-out). */
export function stopEntitlementPoll(store: Store): void {
  const internals = storeInternals(store);
  if (internals.entitlementPollTimer) clearTimeout(internals.entitlementPollTimer);
  internals.entitlementPollTimer = null;
}

export async function entitlementPollTick(store: Store): Promise<void> {
  const internals = storeInternals(store);
  if (!store.state.signedIn) {
    store.stopEntitlementPoll();
    return;
  }
  try {
    await store.refreshEntitlement();
  } catch {
    /* transient: keep polling until the bound; never fabricate */
  }
  // Cancelled (sign-out) while the read was in flight.
  if (internals.entitlementPollTimer === null || !store.state.signedIn) {
    internals.entitlementPollTimer = null;
    return;
  }
  const done = store.state.entitlement === "active" && !store.state.membershipActivating;
  if (done || Date.now() >= internals.entitlementPollDeadline) {
    internals.entitlementPollTimer = null;
    return;
  }
  internals.entitlementPollTimer = setTimeout(() => void internals.entitlementPollTick(), ENTITLEMENT_POLL_MS);
}

/**
 * FIX 1b: re-check the entitlement when the window regains focus or becomes visible
 * (the member coming back from the browser checkout). Throttled to one re-check per
 * 30 s and only while signed in. Returns a function that removes the listeners.
 */
export function installEntitlementFocusRecheck(store: Store): () => void {
  const internals = storeInternals(store);
  if (typeof window === "undefined" || typeof document === "undefined") return () => {};
  const onFocus = () => void internals.recheckEntitlementOnFocus();
  const onVisibility = () => {
    if (document.visibilityState === "visible") void internals.recheckEntitlementOnFocus();
  };
  window.addEventListener("focus", onFocus);
  document.addEventListener("visibilitychange", onVisibility);
  return () => {
    window.removeEventListener("focus", onFocus);
    document.removeEventListener("visibilitychange", onVisibility);
  };
}

export async function recheckEntitlementOnFocus(store: Store): Promise<void> {
  const internals = storeInternals(store);
  if (!store.state.signedIn) return;
  const now = Date.now();
  if (now - internals.lastFocusRecheckAt < FOCUS_RECHECK_MIN_MS) return;
  internals.lastFocusRecheckAt = now;
  try {
    await store.refreshEntitlement();
  } catch {
    /* honest no-op: the last folded entitlement stands */
  }
}

/**
 * Sign out: revoke + clear the vault slot + wipe the session, then reset.
 *
 * L3-WP19d: core wipes its in-memory session first and can then fail to erase the sealed one. The
 * app holds no session then, so the reset below runs all the same; what is still owed is said on
 * the sign-in step (session/signOut.ts) and this resolves. Any other failure rejects as before.
 */
export async function authLogout(store: Store): Promise<void> {
  const internals = storeInternals(store);
  store.stopEntitlementPoll();
  clearKycStarted(store); // CORE-ONBOARD-064: the next member starts with no verification in flight
  // L3-WP19: a claim read or session refresh still in flight must not sign the member back in.
  internals.claimSession.epoch++;
  // core#584: a Billing checkout attempt still checking for a held grant opens nothing after sign-out.
  internals.billingAttempt++;
  if (store.state.billingChecking) store.setState({ billingChecking: false });
  // L3-WP08b: the group thread held in memory goes first, so nothing held there is handed to link
  // ingest once the session ends (Rust refuses link ingest while signed out as well).
  invalidateGroupActions(store);
  clearThreadsAtSignOut();
  // L3-WP08c: before the session is ended, the group history is closed (a relay read still on its
  // way seals nothing) and its removal is recorded on disk, so a removal that fails below, or an
  // app that stops between here and there, is finished at the next start before history can open.
  const member = store.state.authSub ?? null;
  await beginSignOutGroupHistoryRemoval();
  let owed: SignOutOwed | null = null;
  let reportedFailure: { reason: unknown } | null = null;
  try {
    await bridge.auth.logout();
  } catch (e) {
    // L3-WP19d: core's own answer that it ended the session and owes only the erase of the saved
    // sign-in is a completed sign-out. It goes on below like any other (signed-out state, group
    // history removal that stays owed if it fails, never called off) and the prompt says what is owed.
    owed = signOutOwed(e);
    if (owed === null) {
      if (e instanceof InvokeTimeout) {
        // The webview stopped waiting, and the work in core goes on: whether the session ends is not
        // known yet, and a status read now can be stale. The removal stays owed and nothing is called
        // off; the next start or the next claim finishes it.
        throw e;
      }
      // A session end that is reported as failed is not proof that the session is still live (the
      // call can time out here while it finishes in Rust, and it can fail after the session was
      // ended on this device). So the status is read before anything is called off.
      let live: boolean | null;
      try {
        live = (await bridge.auth.status()).signedIn === true;
      } catch {
        live = null;
      }
      if (live === true) {
        // Still signed in: this sign-out owes nothing, and the member's claim opens the history
        // again (a removal owed since an earlier sign-out stays owed).
        await cancelSignOutGroupHistoryRemoval(member, (text) => store.toast(text));
      }
      // No deletion on an unknown status or a live session. If Core really
      // ended it, finish the same cleanup and preserve the original rejection.
      if (live !== false) throw e;
      reportedFailure = { reason: e };
    }
  }
  // L4-WP08c (review S4): the group identity links this device holds say which wallets were seen in
  // the member's groups; they go with the session. Rust retries a failed erase once, logs it and
  // leaves a notice for the next sign-in (showLinkEraseNotice); sign-out stands either way.
  try {
    await bridge.conversations.commsLinkErase();
  } catch {
    /* sign-out stands without it */
  }
  invalidateGroupActions(store);
  clearGroupSessionView();
  clearInbox();
  store.setState(signedOutState());
  // L3-WP02: a deliberate logout lands on the plain sign-in prompt, with no "session ended" notice.
  // L3-WP19d: unless the erase of the saved sign-in is still owed, which the prompt then says.
  settleResume(false, owed);
  store.save();
  // L3-WP08: the webview keys tied to the member go with the session (sensitiveData.ts). Only once
  // core holds no session: a sign-out that did not run threw above and left the member's state.
  clearMemberStorage();
  // L3-WP08c: the sealed group chat history kept on this device goes with the session (its key
  // first, then the files). Last, so the app already shows the signed-out state. A removal that
  // failed twice is said here and on the sign-in screen (SignOutEraseNotice), where the member can
  // try it again; it stays owed on disk until it is done. Sign-out stands either way.
  const notRemoved = await eraseGroupHistoryAtSignOut();
  if (notRemoved !== null) store.toast(groupHistoryNotRemoved(notRemoved));
  if (reportedFailure) throw reportedFailure.reason;
}

/** Open KYC in the browser; S2 status then arrives via userinfo polling. */
export async function kycStart(store: Store): Promise<void> {
  // Same hazard as "Manage account", but on the compliance path: `kyc_start`
  // opened a BARE authority URL, and the authority resolves identity from the
  // BROWSER's cookie. A member whose browser held a different Citrate session
  // was sent to verify THAT account — the exact failure seen 2026-08-06, where a
  // test member's KYC opened the admin's already-verified account.
  //
  // Route it through the identity-aware opener so we at least hint the intended
  // account and say plainly whose page this is. A server-side authenticated
  // hand-off is the real fix (see handoffs/IDENTITY_ACCOUNT_HANDOFF_2026-08-06).
  await store.openAuthorityPage("https://auth.citrate.ai/kyc/start", "identity verification");
}
