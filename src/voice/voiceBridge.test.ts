// L5-WP11b/WP12: the voice members of `bridge.media`. The tauri impl invokes the three registered L5
// commands with the argument names Rust reads; the web preview refuses honestly (Rule 1).
import { describe, it, expect, vi, beforeEach } from "vitest";

const calls: Array<{ cmd: string; args: unknown }> = [];
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    return { ok: cmd };
  }),
}));

import { tauriMedia } from "../bridge/tauri/l5";
import { simMedia } from "../bridge/sim/l5";
import type { SimHost } from "../bridge/sim/index";
import { Unavailable } from "../bridge/types";
import type { VoiceSettings } from "../bridge/lanes/l5";

const settings: VoiceSettings = { pushToTalk: true, sttEngine: "local", language: "en", systemVoice: null };

describe("bridge.media voice members", () => {
  beforeEach(() => {
    calls.length = 0;
  });

  it("invoke the registered L5 voice commands", async () => {
    await tauriMedia.voiceStatus();
    await tauriMedia.voiceSettingsSet(settings);
    await tauriMedia.voiceModelDownload();
    await tauriMedia.ttsStatus();
    await tauriMedia.speak("hello", "Daniel");
    await tauriMedia.stopSpeaking();
    expect(calls.map((c) => c.cmd)).toEqual(["voice_status", "voice_settings_set", "voice_model_download", "voice_tts_status", "voice_speak", "voice_stop"]);
    expect(calls[1].args).toEqual({ settings });
    expect(calls[4].args).toEqual({ text: "hello", personaVoice: "Daniel" });
  });

  it("refuse in the web preview instead of inventing a state", async () => {
    const sim = simMedia({} as SimHost);
    for (const run of [() => sim.voiceStatus(), () => sim.voiceSettingsSet(settings), () => sim.voiceModelDownload(), () => sim.ttsStatus(), () => sim.speak("x", null), () => sim.stopSpeaking()]) {
      await expect(run()).rejects.toBeInstanceOf(Unavailable);
    }
  });
});
