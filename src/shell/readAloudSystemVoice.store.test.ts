// L0-WP10f (for L5-WP12b): "Read replies aloud" speaks through the system voices when core
// reports a speech service. `bridge.media`'s three speech members are replaced by fixtures here
// (Rule 1: stand-ins for core's commands, never evidence of a working voice).
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { store } from "./store";
import { bridge } from "../bridge";
import { freshState } from "./state";
import type { ChatProvider } from "../agent/harness";
import { appVoiceOut } from "../voice/voiceOut";

const provider: ChatProvider = {
  kind: "sidecar",
  label: "test",
  send: async ({ callbacks }) => {
    callbacks.onStatus("streaming");
    callbacks.onToken("**Hello** from Hermes");
    callbacks.onStatus("done");
    return { role: "assistant", content: "**Hello** from Hermes" };
  },
};

beforeEach(() => {
  store.setState({ ...freshState("p1"), chatMsgs: [], chatStatus: "ready" });
  store.speech = null;
});
afterEach(() => vi.restoreAllMocks());

describe("read replies aloud: the system voices", () => {
  it("with no engine set, the store reads aloud through core's speech service", async () => {
    vi.spyOn(bridge.media, "ttsStatus").mockResolvedValue({
      backend: { kind: "macSay", program: "/usr/bin/say" },
      voices: [{ name: "Samantha", lang: "en_US" }],
      defaultVoice: null,
      speaking: false,
      maxSpokenChars: 4000,
    });
    const speak = vi.spyOn(bridge.media, "speak").mockResolvedValue({ voice: null });
    vi.spyOn(bridge.media, "stopSpeaking").mockResolvedValue(undefined);
    store.setHermesReadAloud(true);
    store.provider = provider;
    await store.sendChat("hello");
    expect(store.speech).toBe(appVoiceOut());
    await appVoiceOut().settled;
    expect(speak).toHaveBeenCalledTimes(1);
    expect(speak).toHaveBeenCalledWith("Hello from Hermes", null);
  });
});
