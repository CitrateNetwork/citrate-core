// =====================================================================
// citrate-core: L5-WP12b, the voice list a settings screen shows: the voices of the engine that
// will read replies aloud (`appVoiceOut`), read again when that engine settles on the system
// voices or the webview's. While the screen is not showing voices nothing is read from core.
//
// Data source (Rule 7): the engine's own list (core `voice_tts_status`, else the webview's
// speechSynthesis). Tested by useAppVoices.test.tsx.
// =====================================================================
import { useEffect, useState } from "react";
import type { SpeechVoice } from "../agent/speech";
import { appVoiceOut, type VoiceOut } from "./voiceOut";

/** The voices of `engine()` while `active`, re-read when it settles; none while not active. */
export function useVoices(engine: () => VoiceOut, active: boolean): SpeechVoice[] {
  const [, settled] = useState(false);
  useEffect(() => {
    if (!active) return;
    let live = true;
    engine().onSettled(() => {
      if (live) settled(true);
    });
    return () => {
      live = false;
    };
  }, [engine, active]);
  return active ? engine().voices() : [];
}

/** The app's voices, for the persona voice line in Settings. */
export function useAppVoices(active: boolean): SpeechVoice[] {
  return useVoices(appVoiceOut, active);
}
