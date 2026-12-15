// L5-WP12b: the voice list a settings screen shows is the list of the engine that will speak, and
// it is read again when that engine settles. The media object is a fixture standing in for core's
// commands (Rule 1).
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { useVoices } from "./useAppVoices";
import { voiceOut } from "./voiceOut";
import type { SpeechEngine } from "../agent/speech";
import type { TtsStatus } from "../bridge/lanes/l5";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ready: TtsStatus = { backend: { kind: "macSay", program: "/usr/bin/say" }, voices: [{ name: "Samantha", lang: "en_US" }], defaultVoice: null, speaking: false, maxSpokenChars: 4000 };
const webview: SpeechEngine = { supported: true, voices: () => [{ name: "Web Voice", voiceURI: "web", lang: "en-US", default: true }], speak: () => undefined, cancel: () => undefined };

function Names({ engine, active }: { engine: () => ReturnType<typeof voiceOut>; active: boolean }) {
  return <p>{useVoices(engine, active).map((v) => v.name).join(",") || "none"}</p>;
}

describe("L5-WP12b useVoices", () => {
  it("lists nothing and makes no engine while the screen is not showing voices", async () => {
    const make = vi.fn();
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => root.render(<Names engine={make} active={false} />));
    expect(el.textContent).toBe("none");
    expect(make).not.toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("shows the webview's voices first, then the system voices once core answered", async () => {
    let release: () => void = () => undefined;
    const gate = new Promise<void>((r) => (release = r));
    const media = { ttsStatus: async () => (await gate, ready), speak: async () => ({ voice: null }), stopSpeaking: async () => undefined };
    const out = voiceOut(media, webview);
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => root.render(<Names engine={() => out} active />));
    expect(el.textContent).toBe("Web Voice");
    await act(async () => {
      release();
      await out.settled;
    });
    expect(el.textContent).toBe("Samantha");
    act(() => root.unmount());
  });
});
