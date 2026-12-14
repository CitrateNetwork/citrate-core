// L3-WP19d (core#1754 follow-up): a sign-out whose erase of the saved sign-in is still owed.
//
// Data source (Rule 7): bridge.auth.logout, the Rust `auth_logout` (kit oidc.rs
// AuthManager::logout). Core wipes its in-memory session first, always. It can then fail to erase
// the sealed one (the vault cannot be opened, or the write fails). When that happens the app holds
// no session, so the member is shown as signed out, and is told plainly what is still owed:
//   - "eraseOwed": core noted the owed erase beside the vault. It finishes the erase at its next
//     start, before any session is restored, and restores nothing from the saved sign-in.
//   - "eraseUnrecorded": core could not write that note either. The running app still restores
//     nothing, and the next sign-in erases first; nothing on disk says so for the next start.
// Neither is ever reported as a completed sign-out. Any other failure means the sign-out did not
// run in core at all: the member is still signed in and is told to try again.
import type { AppState } from "../state";
import type { ResumeEnd } from "./resume";
import { authResume } from "./resume";

export type SignOutOwed = "eraseOwed" | "eraseUnrecorded";

export const ERASE_OWED_NOTICE =
  "You are signed out. The saved sign-in on this computer could not be erased just now. The app finishes erasing it the next time it starts and does not use it again.";

export const ERASE_UNRECORDED_NOTICE =
  "You are signed out. The saved sign-in on this computer could not be erased, and the app could not note that for its next start. Sign in and sign out again before you close the app.";

export const SIGN_OUT_FAILED_NOTICE = "Could not sign out. Try again.";

/** The words of core's two sign-out failures (kit oidc.rs AuthError Custody, SignOutNotRecorded). */
const CUSTODY = "custody vault locked or unavailable";
const UNRECORDED = "could not be recorded";

/**
 * What a failed bridge.auth.logout() leaves owed: core's own answer that it could not erase the
 * sealed session. null for any other failure (the sign-out did not run; nothing changed).
 */
export function signOutOwed(err: unknown): SignOutOwed | null {
  const msg = err instanceof Error ? err.message : typeof err === "string" ? err : "";
  if (!msg.includes(CUSTODY)) return null;
  return msg.includes(UNRECORDED) ? "eraseUnrecorded" : "eraseOwed";
}

/** The notice for a sign-out that still owes its erase; null for every other resume end. */
export function eraseNotice(ended: ResumeEnd): string | null {
  if (ended === "eraseOwed") return ERASE_OWED_NOTICE;
  if (ended === "eraseUnrecorded") return ERASE_UNRECORDED_NOTICE;
  return null;
}

/** Whether the last sign-out still owes its erase (cleared by the next sign-in). */
export function signOutEraseOwed(): boolean {
  return eraseNotice(authResume.get().ended) !== null;
}

/**
 * Settings, "Sign out": says "Signed out" only when the erase was done. When it is owed the
 * sign-in prompt that replaces the app carries the notice, and nothing is toasted here.
 */
export async function signOutFromSettings(store: { authLogout(): Promise<void>; toast(text: string): void }): Promise<void> {
  try {
    await store.authLogout();
  } catch {
    store.toast(SIGN_OUT_FAILED_NOTICE);
    return;
  }
  if (signOutEraseOwed()) return;
  store.toast("Signed out. Your saved sign-in was erased from this computer.");
}

/**
 * Onboarding, "Sign out & switch account": the member lands on the sign-in step. If the sign-out
 * did not run they are put back on the step they were on and told; if its erase is owed the
 * sign-in step carries the notice (SignOutEraseNotice).
 */
export async function signOutToSwitchAccount(
  store: { authLogout(): Promise<void>; toast(text: string): void; setState(patch: Partial<AppState>): void; save(): void },
  before: Pick<AppState, "stage" | "s1">,
): Promise<void> {
  store.setState({ stage: "s1", s1: "idle" });
  store.save();
  try {
    await store.authLogout();
  } catch {
    store.setState({ stage: before.stage, s1: before.s1 });
    store.save();
    store.toast(SIGN_OUT_FAILED_NOTICE);
  }
}
