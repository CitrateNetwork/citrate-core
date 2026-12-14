// =====================================================================
// citrate-core: the HIC pill in the shell header (L3-WP11 part c, lanes/L3 WP11, design board 02)
//
// On the Agent place the header shows the control level a new agent session runs at ("HIC-2";
// "HIC-X" when core holds it quarantined). One click opens the control in Settings, Agent,
// Switches, where a change is made and recorded by the HIC engine (L2). Nothing here decides or
// changes a level. An unreadable level shows no pill: no level is invented (Rule 1).
// Data source (Rule 7): bridge.hic.levelGet(null), core's hic_level_get over
// <app data>/agent/hic-levels.json (L2-WP04).
// =====================================================================
import { useEffect, useState } from "react";
import type { HicLevel, HicLevelView } from "../agent/hic";
import { locate } from "./places";

/** Where the control lives: Settings, Agent, Switches. */
export const HIC_CONTROL_ROUTE = "settings/agent";

export interface HicPillProps {
  /** The current route; the pill shows only on the Agent place. */
  route: string;
  /** Reads the level a new session runs at (bridge.hic.levelGet(null)). */
  read: () => Promise<HicLevelView>;
  go: (route: string) => void;
}

export function HicPill({ route, read, go }: HicPillProps) {
  const onAgent = locate(route).place === "agent";
  const [level, setLevel] = useState<HicLevel | null>(null);
  useEffect(() => {
    if (!onAgent) return;
    let alive = true;
    read().then(
      (v) => alive && setLevel(v.level),
      () => alive && setLevel(null),
    );
    return () => {
      alive = false;
    };
  }, [onAgent, read]);
  if (!onAgent || level === null) return null;
  const label = `HIC-${level}`;
  return (
    <button
      type="button"
      data-testid="hic-pill"
      aria-label={`Control level ${label}. Change it in Agent settings`}
      onClick={() => go(HIC_CONTROL_ROUTE)}
      style={{ padding: "2px 10px", borderRadius: 999, border: "1px solid var(--line-1)", background: "transparent", color: "inherit", font: "inherit", fontSize: 12, cursor: "pointer" }}
    >
      {label}
    </button>
  );
}
