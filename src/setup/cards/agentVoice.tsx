// =====================================================================
// citrate-core: setup card "agent-voice" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done when you chose a voice for your agent. Data source (Rule 7): `hermesPersona`, set by
// Store.chooseHermesPersona and persisted. The action opens the onboarding PersonaStep,
// unchanged, in the card's modal.
// =====================================================================
import { PersonaStep } from "../../onboarding/Onboarding";
import { store, useStore } from "../../shell/store";
import type { CardProgress, SetupCardDef } from "../types";

export const AGENT_VOICE_SOURCE = "hermesPersona (your saved choice on this computer)";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: AGENT_VOICE_SOURCE, pct: null });

function AgentVoiceBody({ onClose }: { onClose: () => void }) {
  const s = useStore();
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      <PersonaStep store={store} s={s} />
      <button className="btn btn-primary btn-sm" style={{ alignSelf: "flex-end" }} onClick={onClose}>
        Done
      </button>
    </div>
  );
}

export const agentVoiceCard: SetupCardDef = {
  id: "agent-voice",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Agent",
  title: "Choose your agent's voice",
  why: "Your agent answers in the tone you like.",
  teach: { changes: "Saves your choice on this computer. You can change it any time in Settings." },
  order: 40,
  agentOfferable: true,
  progress: ({ s }) => {
    if (!("hermesPersona" in s)) return at("unavailable", "Your voice choice could not be read.");
    const p = s.hermesPersona;
    if (p === null) return at("todo", "Your agent uses the default voice.");
    if (typeof p === "object" && typeof p.id === "string" && p.id.length > 0) return at("done", `Your agent speaks as ${p.name || p.id}.`);
    return at("unavailable", "Your voice choice could not be read.");
  },
  action: { kind: "modal", label: "Choose a voice", body: AgentVoiceBody },
};
