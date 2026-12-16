// L0-WP10g (core #1822): when the read-aloud engine has settled with no way to speak, the "Read
// replies aloud" line says why (the reason is the engine's, from core `voice_tts_status` through
// `useAppVoiceOutReason`) instead of claiming the system's voices are used. The persona api is a
// fixture standing in for the Hermes sidecar (Rule 1).
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { PersonaPicker, type PersonaApi } from "./PersonaPicker";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NO_SERVICE = "speech-dispatcher (spd-say) is not installed";

function api(): PersonaApi {
  return { personas: vi.fn(async () => []), workflows: vi.fn(async () => []), personaCheck: vi.fn() };
}

async function mount(readAloudUnavailable: string | null | undefined) {
  const host = document.createElement("div");
  const root = createRoot(host);
  await act(async () => {
    root.render(
      <PersonaPicker
        api={api()}
        chosen={null}
        custom={[]}
        onChoose={vi.fn()}
        onAddCustom={vi.fn()}
        onRemoveCustom={vi.fn()}
        readAloud
        onReadAloud={vi.fn()}
        speechVoices={[]}
        readAloudUnavailable={readAloudUnavailable}
      />,
    );
  });
  return { host, root };
}

const reasonLine = (host: HTMLElement) => host.querySelector('[data-testid="persona-read-aloud-unavailable"]');

describe("L0-WP10g Read replies aloud says why it cannot speak", () => {
  it("shows the engine's reason beside the switch, and does not claim the system's voices", async () => {
    const { host, root } = await mount(NO_SERVICE);
    expect(reasonLine(host)?.textContent).toBe(`Replies cannot be read aloud on this device: ${NO_SERVICE}.`);
    expect(host.textContent).not.toContain("Uses this system's speech voices");
    // The switch stays, so the setting is kept for when a speech service is installed.
    expect(host.querySelector('[data-testid="persona-read-aloud"]')).not.toBeNull();
    act(() => root.unmount());
  });

  it("keeps the usual line when an engine works or is not settled yet", async () => {
    for (const r of [null, undefined]) {
      const { host, root } = await mount(r);
      expect(reasonLine(host)).toBeNull();
      expect(host.textContent).toContain("Uses this system's speech voices, on this device. Off by default.");
      act(() => root.unmount());
    }
  });
});
