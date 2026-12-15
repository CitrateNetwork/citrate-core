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
//
// L3-WP08c (0.6.2): the control is still one click away, and it now asks before it signs out,
// because signing out removes the sealed group chat history kept on this device
// (session/groupHistoryErase.tsx). The question says so. Cancel is the focused choice.
import { useId, useState } from "react";
import type { AppState } from "../state";
import type { Store } from "../store";
import { ModalDialog } from "../ModalDialog";
import { GROUP_HISTORY_REMOVED_LINE } from "./groupHistoryErase";

/** Above the header panels (40) and level with the other scrims. */
const CONFIRM_Z = 50;

export type LogoutPlacement = "onboarding" | "app";

export function LogoutButton({
  store,
  s,
  placement,
  compact = false,
  onDark = false,
  label = "Log out",
}: {
  store: Pick<Store, "authLogout" | "setState" | "save">;
  s: Pick<AppState, "signedIn" | "authEmail" | "stage" | "s1">;
  placement: LogoutPlacement;
  /** Icon-only, for the collapsed sidebar. Keeps its accessible name. */
  compact?: boolean;
  /** On the dark sidebar: light text so the control stays visible. */
  onDark?: boolean;
  /** The words on the control and in the question's title ("Log out" by default). */
  label?: string;
}) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [asking, setAsking] = useState(false);
  const titleId = useId();
  const bodyId = useId();
  if (!s.signedIn) return null;
  const logOut = async () => {
    setAsking(false);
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
      onClick={() => {
        setFailed(false);
        setAsking(true);
      }}
      disabled={busy}
      aria-label={compact ? label : undefined}
      title={compact ? label : undefined}
      data-logout={placement}
      style={onDark ? { color: "rgba(205,231,214,.75)" } : undefined}
    >
      {compact ? (
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden focusable="false">
          <path d="M15 4h3a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-3M10 17l5-5-5-5M15 12H4"></path>
        </svg>
      ) : (
        label
      )}
    </button>
  );
  const question = asking && (
    <ModalDialog labelledBy={titleId} describedBy={bodyId} onEscape={() => setAsking(false)} focusKey="log-out" register="charter" zIndex={CONFIRM_Z} panelStyle={{ width: "min(440px, 100%)", background: "var(--srf-1)", color: "var(--tx-1)", border: "1px solid var(--line-1)", borderRadius: "var(--r-2)", padding: "18px 20px", display: "flex", flexDirection: "column", gap: 12, textAlign: "left" }}>
      <h2 id={titleId} style={{ margin: 0, fontSize: 15, fontWeight: 600 }}>
        {label} of Citrate Core?
      </h2>
      <p id={bodyId} style={{ margin: 0, fontSize: 13, lineHeight: 1.55, color: "var(--tx-2)" }}>
        {GROUP_HISTORY_REMOVED_LINE}
      </p>
      <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
        <button type="button" className="btn btn-ghost btn-sm" data-autofocus onClick={() => setAsking(false)}>
          Cancel
        </button>
        <button type="button" className="btn btn-danger btn-sm" onClick={() => void logOut()}>
          {label} and remove
        </button>
      </div>
    </ModalDialog>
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
        {question}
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
      {question}
    </div>
  );
}
