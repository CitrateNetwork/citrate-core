// =====================================================================
// citrate-core: the Wallet's membership standing line (L0-WP29, owner decision D4)
//
// One small line: where the signed-in member stands on the way to a membership and what to do
// next. The sentence and the next step are core's (membership_standing `copy_for`); this view
// adds no wording of its own beyond its two buttons. The sponsor's own code, when a mint was
// refused, is under "Details for support" only.
//
// Data source: the `membership_standing` command (membershipStanding.ts). When core has nothing
// to say (an older identity service, a network with no member accounts, a failed read) the line
// is not rendered at all.
// =====================================================================
import { useCallback, useEffect, useState } from "react";
import { defaultStandingIo, loadMembershipStanding, standingNeedsVerify, type StandingIo, type StandingView } from "./membershipStanding";

export interface MembershipStandingViewProps {
  view: StandingView | null;
  busy: boolean;
  onRefresh: () => void;
  /** Opens the identity verification flow; the button is shown only when that is the next step. */
  onVerify?: () => void;
}

/** The line itself (pure: rendered from a view). */
export function MembershipStandingView({ view, busy, onRefresh, onVerify }: MembershipStandingViewProps) {
  if (!view || !view.applies || !view.copy) return null;
  const c = view.copy;
  return (
    <div
      role="status"
      data-testid="membership-standing"
      data-standing={c.code}
      className="surface"
      style={{ padding: "10px 16px", display: "flex", flexDirection: "column", gap: 4 }}
    >
      <div style={{ display: "flex", alignItems: "baseline", gap: 10, flexWrap: "wrap" }}>
        <span className="eyebrow">Membership</span>
        <span style={{ fontSize: 12.5, lineHeight: 1.5, color: c.ok ? "var(--tx-2)" : "var(--tx-1)" }}>{c.text}</span>
        <span style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
          {onVerify && standingNeedsVerify(view) && (
            <button className="btn btn-secondary btn-sm" onClick={onVerify} data-testid="membership-standing-verify">
              Verify identity
            </button>
          )}
          <button className="btn btn-ghost btn-sm" onClick={onRefresh} disabled={busy} data-testid="membership-standing-refresh">
            {busy ? "Checking" : "Check again"}
          </button>
        </span>
      </div>
      {c.next && (
        <span data-testid="membership-standing-next" style={{ fontSize: 12, lineHeight: 1.5, color: "var(--tx-2)" }}>
          {c.next}
        </span>
      )}
      {view.detail && (
        <details>
          <summary style={{ fontSize: 11, color: "var(--tx-3)", cursor: "pointer" }}>Details for support</summary>
          <code className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)", wordBreak: "break-all" }}>
            {view.detail}
          </code>
        </details>
      )}
    </div>
  );
}

export interface MembershipStandingLineProps {
  onVerify?: () => void;
  /** For tests; the desktop bridge otherwise. */
  io?: StandingIo;
}

/** Reads the standing once when shown and again on "Check again". */
export function MembershipStandingLine({ onVerify, io }: MembershipStandingLineProps) {
  const [view, setView] = useState<StandingView | null>(null);
  const [busy, setBusy] = useState(false);

  const read = useCallback(async () => {
    setBusy(true);
    try {
      const v = await loadMembershipStanding(io ?? (await defaultStandingIo()));
      setView(v);
    } catch {
      setView(null);
    } finally {
      setBusy(false);
    }
  }, [io]);

  useEffect(() => {
    void read();
  }, [read]);

  return <MembershipStandingView view={view} busy={busy} onRefresh={() => void read()} {...(onVerify ? { onVerify } : {})} />;
}
