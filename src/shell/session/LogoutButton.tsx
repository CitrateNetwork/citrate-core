// L3-WP02 (lane L3 section 4, F-12): "Log out", one click away on every onboarding step and in
// the app's account area.
//
// Data source (Rule 7): store.authLogout (actions/l3/auth.ts), which calls bridge.auth.logout,
// the Rust `auth_logout`: revoke the refresh token at auth.citrate.ai, clear the custody vault
// slot, wipe the in-memory session.
//
// From onboarding the stage returns to the sign-in step first (as the wrong-account banner does),
// so the member lands on S1. From the app the stage is kept: the AuthGate sign-in covers the shell
// and a member who signs back in returns to where they were.
import { useState } from "react";
import type { AppState } from "../state";
import type { Store } from "../store";

export type LogoutPlacement = "onboarding" | "app";

export function LogoutButton({
  store,
  s,
  placement,
  compact = false,
  onDark = false,
}: {
  store: Pick<Store, "authLogout" | "setState" | "save">;
  s: Pick<AppState, "signedIn" | "authEmail" | "stage" | "s1">;
  placement: LogoutPlacement;
  /** Icon-only, for the collapsed sidebar. Keeps its accessible name. */
  compact?: boolean;
  /** On the dark sidebar: light text so the control stays visible. */
  onDark?: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  if (!s.signedIn) return null;
  const logOut = async () => {
    setBusy(true);
    setFailed(false);
    const before = { stage: s.stage, s1: s.s1 };
    try {
      if (placement === "onboarding") {
        store.setState({ stage: "s1", s1: "idle" });
        store.save();
      }
      await store.authLogout();
    } catch {
      // Still signed in: put the member back on the step they were on, and say so.
      if (placement === "onboarding") {
        store.setState(before);
        store.save();
      }
      setFailed(true);
    } finally {
      setBusy(false);
    }
  };
  const button = (
    <button
      type="button"
      className="btn btn-ghost btn-sm"
      onClick={() => void logOut()}
      disabled={busy}
      aria-label={compact ? "Log out" : undefined}
      title={compact ? "Log out" : undefined}
      data-logout={placement}
      style={onDark ? { color: "rgba(205,231,214,.75)" } : undefined}
    >
      {compact ? (
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden focusable="false">
          <path d="M15 4h3a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-3M10 17l5-5-5-5M15 12H4"></path>
        </svg>
      ) : (
        "Log out"
      )}
    </button>
  );
  const error = failed && (
    <span role="alert" style={{ fontSize: 11.5, color: "var(--danger)" }}>
      Could not log out. Try again.
    </span>
  );
  if (placement === "app") {
    return (
      <span style={{ display: "inline-flex", flexDirection: "column", alignItems: compact ? "center" : "flex-start", gap: 4 }}>
        {button}
        {error}
      </span>
    );
  }
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      <span style={{ fontSize: 12, color: "var(--tx-3)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
        Signed in as {s.authEmail ?? "your account"}
      </span>
      <span>{button}</span>
      {error}
    </div>
  );
}
