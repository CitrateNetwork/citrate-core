// =====================================================================
// citrate-core: L5-WP12 voice out on the system's own voices (lead decision Q4, 2026-11-30:
// system voices only in 0.6.0).
//
// `systemSpeech(media)` is a `SpeechEngine` (src/agent/speech.ts) over `bridge.media`'s
// ttsStatus/speak/stopSpeaking, so the existing `speakReply` (persona voice, speakable text,
// cancel before speaking) drives macOS `say`, Windows System.Speech or Linux speech-dispatcher
// in the desktop app. `chooseSpeech` prefers it and falls back to the webview's speechSynthesis,
// then to an honest unsupported engine with the reason (typing and reading still work).
//
// Data source (Rule 7): `bridge.media.ttsStatus()` (the OS speech service found on this machine
// and its voice listing). Nothing here invents a voice: the list is the service's.
// Tested by systemSpeech.test.ts.
// =====================================================================
import type { SpeechEngine, SpeechVoice } from "../agent/speech";
import type { MediaDomain, TtsStatus } from "../bridge/lanes/l5";

/** A system-voice engine, with the reason when the service is unavailable. */
export interface SystemSpeech extends SpeechEngine {
  /** Why the system voices cannot be used here; null when they can. */
  unavailableReason: string | null;
}

/** The service's voices in the shape `speakReply` matches persona voice ids against (by name). */
export function toSpeechVoices(status: TtsStatus): SpeechVoice[] {
  return status.voices.map((v) => ({ name: v.name, voiceURI: v.name, lang: v.lang, default: v.name === status.defaultVoice }));
}

/** Read the service once and build the engine. A failed read is an unavailable engine with the reason. */
export async function systemSpeech(media: Pick<MediaDomain, "ttsStatus" | "speak" | "stopSpeaking">): Promise<SystemSpeech> {
  let status: TtsStatus;
  try {
    status = await media.ttsStatus();
  } catch (e) {
    return unsupported(e instanceof Error ? e.message : String(e));
  }
  if (status.backend.kind === "unavailable") return unsupported(status.backend.reason);
  const voices = toSpeechVoices(status);
  return {
    supported: true,
    unavailableReason: null,
    voices: () => voices,
    speak: (text, voice) => {
      // speakReply has already bounded and cleaned the text; core bounds it again.
      void media.speak(text, voice ? voice.name : null).catch(() => undefined);
    },
    cancel: () => {
      void media.stopSpeaking().catch(() => undefined);
    },
  };
}

function unsupported(reason: string): SystemSpeech {
  return { supported: false, unavailableReason: reason, voices: () => [], speak: () => undefined, cancel: () => undefined };
}

/** The engine to read aloud with: the system voices, else the webview's, else none (with the reason). */
export function chooseSpeech(system: SystemSpeech, webview: SpeechEngine): SystemSpeech {
  if (system.supported) return system;
  if (webview.supported) return { ...webview, unavailableReason: null };
  return { ...webview, unavailableReason: system.unavailableReason ?? "this system has no speech engine" };
}
