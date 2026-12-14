// =====================================================================
// citrate-core: the 0.5.9 wizard stage, moved into the app (L3-WP01 part b; lanes/L3 L3-WP01
// steps 5 and 6, AR-E4.1, F-11)
//
// A member saved mid-wizard (stage s2..s7) lands in the app after sign-in: the stage becomes
// "done" and every onboarding field is kept, so the setup cards (L3-WP05/WP06) show the same
// state the old pages did (a checkout in progress reads "Payment in progress" from s3). s0 and s1
// stay: a member who never signed in still signs in first.
// The launch re-check of a checkout from the chain ran only on stage s3; a migrated member is on
// "done", so it now runs while a checkout is in progress (s3 "paying") too.
// Data sources (Rule 7): the persisted app state (loadState); the re-check reads the chain grant
// (settleS3IfAlreadyGranted, unchanged).
// =====================================================================
import type { AppState } from "../../shell/state";

const LEGACY: ReadonlySet<string> = new Set(["s2", "s3", "s4", "s5", "s6", "s7"]);

/** The saved state with a 0.5.9 wizard stage moved to "done"; anything else unchanged. */
export function migrateLegacyStage<T extends Partial<Pick<AppState, "stage">>>(saved: T): T {
  return typeof saved.stage === "string" && LEGACY.has(saved.stage) ? { ...saved, stage: "done" } : saved;
}

/** Whether launch asks the chain if a checkout already settled: on the old S3 page, or while a
 *  checkout is in progress anywhere (a migrated member is on "done"). */
export function launchS3Recheck(s: Pick<AppState, "stage" | "s3">): boolean {
  return s.stage === "s3" || s.s3 === "paying";
}
