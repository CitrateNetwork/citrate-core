// L3-WP19: who the membership banner is talking to, and the live claim read behind it.
//
// Reported 2026-11-27 (owner): every free member saw the red "Membership lapsed ... Renew" banner,
// and a member who then paid kept seeing it. Three causes, one per function here:
//   1. `neverHeldMembership`: a free member's `/userinfo` carries no tier claim, so the entitlement
//      engine folds `tier: free, entitlement: lapsed` for them exactly as for a member whose year
//      ran out. Nothing told the two apart, so every free member was told to renew.
//   2. `checkoutAwaiting`: after checkout opens, nothing said "you just paid" until the claim or
//      chain evidence of the grant arrived. Paid orders whose grant the server refuses never got
//      there: re-driving the 17 stuck orders on 2026-11-27 showed 10 refused because the member
//      never linked a wallet in Core (`grant_denied_no_member_wallet`, `walletLinkNeeded`), and
//      others held until identity verification is done (`denied_backoff`).
//   3. `readLiveClaim`: the post-checkout poll and the focus re-check read `/userinfo` with the
//      in-memory access token, which the authority expires after an hour. On a node left open
//      longer, every read was a 401 that the poll swallowed, so a claim that did land was never
//      folded until the app restarted.
//
// Data sources (Rule 7), every one already folded into AppState:
//   - `entitlement`, `tier`, `authExpiresAt`, `s2`: the live `/userinfo` claim (applyAuthStatus),
//     `s2` from its `kyc_status`;
//   - `hasGrant`, `hasSbt`: the chain 40204 grant read (reconciledGrantPatch);
//   - `walletAddr` (the claim's `wallet_address`) against `custodyAddr` (this device's custody EOA,
//     from the wallet read): the link the grant needs, as store.walletIsLinked() reads it;
//   - `s3`: the persisted membership checkout step ("paying" = a checkout was opened on this
//     device and no grant has settled; "settled" = the grant landed on chain);
//   - `membershipCheckoutAt`: when this session opened checkout (in memory).
// The app cannot read the order itself (core-membership's order route takes only its own client's
// tokens, see src/onboarding/grantDelay.ts), so nothing here ever claims a payment went through.

//
// L3-WP19c (core#1754): `readLiveClaim` also decides when to stop. One install called /me about
// every 2 s for hours, every call a 401: a session the authority no longer accepts was read again
// by every poll tick, with nothing counting the failures. Now a 401 that one refresh does not cure
// is a failed round; rounds back off (doubling, capped, jittered), and after SESSION_RETRY_MAX of
// them the session is given up here ("notUnlocked": the sealed session stays in core) and no caller
// reaches the authority again until a sign-in (resetSessionRecovery). The session is ended at once
// ("ended") for one reason only: core reports that the token endpoint refused the refresh
// (refreshFailureKind "refused"). The error text never decides.

import type { AuthStatus } from "../../../bridge/types";
import { refreshFailureKind, type ResumeEnd } from "../../session/resume";
import type { AppState } from "../../state";
import type { Store } from "../../store";

/** The AppState fields the membership banner reads. */
export type MembershipFacts = Pick<
  AppState,
  | "entitlement"
  | "membershipActivating"
  | "hasGrant"
  | "hasSbt"
  | "s3"
  | "s2"
  | "authExpiresAt"
  | "membershipCheckoutAt"
  | "walletAddr"
  | "custodyAddr"
>;

/**
 * True when the authority serves THIS device's custody wallet as the member's `wallet_address`.
 * An unread side reads false, never an optimistic yes (store.walletIsLinked delegates here).
 */
export function walletLinked(s: Pick<AppState, "walletAddr" | "custodyAddr">): boolean {
  const claim = (s.walletAddr || "").toLowerCase();
  const custody = (s.custodyAddr || "").toLowerCase();
  return claim !== "" && custody !== "" && claim === custody;
}

/**
 * True only when the link is known to be missing: this device's custody wallet has been read and
 * the claim does not serve it. Before the wallet read lands nothing is known, so the banner does
 * not ask for a link it may not need.
 */
export function walletLinkNeeded(s: Pick<AppState, "walletAddr" | "custodyAddr">): boolean {
  return (s.custodyAddr || "") !== "" && !walletLinked(s);
}

/**
 * True when nothing on this device or in the claim says this account ever held a membership: no
 * grant or SBT read on chain, no settled checkout, and no entitlement expiry in the claim (a free
 * member's claim carries none). A lapsed member always has at least one of these, so they keep the
 * renewal path (the 2026-09-11 safeguard still restores a member whose SBT is on chain).
 */
export function neverHeldMembership(s: Pick<AppState, "hasGrant" | "hasSbt" | "s3" | "authExpiresAt">): boolean {
  return !s.hasGrant && !s.hasSbt && s.s3 !== "settled" && !s.authExpiresAt;
}

/**
 * True when a membership checkout was opened and its grant has not settled: this session opened
 * it (`membershipCheckoutAt`), or an earlier one did (`s3: "paying"` is persisted). Opening is all
 * the app can see; whether the member paid is the server's to say.
 */
export function checkoutAwaiting(s: Pick<AppState, "s3" | "membershipCheckoutAt">): boolean {
  return typeof s.membershipCheckoutAt === "number" || s.s3 === "paying";
}

/**
 * A free member on the free plan: the claim reads lapsed only because it carries no tier, nothing
 * shows a past membership, no checkout is waiting, and no grant is visibly in flight.
 */
export function isFreeMember(s: MembershipFacts): boolean {
  return s.entitlement === "lapsed" && !s.membershipActivating && !checkoutAwaiting(s) && neverHeldMembership(s);
}

/** The authority's 401 as the kit reports it (kit/src/oidc.rs `AuthError::Unauthorized`). */
export function isSessionExpiredError(err: unknown): boolean {
  const msg = err instanceof Error ? err.message : String(err);
  return /session expired|not authorized/i.test(msg);
}

/**
 * The session state `readLiveClaim` shares across its callers (one per Store): the refresh in
 * flight, and an epoch that sign-out advances.
 */
export interface ClaimSession {
  refreshing: Promise<AuthStatus> | null;
  /** The epoch the refresh in flight started in: a refresh from before a sign-out is never joined. */
  refreshingEpoch: number;
  /** Advanced by sign-out. */
  epoch: number;
  /** Advanced by every completed sign-in (#825): a re-logout runs only when none came since. */
  signIns: number;
  /** L3-WP19c: what the failed rounds add up to (see SessionRecovery). */
  recovery: SessionRecovery;
}

/**
 * L3-WP19c (core#1754): the count behind "stop asking". A round is a 401 on the live claim that one
 * refresh did not cure. Held in memory only; it carries no token and no claim.
 */
export interface SessionRecovery {
  /** Failed rounds in a row. A read that works clears it. */
  failures: number;
  /** No request is made before this time (ms since the epoch); 0 when there is nothing to wait for. */
  notBefore: number;
  /**
   * Set once the session is given up: "ended" (core reports the token endpoint refused the
   * refresh: the one case in which the sealed session is erased), "notUnlocked" (SESSION_RETRY_MAX
   * rounds in a row did not renew it: the vault stayed locked, the authority could not be reached
   * or kept failing, or it still answered 401 after a refresh; the sealed session is kept).
   * Cleared only by a sign-in.
   */
  ended: ResumeEnd;
  /** The member was put on the sign-in prompt for this (actions/l3/auth.ts endSession), once. */
  prompted: boolean;
  /** The refresh the last failed round was counted for, so callers that shared it count it once. */
  lastRound: Promise<AuthStatus> | null;
  /**
   * The wipe of a refused session in core (actions/l3/auth.ts endSession); a sign-in waits for
   * it. Null for a session that was only given up: nothing is wiped then.
   */
  wiping: Promise<void> | null;
}

/**
 * At most this many failed rounds in a row before the session is given up. With the waits below
 * that is 15 waits: 5, 10, 20, 40, 80 and 160 s, then nine at the 5 minute cap, so the sixteenth
 * failed round comes 50 minutes 15 seconds after the first at the longest (no jitter taken off)
 * and about 25 minutes at the shortest (every wait halved). Long enough to sit out a short outage of the
 * authority, an app update of it, or a member away from a keychain prompt; and at the cap it is
 * 12 rounds an hour, which is not a loop. sessionRetrySchedule states it; the tests assert it.
 */
export const SESSION_RETRY_MAX = 16;
/** The wait after the first failed round; it doubles with each further one. */
export const SESSION_BACKOFF_BASE_MS = 5_000;
/** The longest wait between two rounds. Reached from the seventh failed round on. */
export const SESSION_BACKOFF_CAP_MS = 5 * 60_000;

/** The session was given up: nothing is asked of the authority until the member signs in. */
export const SESSION_ENDED = "auth: this session ended, sign in again";
/** A failed round is being waited out: nothing is asked of the authority yet. */
export const SESSION_BACKING_OFF = "auth: waiting before asking the authority again";

/**
 * The wait after the `failures`-th failed round in a row: the base doubled each round, capped,
 * then jittered to between half and the whole of that (`random` in [0, 1)), so installs that fail
 * together do not come back together.
 */
export function sessionBackoffMs(failures: number, random: number): number {
  const doublings = Math.min(Math.max(failures - 1, 0), 30);
  const whole = Math.min(SESSION_BACKOFF_CAP_MS, SESSION_BACKOFF_BASE_MS * 2 ** doublings);
  const r = Number.isFinite(random) ? Math.min(Math.max(random, 0), 1) : 1;
  return whole * (0.5 + 0.5 * r);
}

/**
 * The waits between failed rounds until the session is given up, in order, for one jitter value
 * (`random` in [0, 1); 1 is the longest, 0 the shortest): SESSION_RETRY_MAX - 1 of them.
 */
export function sessionRetrySchedule(random: number): number[] {
  return Array.from({ length: SESSION_RETRY_MAX - 1 }, (_, i) => sessionBackoffMs(i + 1, random));
}

function newSessionRecovery(): SessionRecovery {
  return { failures: 0, notBefore: 0, ended: null, prompted: false, lastRound: null, wiping: null };
}

/** A sign-in (or a launch resume that worked) starts the count again. */
export function resetSessionRecovery(session: ClaimSession): void {
  session.recovery = newSessionRecovery();
}

export function newClaimSession(): ClaimSession {
  return { refreshing: null, refreshingEpoch: 0, epoch: 0, signIns: 0, recovery: newSessionRecovery() };
}

/** The time and the jitter source `readLiveClaim` uses; a test passes its own. */
export interface SessionClock {
  now(): number;
  random(): number;
}

const SYSTEM_CLOCK: SessionClock = { now: () => Date.now(), random: () => Math.random() };

/**
 * Count one failed round, once per refresh however many callers shared it.
 *  - "refused": core reports that the token endpoint refused the refresh (refreshFailureKind
 *    "refused"). The authority's own decision: the session is over now.
 *  - "waited": every other failed round. The refresh could not be completed (the vault stayed
 *    locked, the authority was not reached, timed out or answered an error, the answer failed a
 *    check, or the failure carries no kind at all), or it worked and the claim still read 401.
 *    None of these says the session is over, so the round is waited out and tried again; after
 *    SESSION_RETRY_MAX in a row the session is given up as "notUnlocked", which erases nothing.
 */
function noteFailedRound(
  session: ClaimSession,
  round: Promise<AuthStatus>,
  kind: "refused" | "waited",
  clock: SessionClock,
): void {
  const r = session.recovery;
  if (r.ended || r.lastRound === round) return;
  r.lastRound = round;
  if (kind === "refused") {
    r.ended = "ended";
    return;
  }
  r.failures += 1;
  if (r.failures >= SESSION_RETRY_MAX) {
    r.ended = "notUnlocked";
    return;
  }
  r.notBefore = clock.now() + sessionBackoffMs(r.failures, clock.random());
}

/** The read was overtaken by a sign-out: nothing it returned may be folded. */
export const SIGNED_OUT_DURING_READ = "auth: signed out while the claim was being read";

/**
 * The live `/userinfo` claim. When the access token has expired (a 401), renew the session from
 * the vaulted refresh token (the same silent refresh launch uses) and read again.
 *  - One refresh at a time: the poll and the focus re-check can both hit the 401, and the
 *    authority rotates refresh tokens and revokes the grant when a used one is presented again,
 *    so concurrent callers share the refresh in flight.
 *  - A sign-out while the refresh runs wins: the refresh may have written a new refresh token
 *    and session after logout wiped them, so they are wiped again (auth.logout) and the read
 *    rejects. A sign-out during the read rejects too, so no caller re-signs the member in.
 * Any other failure, or a refresh the authority declines, is thrown unchanged: nothing is
 * fabricated, and a different subject is refused inside the refresh itself (A3-04).
 *
 * L3-WP19c (core#1754), so that no caller can ask without end:
 *  - a 401 the refresh did not cure is a failed round (noteFailedRound). Until its wait is over
 *    the read is refused here with SESSION_BACKING_OFF and no request is made. Only a refresh the
 *    token endpoint refused (core's kind "refused") ends the session at once;
 *  - once the session is given up (`session.recovery.ended`) every read is refused here with
 *    SESSION_ENDED and no request is made, until resetSessionRecovery (a sign-in).
 * The caller that owns the store turns `ended` into the signed-out state and the sign-in prompt
 * (actions/l3/auth.ts liveClaim).
 */
export async function readLiveClaim(
  auth: { userinfo(): Promise<AuthStatus>; refresh(): Promise<AuthStatus>; logout(): Promise<void> },
  session: ClaimSession,
  clock: SessionClock = SYSTEM_CLOCK,
): Promise<AuthStatus> {
  if (session.recovery.ended) throw new Error(SESSION_ENDED);
  if (clock.now() < session.recovery.notBefore) throw new Error(SESSION_BACKING_OFF);
  const epoch = session.epoch;
  const signIns = session.signIns;
  // A round is counted only for the session it belongs to: not after a sign-out, nor a new sign-in.
  const sameSession = () => session.epoch === epoch && session.signIns === signIns;
  let claim: AuthStatus;
  try {
    claim = await auth.userinfo();
  } catch (err) {
    if (!isSessionExpiredError(err)) throw err;
    let round = session.refreshing;
    if (!round || session.refreshingEpoch !== epoch) {
      const refreshing: Promise<AuthStatus> = auth.refresh().finally(() => {
        if (session.refreshing === refreshing) session.refreshing = null;
      });
      session.refreshing = refreshing;
      session.refreshingEpoch = epoch;
      round = refreshing;
    }
    try {
      await round;
    } catch (refreshErr) {
      if (sameSession()) {
        noteFailedRound(session, round, refreshFailureKind(refreshErr) === "refused" ? "refused" : "waited", clock);
      }
      throw refreshErr;
    } finally {
      // Whether the refresh resolved or failed, it may have stored a rotated token after the
      // sign-out wiped the vault: wipe again, and report the sign-out rather than the result.
      // Not when the member signed in again meanwhile (#825): that logout would end the NEW
      // session; the new sign-in wrote its own token over anything the stale refresh stored.
      if (session.epoch !== epoch) {
        if (session.signIns === signIns) await auth.logout().catch(() => {});
        throw new Error(SIGNED_OUT_DURING_READ);
      }
    }
    try {
      claim = await auth.userinfo();
    } catch (again) {
      if (isSessionExpiredError(again) && sameSession()) noteFailedRound(session, round, "waited", clock);
      throw again;
    }
  }
  if (session.epoch !== epoch) throw new Error(SIGNED_OUT_DURING_READ);
  if (sameSession() && (session.recovery.failures !== 0 || session.recovery.notBefore !== 0)) {
    session.recovery = newSessionRecovery();
  }
  return claim;
}

/** What the banner's button does. */
export type BannerAction = "renew" | "upgrade" | "link" | "verify";

/**
 * Run the banner's call to action through the seams that already exist:
 *  - renew: the renewal checkout (store.renewMembership), for a member whose membership lapsed;
 *  - upgrade: the guarded checkout for a free member (store.becomeMember: link the wallet first,
 *    never for an account that already holds the grant), as Settings › Billing does;
 *  - link: the wallet link ceremony (store.linkWallet: provisions the device wallet, opens the
 *    personal_sign review; nothing is signed until the member approves, no funds move);
 *  - verify: the identity verification flow (store.onS2Start: opens KYC, polls the claim).
 * After link or verify, keep watching the entitlement so the banner clears once the grant lands.
 */
export async function runBannerAction(store: Store, action: BannerAction): Promise<void> {
  if (action === "renew") return store.renewMembership();
  if (action === "upgrade") return store.becomeMember();
  if (action === "link") await store.linkWallet();
  else store.onS2Start();
  store.startEntitlementPoll();
}
