// =====================================================================
// citrate-core: L5-WP12b, the one engine the app reads replies aloud with (F-16; lead decision Q4,
// 2026-11-30: system voices).
//
// The store's read-aloud and the persona voice list in Settings are synchronous, while finding
// the system speech service is a read of core. `voiceOut` answers at once and settles when that
// read does: on the system voices (`systemSpeech`: macOS `say`, Windows System.Speech, Linux
// speech-dispatcher) when core reports a service, else on the webview's speechSynthesis, else on
// an unsupported engine that keeps the reason (`chooseSpeech`).
//
// Until it settles it lists the webview's voices and takes a reply without speaking it: the
// reply is held and spoken once by the engine it settles on, so nothing is read by the webview on
// a machine that has system voices, nothing is read twice, and a webview with no engine does not
// lose the first reply. Stopping drops a held reply; so does settling on no engine at all.
//
// Data source (Rule 7): `bridge.media.ttsStatus()` (core's `voice_tts_status`: the OS speech
// service found on this machine and its own voice list), read once per app run; speaking and
// stopping go through `voice_speak` and `voice_stop`. Tested by voiceOut.test.ts.
// =====================================================================
import { bridge } from "../bridge";
import { browserSpeech, type SpeechEngine, type SpeechVoice } from "../agent/speech";
import type { MediaDomain } from "../bridge/lanes/l5";
import { chooseSpeech, systemSpeech, type SystemSpeech } from "./systemSpeech";

export interface VoiceOut extends SpeechEngine {
  /** Resolves when the engine in use is known. Never rejects. */
  settled: Promise<void>;
  /** Why nothing can be read aloud here; null while unsettled or when an engine works. */
  unavailableReason(): string | null;
  /** Call `fn` once when the engine settles (at once if it already has). */
  onSettled(fn: () => void): void;
}

export function voiceOut(media: Pick<MediaDomain, "ttsStatus" | "speak" | "stopSpeaking">, webview: SpeechEngine): VoiceOut {
  let chosen: SystemSpeech | null = null;
  let held: { text: string; voice: SpeechVoice | null } | null = null;
  const waiting: (() => void)[] = [];
  const settled = systemSpeech(media).then((system) => {
    chosen = chooseSpeech(system, webview);
    const h = held;
    held = null;
    if (h && chosen.supported) chosen.speak(h.text, h.voice);
    for (const fn of waiting.splice(0)) fn();
  });
  return {
    settled,
    get supported() {
      // Unsettled: a reply is taken and held, since the system voices may be there even when
      // the webview has no engine (WebKitGTK). It is dropped if neither turns out to work.
      return chosen ? chosen.supported : true;
    },
    voices: () => (chosen ? chosen.voices() : webview.voices()),
    speak(text, voice) {
      if (chosen) chosen.speak(text, voice);
      else held = { text, voice };
    },
    cancel() {
      held = null;
      if (chosen) chosen.cancel();
    },
    unavailableReason: () => (chosen ? chosen.unavailableReason : null),
    onSettled(fn) {
      if (chosen) fn();
      else waiting.push(fn);
    },
  };
}

let app: VoiceOut | null = null;

/** The app's engine: core's speech service through the bridge, with the webview's as the fallback.
 *  Made on first use, so nothing is read from core until reading aloud or its settings are opened. */
export function appVoiceOut(): VoiceOut {
  app ??= voiceOut(bridge.media, browserSpeech());
  return app;
}
