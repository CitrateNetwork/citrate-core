// L5-WP12c (core #1822): a settings screen can say why replies cannot be read aloud. The reason
// is the engine's own (`appVoiceOut().unavailableReason()`, from core's `voice_tts_status`), shown
// only once the engine has settled with no way to speak. The media objects are fixtures standing in
// for core's commands (Rule 1).
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { useVoiceOutReason } from "./useAppVoices";
import { voiceOut } from "./voiceOut";
import type { SpeechEngine } from "../agent/speech";
import type { TtsStatus } from "../bridge/lanes/l5";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NO_SERVICE = "speech-dispatcher (spd-say) is not installed";
const none: TtsStatus = { backend: { kind: "unavailable", reason: NO_SERVICE }, voices: [], defaultVoice: null, speaking: false, maxSpokenChars: 4000 };
const ready: TtsStatus = { backend: { kind: "macSay", program: "/usr/bin/say" }, voices: [{ name: "Samantha", lang: "en_US" }], defaultVoice: null, speaking: false, maxSpokenChars: 4000 };
const noWebview: SpeechEngine = { supported: false, voices: () => [], speak: () => undefined, cancel: () => undefined };
const webview: SpeechEngine = { supported: true, voices: () => [{ name: "Web Voice", voiceURI: "web", lang: "en-US", default: true }], speak: () => undefined, cancel: () => undefined };

function media(status: TtsStatus, gate?: Promise<void>) {
  return {
    ttsStatus: async () => {
      if (gate) await gate;
      return status;
    },
    speak: async () => ({ voice: null }),
    stopSpeaking: async () => undefined,
  };
}

function Reason({ engine, active }: { engine: () => ReturnType<typeof voiceOut>; active: boolean }) {
  return <p>{useVoiceOutReason(engine, active) ?? "none"}</p>;
}

async function mount(engine: () => ReturnType<typeof voiceOut>, active = true) {
  const el = document.createElement("div");
  const root = createRoot(el);
  await act(async () => root.render(<Reason engine={engine} active={active} />));
  return { el, root };
}

describe("L5-WP12c useVoiceOutReason", () => {
  it("says why, once settled, when neither the system nor the webview can speak", async () => {
    let release: () => void = () => undefined;
    const gate = new Promise<void>((r) => (release = r));
    const out = voiceOut(media(none, gate), noWebview);
    const { el, root } = await mount(() => out);
    // Unsettled: nothing is claimed yet.
    expect(el.textContent).toBe("none");
    await act(async () => {
      release();
      await out.settled;
    });
    expect(el.textContent).toBe(NO_SERVICE);
    act(() => root.unmount());
  });

  it("shows no reason when the system voices work", async () => {
    const out = voiceOut(media(ready), noWebview);
    const { el, root } = await mount(() => out);
    await act(async () => {
      await out.settled;
    });
    expect(el.textContent).toBe("none");
    act(() => root.unmount());
  });

  it("shows no reason when only the webview can speak", async () => {
    const out = voiceOut(media(none), webview);
    const { el, root } = await mount(() => out);
    await act(async () => {
      await out.settled;
    });
    expect(el.textContent).toBe("none");
    act(() => root.unmount());
  });

  it("reads nothing from core while the screen is not showing it", async () => {
    const make = vi.fn();
    const { el, root } = await mount(make, false);
    expect(el.textContent).toBe("none");
    expect(make).not.toHaveBeenCalled();
    act(() => root.unmount());
  });
});
