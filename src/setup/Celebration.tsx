// =====================================================================
// citrate-core: the once-per-card celebration (L3-WP04b, design board 03)
//
// The first time a card's data source says done, the card stamps once with a short teaching
// line (its `why`). The record is setupSlice.celebrated (device scope), so a relaunch never
// celebrates the same card again. The stamp uses the shared motion classes (cc-fade-up 420 ms
// enter, cc-stamp 700 ms spring); under prefers-reduced-motion it appears with no animation.
// The words are announced through a polite live region that the caller keeps mounted.
// =====================================================================
import { useEffect, useState } from "react";
import { setupActions } from "./setupSlice";
import type { SetupEntry } from "./view";

export function prefersReducedMotion(): boolean {
  try {
    return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

/** The announcement for a finished card. */
export const celebrationLine = (e: SetupEntry): string => `"${e.def.title}" is done. ${e.def.why}`;

/**
 * Cards this mount celebrated: each done card is taken once (persisted), then kept here until
 * the member closes its stamp or the component unmounts.
 */
export function useCelebrations(entries: SetupEntry[]): { fresh: SetupEntry[]; close: (id: string) => void } {
  const [ids, setIds] = useState<string[]>([]);
  const doneIds = entries.filter((e) => e.p.status === "done").map((e) => e.def.id);
  const key = doneIds.join(",");
  useEffect(() => {
    const took = doneIds.filter((id) => setupActions.takeCelebration(id, "done"));
    if (took.length > 0) setIds((prev) => [...prev, ...took]);
    // doneIds is derived from key.
  }, [key]);
  const close = (id: string) => setIds((prev) => prev.filter((x) => x !== id));
  return { fresh: entries.filter((e) => ids.includes(e.def.id)), close };
}

export function Celebration({ entry, onClose }: { entry: SetupEntry; onClose: () => void }) {
  const still = prefersReducedMotion();
  return (
    <div data-setup-stamp={entry.def.id} data-motion={still ? "none" : "stamp"} className={still ? undefined : "cc-fade-up"} style={{ display: "flex", alignItems: "center", gap: 10, padding: "10px 16px", borderBottom: "1px solid var(--line-1)" }}>
      <span className={still ? undefined : "cc-stamp"} aria-hidden="true" style={{ display: "inline-flex", alignItems: "center", justifyContent: "center", width: 26, height: 26, borderRadius: "50%", border: "1.5px solid var(--ok)", color: "var(--ok)", fontSize: 13, flexShrink: 0 }}>
        ✓
      </span>
      <span style={{ flex: 1, minWidth: 0 }}>
        <span style={{ display: "block", fontSize: 12.5 }}>{entry.def.title}</span>
        <span style={{ display: "block", fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.5 }}>{entry.def.why}</span>
      </span>
      <button className="btn btn-ghost btn-sm" onClick={onClose} aria-label={`OK, close: ${entry.def.title} is done`}>
        OK
      </button>
    </div>
  );
}
