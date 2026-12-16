// =====================================================================
// citrate-core: the launch session resume state (L3-WP02, lane L3 section 4, F-12)
//
// The session survives a restart: the OIDC refresh token is sealed in the custody vault (kit
// oidc.rs REFRESH_SLOT "oidc-refresh") and resumeSession (actions/l3/auth.ts) refreshes it after
// the custody unlock. `signedIn` is never persisted (state/l3.ts, HIPAA: no account PII in webview
// storage), so without this state the AuthGate showed "Sign in to continue" while the resume ran.
//
// Data source (Rule 7): the outcome of bridge.auth.refresh() (the Rust `auth_refresh`, which reads
// the vault slot and asks auth.citrate.ai), classified by the kind core gives a failure (L3-WP19c;
// the kit's AuthError text only for a rejection that carries no kind).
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
 * "eraseOwed" / "eraseUnrecorded" (L3-WP19d, ./signOut.ts): the member signed out and core
 * could not erase the saved sign-in yet;
 * null: nothing to explain (never signed in, or logged out on purpose).
 */
export type ResumeEnd = "ended" | "notUnlocked" | "eraseOwed" | "eraseUnrecorded" | null;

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
 * L3-WP19c (core#1754): what a failed bridge.auth.refresh() means, as core classified it (kit
 * oidc.rs RefreshFailureKind, carried on the rejection as `kind`; bridge types AuthRefreshFailed).
 *  - "refused": the token endpoint answered the refresh with the OAuth error invalid_grant. The
 *    only kind that says the session is over;
 *  - "transient": the refresh could not be completed and nothing says the session is over (the
 *    authority was not reached, timed out, or answered something else);
 *  - "locked": the sealed session could not be read or stored on this computer;
 *  - "notSignedIn": there is no session, or a sign-out or sign-in overtook the refresh;
 *  - "invalid": the answer failed this build's own checks.
 */
export type RefreshFailureKind = "refused" | "transient" | "locked" | "notSignedIn" | "invalid";

const REFRESH_FAILURE_KINDS: readonly string[] = ["refused", "transient", "locked", "notSignedIn", "invalid"];

/**
 * The kind core gave a failed refresh, or null when the rejection carries none (the invoke itself
 * timed out, or a build of core from before the kinds). Reads the `kind` field only: the message
 * text never decides, so no wording can be mistaken for the authority's decision.
 */
export function refreshFailureKind(err: unknown): RefreshFailureKind | null {
  if (!err || typeof err !== "object") return null;
  const kind = (err as { kind?: unknown }).kind;
  return typeof kind === "string" && REFRESH_FAILURE_KINDS.includes(kind) ? (kind as RefreshFailureKind) : null;
}

/**
 * Classify a failed bridge.auth.refresh() for the launch notice. By the kind core gave it
 * (refreshFailureKind): "refused" ends the session; no sealed token or no session is a plain
 * sign-in; anything else means the session could not be unlocked now. Only a rejection that carries
 * no kind is read by the kit's AuthError text, as before: a reply in which the authority declined
 * the token ends the session; no sealed token (the custody slot is empty or the vault is
 * unavailable) or no session is a plain sign-in; anything else (no network, the authority down or
 * failing with a 5xx) means the session could not be unlocked now. This only chooses the words of
 * the sign-in prompt; it never erases a session (the launch path keeps the sealed one).
 */
export function classifyRefreshFailure(err: unknown): ResumeEnd {
  const kind = refreshFailureKind(err);
  if (kind) return kind === "refused" ? "ended" : kind === "locked" || kind === "notSignedIn" ? null : "notUnlocked";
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
