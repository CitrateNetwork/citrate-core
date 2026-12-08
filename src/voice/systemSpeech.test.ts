// L5-WP12: the system-voice engine over bridge.media. The media object here is a test fixture
// standing in for core's three commands (Rule 1: never evidence of a working voice).
import { describe, it, expect, vi } from "vitest";
import { systemSpeech, chooseSpeech, toSpeechVoices } from "./systemSpeech";
import { speakReply, MAX_SPOKEN_CHARS, type SpeechEngine } from "../agent/speech";
import type { TtsStatus } from "../bridge/lanes/l5";

const ready: TtsStatus = {
  backend: { kind: "macSay", program: "/usr/bin/say" },
  voices: [
    { name: "Samantha", lang: "en_US" },
    { name: "Daniel", lang: "en_GB" },
  ],
  defaultVoice: "Daniel",
  speaking: false,
  maxSpokenChars: 4000,
};

function media(status: TtsStatus | Error) {
  return {
    ttsStatus: vi.fn(async () => {
      if (status instanceof Error) throw status;
      return status;
    }),
    speak: vi.fn(async () => ({ voice: null })),
    stopSpeaking: vi.fn(async () => undefined),
  };
}

const webview = (supported: boolean): SpeechEngine => ({ supported, voices: () => [], speak: vi.fn(), cancel: vi.fn() });

describe("systemSpeech", () => {
  it("lists the service's voices with the member's default marked", () => {
    expect(toSpeechVoices(ready)).toEqual([
      { name: "Samantha", voiceURI: "Samantha", lang: "en_US", default: false },
      { name: "Daniel", voiceURI: "Daniel", lang: "en_GB", default: true },
    ]);
  });

  it("speaks a reply with the persona's voice through core, stopping first", async () => {
    const m = media(ready);
    const engine = await systemSpeech(m);
    expect(engine.supported).toBe(true);
    const r = speakReply(engine, "**Hello** `there`", "samantha");
    expect(r).toEqual({ spoken: true, voice: "Samantha" });
    expect(m.stopSpeaking).toHaveBeenCalledTimes(1);
    expect(m.speak).toHaveBeenCalledWith("Hello there", "Samantha");
    expect(MAX_SPOKEN_CHARS).toBe(ready.maxSpokenChars);
  });

  it("falls back to the system default when the persona's voice is not installed", async () => {
    const m = media(ready);
    const r = speakReply(await systemSpeech(m), "hi", "Hermes Deep");
    expect(r).toEqual({ spoken: true, voice: null });
    expect(m.speak).toHaveBeenCalledWith("hi", null);
  });

  it("is unavailable, with the service's reason, when there is no speech service", async () => {
    const engine = await systemSpeech(media({ ...ready, backend: { kind: "unavailable", reason: "no speech service is installed (install speech-dispatcher to hear replies)" }, voices: [] }));
    expect(engine.supported).toBe(false);
    expect(engine.unavailableReason).toContain("speech-dispatcher");
    expect(speakReply(engine, "hi", null)).toEqual({ spoken: false, voice: null, reason: "this system has no speech engine" });
  });

  it("is unavailable when the status cannot be read (web preview)", async () => {
    const engine = await systemSpeech(media(new Error("the system voices need the desktop app")));
    expect(engine.supported).toBe(false);
    expect(engine.unavailableReason).toBe("the system voices need the desktop app");
  });

  it("chooses the system voices, else the webview's, else none with the reason", async () => {
    const sys = await systemSpeech(media(ready));
    expect(chooseSpeech(sys, webview(true))).toBe(sys);
    const none = await systemSpeech(media(new Error("no service")));
    const wv = webview(true);
    expect(chooseSpeech(none, wv).supported).toBe(true);
    const neither = chooseSpeech(none, webview(false));
    expect(neither.supported).toBe(false);
    expect(neither.unavailableReason).toBe("no service");
  });
});
