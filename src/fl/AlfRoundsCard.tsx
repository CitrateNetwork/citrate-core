// =====================================================================
// citrate-core 0.6.0 (L8-WP16c): the ALF tab's "Contribute compute" card, from the signed round
// catalogue. It replaces the fixed "activating soon" seam.
// Data source (Rule 7): bridge.trainTogether.rounds() (fl_together_rounds: the active profile's
// flCoordinator, its signed GET /v1/rounds verified in core). Only rounds of kind "cooperative"
// are ALF's. Until one is listed (reading, none listed, or a failed read) the card keeps the
// "activating soon" seam with core's reason and offers no start control: it never fakes a round
// (the ban the protected alfSurfaceHonesty tripwire carries). "activating soon" goes only when a
// cooperative round is listed.
// =====================================================================
import { useEffect, useState } from "react";
import type { RoundCatalogEntry, TogetherRounds } from "../bridge/lanes/l8";

/** The Train together route (Groups › Train together). */
export const TRAIN_TOGETHER_ROUTE = "groups/train";

type Read = "reading" | { coop: RoundCatalogEntry[]; operator: string } | { none: string };

const day = (unixSecs: number) => new Date(unixSecs * 1000).toLocaleDateString("en-US", { month: "short", day: "numeric", timeZone: "UTC" });

export function AlfRoundsCard({ rounds, go, style }: { rounds: () => Promise<TogetherRounds>; go: (route: string) => void; style?: React.CSSProperties }) {
  const [read, setRead] = useState<Read>("reading");
  useEffect(() => {
    let live = true;
    rounds().then(
      (r) => {
        if (!live) return;
        if (r.state === "listed") {
          const coop = r.rounds.filter((x) => x.kind === "cooperative");
          setRead(coop.length ? { coop, operator: r.operator } : { none: "No cooperative round is listed right now" });
        } else setRead({ none: `No round is listed: ${r.reason}` });
      },
      (e) => live && setRead({ none: `The round list could not be read: ${e instanceof Error ? e.message : String(e)}` }),
    );
    return () => {
      live = false;
    };
  }, []);

  const seam = (
    <div style={{ display: "inline-flex", alignItems: "center", gap: 8, marginBottom: 10 }}>
      <span style={{ fontFamily: "var(--font-mono)", fontSize: 10.5, letterSpacing: "0.06em", textTransform: "uppercase", color: "var(--warn)", background: "color-mix(in srgb, var(--warn) 14%, transparent)", border: "1px solid var(--warn)", borderRadius: 999, padding: "3px 9px" }}>
        activating soon
      </span>
    </div>
  );

  return (
    <div style={style} data-testid="alf-compute">
      <div style={{ fontFamily: "var(--font-mono)", fontSize: 11, letterSpacing: "0.14em", textTransform: "uppercase", color: "var(--tx-3)", marginBottom: 12 }}>Contribute compute</div>
      {read === "reading" && (
        <>
          {seam}
          <p style={{ fontSize: 13.5, lineHeight: 1.55, color: "var(--tx-2)", margin: 0 }}>Reading the signed round list… This screen won't fake a round.</p>
        </>
      )}
      {typeof read === "object" && "coop" in read && (
        <>
          <ul style={{ listStyle: "none", padding: 0, margin: "0 0 12px", display: "flex", flexDirection: "column", gap: 6 }}>
            {read.coop.map((r) => (
              <li key={r.roundId} data-round={r.roundId} style={{ fontSize: 13.5, color: "var(--tx-1)" }}>
                {r.title} <span style={{ color: "var(--tx-3)" }}>· {r.dataClass} · {day(r.opensAt)} to {day(r.closesAt)}</span>
              </li>
            ))}
          </ul>
          <button type="button" className="btn btn-secondary btn-sm" onClick={() => go(TRAIN_TOGETHER_ROUTE)}>
            Contribute compute
          </button>
          <p style={{ fontSize: 12, color: "var(--tx-3)", margin: "10px 0 0" }}>From {read.operator}'s signed round list. You review and approve the round in Train together; nothing starts here.</p>
        </>
      )}
      {typeof read === "object" && "none" in read && (
        <>
          {seam}
          <p style={{ fontSize: 13.5, lineHeight: 1.55, color: "var(--tx-2)", margin: "0 0 10px" }}>
            {read.none}. This screen won't fake a round.
          </p>
          {read.none.startsWith("No cooperative") && (
            <button type="button" className="btn btn-ghost btn-sm" onClick={() => go(TRAIN_TOGETHER_ROUTE)}>
              Open Train together
            </button>
          )}
        </>
      )}
    </div>
  );
}
