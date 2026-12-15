// L5-WP12b: the one engine the app reads replies aloud with. It answers at once (the store and
// Settings are synchronous) and settles on the system voices when core reports a speech service,
// else on the webview's. The media object is a fixture standing in for core's three commands
// (Rule 1: never evidence of a working voice).
import { describe, it, expect, vi } from "vitest";
import { voiceOut } from "./voiceOut";
import { speakReply, type SpeechEngine, type SpeechVoice } from "../agent/speech";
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
  let release: () => void = () => undefined;
  const gate = new Promise<void>((r) => (release = r));
  return {
    release,
    ttsStatus: vi.fn(async () => {
      await gate;
      if (status instanceof Error) throw status;
      return status;
    }),
    speak: vi.fn(async () => ({ voice: null })),
    stopSpeaking: vi.fn(async () => undefined),
  };
}

const WEB_VOICE: SpeechVoice = { name: "Web Voice", voiceURI: "web", lang: "en-US", default: true };
function webview(supported = true) {
  const said: [string, SpeechVoice | null][] = [];
  const engine: SpeechEngine = { supported, voices: () => (supported ? [WEB_VOICE] : []), speak: (t, v) => void said.push([t, v]), cancel: vi.fn() };
  return { engine, said };
}

describe("L5-WP12b voiceOut", () => {
  it("settles on the system voices when core reports a speech service", async () => {
    const m = media(ready);
    const w = webview();
    const out = voiceOut(m, w.engine);
    m.release();
    await out.settled;
    expect(out.supported).toBe(true);
    expect(out.voices().map((v) => v.name)).toEqual(["Samantha", "Daniel"]);
    expect(speakReply(out, "**Hello** there", "samantha")).toEqual({ spoken: true, voice: "Samantha" });
    expect(m.speak).toHaveBeenCalledWith("Hello there", "Samantha");
    expect(w.said).toEqual([]);
  });

  it("a reply asked for before core answered waits, then is spoken once, by the system voices", async () => {
    const m = media(ready);
    const w = webview();
    const out = voiceOut(m, w.engine);
    expect(speakReply(out, "first", null).spoken).toBe(true);
    expect(speakReply(out, "second", null).spoken).toBe(true);
    expect(m.speak).not.toHaveBeenCalled();
    expect(w.said).toEqual([]);
    m.release();
    await out.settled;
    // Only the latest reply is read: the earlier one was stopped by the next.
    expect(m.speak).toHaveBeenCalledTimes(1);
    expect(m.speak).toHaveBeenCalledWith("second", null);
    expect(w.said).toEqual([]);
  });

  it("a reply stopped before core answered is never spoken", async () => {
    const m = media(ready);
    const w = webview();
    const out = voiceOut(m, w.engine);
    speakReply(out, "hello", null);
    out.cancel();
    m.release();
    await out.settled;
    expect(m.speak).not.toHaveBeenCalled();
    expect(w.said).toEqual([]);
  });

  it("falls back to the webview's engine when there is no system speech service", async () => {
    const m = media({ ...ready, backend: { kind: "unavailable", reason: "no speech service is installed" }, voices: [] });
    const w = webview();
    const out = voiceOut(m, w.engine);
    speakReply(out, "early", null);
    m.release();
    await out.settled;
    expect(out.voices()).toEqual([WEB_VOICE]);
    speakReply(out, "later", "web");
    expect(w.said).toEqual([
      ["early", null],
      ["later", WEB_VOICE],
    ]);
    expect(m.speak).not.toHaveBeenCalled();
  });

  it("falls back to the webview's engine when the status cannot be read (web preview)", async () => {
    const m = media(new Error("the system voices need the desktop app"));
    const w = webview();
    const out = voiceOut(m, w.engine);
    m.release();
    await out.settled;
    expect(out.supported).toBe(true);
    speakReply(out, "hi", null);
    expect(w.said).toEqual([["hi", null]]);
  });

  it("a webview with no speech engine still holds an early reply for the system voices (Linux)", async () => {
    const m = media(ready);
    const out = voiceOut(m, webview(false).engine);
    // Not settled yet: the reply is taken, since the system voices may be there.
    expect(out.supported).toBe(true);
    expect(speakReply(out, "hello", null).spoken).toBe(true);
    m.release();
    await out.settled;
    expect(m.speak).toHaveBeenCalledWith("hello", null);
  });

  it("an early reply is dropped, not spoken, when it settles on no engine at all", async () => {
    const m = media(new Error("no service"));
    const w = webview(false);
    const out = voiceOut(m, w.engine);
    speakReply(out, "hello", null);
    m.release();
    await out.settled;
    expect(out.supported).toBe(false);
    expect(m.speak).not.toHaveBeenCalled();
    expect(w.said).toEqual([]);
  });

  it("with neither engine nothing is spoken and the reason is kept", async () => {
    const m = media(new Error("no service"));
    const out = voiceOut(m, webview(false).engine);
    m.release();
    await out.settled;
    expect(out.supported).toBe(false);
    expect(out.unavailableReason()).toBe("no service");
    expect(speakReply(out, "hi", null)).toEqual({ spoken: false, voice: null, reason: "this system has no speech engine" });
    expect(m.speak).not.toHaveBeenCalled();
  });

  it("stopping reaches the engine in use", async () => {
    const m = media(ready);
    const w = webview();
    const out = voiceOut(m, w.engine);
    m.release();
    await out.settled;
    out.cancel();
    expect(m.stopSpeaking).toHaveBeenCalledTimes(1);
  });

  it("calls a listener once when the engine settles (so a voice list on screen can be read again)", async () => {
    const m = media(ready);
    const out = voiceOut(m, webview().engine);
    const heard = vi.fn();
    out.onSettled(heard);
    m.release();
    await out.settled;
    expect(heard).toHaveBeenCalledTimes(1);
    const late = vi.fn();
    out.onSettled(late);
    expect(late).toHaveBeenCalledTimes(1);
  });
});
