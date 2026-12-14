// =====================================================================
// citrate-core 0.6.0 (L8-WP16d): the training line under Agent > Learn > Training opt-in.
// It replaces the fixed "Group rounds not live yet. Nothing recorded here is sent anywhere." with
// the same words only while no round is listed, from a named source.
// Data source (Rule 7): bridge.trainTogether.rounds() (fl_together_rounds, the coordinator's signed
// round list verified in core). A failed read is unknown with its reason, never "not live" and
// never a count. L5 mounts it in HermesLearn.tsx (seam; that file is L5's).
// =====================================================================
import { useEffect, useState } from "react";
import type { TogetherRounds } from "../bridge/lanes/l8";
import { ROUNDS_NOT_LIVE } from "./networkState";
/** Groups › Train together. */
const TRAIN_TOGETHER_ROUTE = "groups/train";

type Read = "reading" | { listed: number } | { none: string } | { failed: string };

export function TrainingOptInStatus({ rounds, go }: { rounds: () => Promise<TogetherRounds>; go: (route: string) => void }) {
  const [read, setRead] = useState<Read>("reading");
  useEffect(() => {
    rounds().then(
      (r) => {
        if (r.state === "listed" && r.rounds.length > 0) setRead({ listed: r.rounds.length });
        else setRead({ none: r.state === "listed" ? "the coordinator lists no round right now" : r.reason });
      },
      (e) => setRead({ failed: e instanceof Error ? e.message : String(e) }),
    );
  }, []);

  const dot = (c: string) => <span style={{ width: 6, height: 6, borderRadius: 999, background: c, flexShrink: 0 }} />;
  return (
    <span style={{ display: "flex", alignItems: "center", gap: 8 }}>
      {dot(typeof read === "object" && "listed" in read ? "var(--ok)" : "var(--tx-3)")}
      <span style={{ fontSize: 12, color: "var(--tx-2)" }} data-testid="training-optin-status" data-source="fl_together_rounds">
        {read === "reading" && "Reading the round list…"}
        {typeof read === "object" && "listed" in read && `${read.listed} ${read.listed === 1 ? "round" : "rounds"} listed in Train together. What you record here stays on this computer unless you join a round there.`}
        {typeof read === "object" && "none" in read && `${ROUNDS_NOT_LIVE} (${read.none}). Nothing recorded here is sent anywhere.`}
        {typeof read === "object" && "failed" in read && `Round list unknown: ${read.failed}`}
      </span>
      {typeof read === "object" && "listed" in read && (
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => go(TRAIN_TOGETHER_ROUTE)}>
          Open Train together
        </button>
      )}
    </span>
  );
}
