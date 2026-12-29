// =====================================================================
// citrate-core: the chat header's agent identity chip (0.6.2; inventory rows A-02 and G-14).
//
// AgentChat renders an `identitySlot` first in its header (L4-WP15) and, until now, nothing passed
// one. This chip fills it: the agent's name and the harness that answers new conversations, and a
// press opens Agent › Agents (agent/identity), where the member picks Hermes, goose or Codex. It is
// the entry to the harness picker from the place the member already is.
//
// The chip names the agent that actually answers, not only the stored choice: when chat falls back
// to Hermes (ACP chat off, not the desktop app, core's list unreadable, or the chosen agent not
// runnable) it names Hermes and says the chosen agent answers once it is ready
// (answeringHarness, the same verdict as chat's own provider choice).
//
// Data source (Rule 7): the member's agent profile (src/agent/agentProfile.ts, kept on this device)
// for the name and the chosen harness; core's agent_runtimes_list (passed in as `list`) for which
// harness is runnable and its label; the ACP_CHAT flag and the app mode, passed in. When the list
// cannot be read the chip shows the id it has, never a guess.
// =====================================================================
import { useEffect, useRef, useState } from "react";
import { OrchardPicture } from "../components/OrchardPicture";
import { flag } from "../shell/flags";
import { pictureKey } from "../shell/orchardPreferences";
import { agentProfile } from "./agentProfile";
import { answeringHarness, type HarnessAvailabilityRow } from "./harnessAvailability";

export const AGENT_IDENTITY_ROUTE = "agent/identity";

export interface AgentIdentityChipProps {
  viewer?: string | null;
  /** bridge.acp.runtimesList in the app. */
  list: () => Promise<HarnessAvailabilityRow[]>;
  /** The ACP_CHAT build flag (src/shell/flags.ts), read by the caller. */
  acpChat: boolean;
  /** Only the desktop app has an ACP host (BRIDGE_MODE === "tauri"). */
  desktop: boolean;
  /** store.go */
  go: (route: string) => void;
}

export function AgentIdentityChip({ list, go, acpChat, desktop, viewer }: AgentIdentityChipProps) {
  const profile = agentProfile();
  const [rows, setRows] = useState<HarnessAvailabilityRow[] | null>(null);
  const listOnce = useRef(list);
  useEffect(() => {
    let live = true;
    listOnce.current().then(
      (read) => {
        if (live) setRows(read);
      },
      () => {
        if (live) setRows(null);
      },
    );
    return () => {
      live = false;
    };
  }, [profile.harness]);
  const labelOf = (id: string) => rows?.find((r) => r.id === id)?.label ?? id;
  const answers = answeringHarness({ acpChat, desktop, chosen: profile.harness, rows });
  const label = labelOf(answers);
  const text = `${profile.name} · ${label}`;
  const hint =
    answers === profile.harness
      ? `${profile.name} answers new chats with ${label}. Choose another agent`
      : `${profile.name} answers new chats with ${label} until ${labelOf(profile.harness)} is ready. Choose another agent`;
  return (
    <button
      type="button"
      data-testid="agent-identity-chip"
      data-harness={answers}
      data-chosen={profile.harness}
      aria-label={hint}
      title={hint}
      onClick={() => go(AGENT_IDENTITY_ROUTE)}
      style={{ fontSize: 11.5, color: "var(--tx-2)", border: "1px solid var(--line-1)", borderRadius: 999, padding: "2px 8px", background: "transparent", font: "inherit", cursor: "pointer", whiteSpace: "nowrap" }}
    >
      <OrchardPicture scope={pictureKey(viewer, ["agent", answers])} size={18}>
        {flag("ORCHARD_UI") && <img src="/orchard/fruit/lemon.svg" alt="" width={18} height={18} />}
      </OrchardPicture>
      {text}
    </button>
  );
}
