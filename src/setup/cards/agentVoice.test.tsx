// L3-WP05 card "agent-voice": done when a persona is chosen (hermesPersona, persisted by
// Store.chooseHermesPersona). The action opens the existing PersonaStep, unchanged, in the card's
// modal.
import { describe, expect, it } from "vitest";
import { freshState, type AppState } from "../../shell/state";
import { agentVoiceCard } from "./agentVoice";

const ctx = (patch: Partial<AppState>) => ({ s: { ...freshState("p1"), ...patch } as AppState, slices: {}, now: 1_000 });
const persona = { id: "calm", name: "Calm" } as unknown as NonNullable<AppState["hermesPersona"]>;

describe("agent-voice card", () => {
  it("todo_when_source_empty", () => {
    const p = agentVoiceCard.progress(ctx({ hermesPersona: null }));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/default voice/);
    expect(p.source).toMatch(/hermesPersona/);
  });

  it("done_only_from_source", () => {
    expect(agentVoiceCard.progress(ctx({ hermesPersona: persona })).status).toBe("done");
  });

  it("unavailable_when_source_errors", () => {
    expect(agentVoiceCard.progress(ctx({ hermesPersona: "broken" as unknown as AppState["hermesPersona"] })).status).toBe("unavailable");
  });

  it("revert_check_source_removed_reads_unavailable", () => {
    const s = { ...freshState("p1") } as Partial<AppState>;
    delete s.hermesPersona;
    expect(agentVoiceCard.progress({ s: s as AppState, slices: {}, now: 1 }).status).toBe("unavailable");
  });

  it("opens_the_persona_step_in_a_modal", () => {
    expect(agentVoiceCard.action.kind).toBe("modal");
  });
});
