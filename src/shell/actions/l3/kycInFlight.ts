// CORE-ONBOARD-064: whether this session started an identity verification that may still be in
// the browser (the member is capturing, or the engine has not decided yet).
//
// Why: identity writes the KYC claim only when a case is decided. Until then `/userinfo` answers
// `kyc_status: "none"` for a member who is in the middle of verifying. A "none" must clear a stale
// local "pending" (a verification from an earlier session that identity no longer knows of, the
// TIER-064 finding), but it must not clear the "pending" of a verification the member started a
// minute ago in this session. This module is the one place that tells the two apart.
//
// Data source (Rule 7): this session only (in memory, per Store). Never persisted: after a
// relaunch nothing is in flight, so identity's answer stands.

import type { Store } from "../../store";

/** How long a verification started here counts as in flight: the S2 poll's own bound (about an
 *  hour: 10 minutes at 5 s, then 50 minutes at 30 s; onboarding.ts KYC_POLL_*). */
export const KYC_IN_FLIGHT_MS = 60 * 60_000;

const startedAt = new WeakMap<Store, number>();

/** Record that this session just opened the verification flow. */
export function markKycStarted(store: Store, nowMs: number = Date.now()): void {
  startedAt.set(store, nowMs);
}

/** True while a verification opened in this session may still be undecided at identity. */
export function kycStartInFlight(store: Store, nowMs: number = Date.now()): boolean {
  const at = startedAt.get(store);
  return at !== undefined && nowMs - at >= 0 && nowMs - at < KYC_IN_FLIGHT_MS;
}

/** Forget it (sign-out: the next member starts with nothing in flight). */
export function clearKycStarted(store: Store): void {
  startedAt.delete(store);
}
