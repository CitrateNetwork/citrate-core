// =====================================================================
// citrate-core: the HIC control in the agent chat header (L4-WP15 hicSlot; L2 owns it).
//
// Shows the control level a new agent session runs at and what it means; one click opens
// Settings, Agent, Switches, where the member changes it (L2-WP04 prepare and confirm). Nothing
// here decides or changes a level. A level core could not read is said so; none is invented
// (Rule 1). AgentChat shows this in place of the composer's authority badge.
// Data source (Rule 7): bridge.hic.levelGet(null), core's hic_level_get over
// <app data>/agent/hic-levels.json (L2-WP04).
// 0.6.3 (AI-3): the control also hosts the runtime profile first-use sign-off
// (RuntimeProfileSignoffHost), so the screen exists wherever an agent session can start.
// =====================================================================
import { useEffect, useState } from "react";
import type { HicLevel, HicLevelView } from "./hic";
import { RuntimeProfileSignoffHost } from "./hicRuntimeProfileSignoff";

/** Where the level is changed: Settings, Agent, Switches. */
export const HIC_CHAT_CONTROL_ROUTE = "settings/agent";

/** What each level means for the member, in a few words. HIC-3 runs only sandboxed work in the
 *  session worktree without asking; a session without both runs at HIC-1. */
const MEANS: Record<HicLevel, string> = {
  "0": "Observe only",
  "1": "Every action asks you",
  "2": "Acts inside your envelope",
  "3": "Sandboxed work runs, the rest asks",
  X: "Stopped",
};

export interface HicChatControlProps {
  /** Reads the level a new session runs at (bridge.hic.levelGet(null)); keep it stable. */
  read: () => Promise<HicLevelView>;
  go: (route: string) => void;
}

export function HicChatControl({ read, go }: HicChatControlProps) {
  const [v, setV] = useState<HicLevelView | "unreadable" | null>(null);
  useEffect(() => {
    let alive = true;
    read().then(
      (x) => alive && setV(x),
      () => alive && setV("unreadable"),
    );
    return () => {
      alive = false;
    };
  }, [read]);
  // The sign-off host keeps one place in the tree, so it never unmounts while the level loads.
  if (v === null)
    return (
      <>
        <RuntimeProfileSignoffHost />
        {null}
      </>
    );
  const level = v === "unreadable" ? null : v.level;
  const label = level === null ? "Control level could not be read" : `HIC-${level} · ${MEANS[level]}`;
  return (
    <>
      <RuntimeProfileSignoffHost />
      <button
      type="button"
      data-testid="hic-chat-control"
      data-level={level ?? ""}
      aria-label={`${label}. Change it in Agent settings`}
      title={`${label}. Change it in Agent settings`}
      onClick={() => go(HIC_CHAT_CONTROL_ROUTE)}
      style={{ fontSize: 11.5, color: "var(--tx-2)", border: "1px solid var(--line-1)", borderRadius: 999, padding: "2px 8px", background: "transparent", font: "inherit", cursor: "pointer", whiteSpace: "nowrap", maxWidth: "50%", overflow: "hidden", textOverflow: "ellipsis" }}
    >
      {label}
    </button>
    </>
  );
}
