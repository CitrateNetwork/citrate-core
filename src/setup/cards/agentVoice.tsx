// =====================================================================
// citrate-core: setup card "agent-voice" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done when you chose a voice for your agent, or chose to keep the default ("chosen or skipped",
// lane table). Data sources (Rule 7): `hermesPersona`, set by Store.chooseHermesPersona and
// persisted; and the member's "Keep the default voice" choice, an L3 slice in device scope
// (citrate-core.v60.l3.agentvoice). The action opens the onboarding PersonaStep, unchanged, in
// the card's modal.
// =====================================================================
import { PersonaStep } from "../../onboarding/Onboarding";
import { store, useStore } from "../../shell/store";
import { createSlice } from "../../shell/slices/createSlice";
import { registerSlice } from "../../shell/slices/registry";
import type { CardProgress, SetupCardDef } from "../types";

export const AGENT_VOICE_SLICE_ID = "l3.agentVoice";

export const agentVoiceSlice = registerSlice({
  id: AGENT_VOICE_SLICE_ID,
  lane: "L3",
  slice: createSlice<{ keptDefault: boolean }>({ keptDefault: false }),
  persist: { scope: "device", keys: ["keptDefault"], storageKey: "citrate-core.v60.l3.agentvoice" },
});

/** The member keeps the default voice: the card is done without a persona. */
export function keepDefaultVoice(): void {
  agentVoiceSlice.set({ keptDefault: true });
}

export const AGENT_VOICE_SOURCE = "hermesPersona, or your choice to keep the default voice (saved on this computer)";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: AGENT_VOICE_SOURCE, pct: null });

function AgentVoiceBody({ onClose }: { onClose: () => void }) {
  const s = useStore();
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      <PersonaStep store={store} s={s} />
      <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
        {s.hermesPersona === null && (
          <button
            className="btn btn-ghost btn-sm"
            onClick={() => {
              keepDefaultVoice();
              onClose();
            }}
          >
            Keep the default voice
          </button>
        )}
        <button className="btn btn-primary btn-sm" onClick={onClose}>
          Done
        </button>
      </div>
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
  progress: ({ s, slices }) => {
    if (!("hermesPersona" in s)) return at("unavailable", "Your voice choice could not be read.");
    const p = s.hermesPersona;
    if (p === null) {
      const kept = (slices[AGENT_VOICE_SLICE_ID] as { keptDefault?: unknown } | undefined)?.keptDefault === true;
      return kept ? at("done", "You kept the default voice.") : at("todo", "Your agent uses the default voice.");
    }
    if (typeof p === "object" && typeof p.id === "string" && p.id.length > 0) return at("done", `Your agent speaks as ${p.name || p.id}.`);
    return at("unavailable", "Your voice choice could not be read.");
  },
  action: { kind: "modal", label: "Choose a voice", body: AgentVoiceBody },
};
