// =====================================================================
// citrate-core: the chat header's agent identity chip (0.6.2; inventory rows A-02 and G-14).
//
// AgentChat renders an `identitySlot` first in its header (L4-WP15) and, until now, nothing passed
// one. This chip fills it: the agent's name and the harness new conversations run on, and a press
// opens Agent › Agents (agent/identity), where the member picks Hermes, goose or Codex. It is the
// entry to the harness picker from the place the member already is.
//
// Data source (Rule 7): the member's agent profile (src/agent/agentProfile.ts, kept on this device)
// for the name and the harness id; core's agent_runtimes_list (passed in as `list`) for the
// harness's label. When the list cannot be read the chip shows the id it has, never a guess.
// =====================================================================
import { useEffect, useRef, useState } from "react";
import { agentProfile } from "./agentProfile";

export const AGENT_IDENTITY_ROUTE = "agent/identity";

export interface AgentIdentityChipProps {
  /** bridge.acp.runtimesList in the app. */
  list: () => Promise<{ id: string; label: string }[]>;
  /** store.go */
  go: (route: string) => void;
}

export function AgentIdentityChip({ list, go }: AgentIdentityChipProps) {
  const profile = agentProfile();
  const [label, setLabel] = useState<string>(profile.harness);
  const listOnce = useRef(list);
  useEffect(() => {
    let live = true;
    listOnce.current().then(
      (rows) => {
        const row = rows.find((r) => r.id === profile.harness);
        if (live && row) setLabel(row.label);
      },
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [profile.harness]);
  const text = `${profile.name} · ${label}`;
  const hint = `${profile.name} answers new chats with ${label}. Choose another agent`;
  return (
    <button
      type="button"
      data-testid="agent-identity-chip"
      data-harness={profile.harness}
      aria-label={hint}
      title={hint}
      onClick={() => go(AGENT_IDENTITY_ROUTE)}
      style={{ fontSize: 11.5, color: "var(--tx-2)", border: "1px solid var(--line-1)", borderRadius: 999, padding: "2px 8px", background: "transparent", font: "inherit", cursor: "pointer", whiteSpace: "nowrap" }}
    >
      {text}
    </button>
  );
}
