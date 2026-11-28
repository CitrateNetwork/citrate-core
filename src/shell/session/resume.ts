// =====================================================================
// citrate-core: the launch session resume state (L3-WP02, lane L3 section 4, F-12)
//
// The session survives a restart: the OIDC refresh token is sealed in the custody vault (kit
// oidc.rs REFRESH_SLOT "oidc-refresh") and resumeSession (actions/l3/auth.ts) refreshes it after
// the custody unlock. `signedIn` is never persisted (state/l3.ts, HIPAA: no account PII in webview
// storage), so without this state the AuthGate showed "Sign in to continue" while the resume ran.
//
// Data source (Rule 7): the outcome of bridge.auth.refresh() (the Rust `auth_refresh`, which reads
// the vault slot and asks auth.citrate.ai), classified by the kit's AuthError text.
//
// Session only: this slice is never persisted. It holds no identity and no token.
// =====================================================================
import { createSlice } from "../slices/createSlice";
import { registerSlice } from "../slices/registry";
import { BRIDGE_MODE } from "../../bridge/mode";

/**
 * Where the launch resume stands. "resuming": the sealed session is being read and refreshed;
 * "signedIn": a live session; "signedOut": no session (never signed in, declined, timed out, or
 * logged out). L3-WP03 (local unlock) may add a state when it opens.
 */
export type AuthResumeState = "resuming" | "signedIn" | "signedOut";

/**
 * Why a resume ended signed out, when the member should be told:
 * "ended": auth.citrate.ai declined the refresh (revoked, or older than its 14 days);
 * "notUnlocked": the authority could not be reached, or the resume did not settle in time;
 * null: nothing to explain (never signed in, or logged out on purpose).
 */
export type ResumeEnd = "ended" | "notUnlocked" | null;

export interface AuthResume {
  authResume: AuthResumeState;
  ended: ResumeEnd;
}

/** The refresh token's lifetime at the authority (citrate-identity src/auth/account-epoch.ts). */
export const REFRESH_LIFETIME_DAYS = 14;

/** A resume that has not settled by then gives the member the sign-in prompt (lane risk note). */
export const RESUME_BOUND_MS = 20_000;

/** The state a build starts in: a Tauri build has a sealed session to try; web-dev has none. */
export function initialAuthResume(mode: "sim" | "tauri"): AuthResume {
  return mode === "tauri" ? { authResume: "resuming", ended: null } : { authResume: "signedOut", ended: null };
}

export const authResume = registerSlice({
  id: "l3.authResume",
  lane: "L3",
  slice: createSlice<AuthResume>(initialAuthResume(BRIDGE_MODE)),
  // Not persisted: re-derived on every launch from the sealed session.
});

export const useAuthResume = authResume.use;

/**
 * Classify a failed bridge.auth.refresh() by the kit's AuthError text (kit oidc.rs Display):
 * a reply in which the authority declined the token ends the session; no sealed token (the custody
 * slot is empty or the vault is unavailable) or no session is a plain sign-in; anything else (no
 * network, the authority down or failing with a 5xx) means the session could not be unlocked now.
 */
export function classifyRefreshFailure(err: unknown): ResumeEnd {
  const msg = err instanceof Error ? err.message : String(err);
  if (/custody vault locked or unavailable|not signed in/i.test(msg)) return null;
  if (/session expired|not authorized|token exchange rejected|id_token validation failed/i.test(msg)) return "ended";
  const rejected = /rejected the request \(HTTP (\d{3})\)/i.exec(msg);
  if (rejected && rejected[1].startsWith("4")) return "ended";
  return "notUnlocked";
}

/** The launch resume settled: a live session, or signed out for the given reason. */
export function settleResume(signedIn: boolean, ended: ResumeEnd = null): void {
  authResume.set(signedIn ? { authResume: "signedIn", ended: null } : { authResume: "signedOut", ended });
}

/** The resume did not settle within RESUME_BOUND_MS. Changes nothing once it has settled. */
export function resumeTimedOut(): void {
  if (authResume.get().authResume !== "resuming") return;
  authResume.set({ authResume: "signedOut", ended: "notUnlocked" });
}
