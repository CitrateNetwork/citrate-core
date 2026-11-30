// L5 bridge impl, TAURI: `bridge.media` in the desktop app (src/bridge/lanes/l5.ts). Each member
// L5 adds here invokes one registered L5 command (src-tauri/src/commands/l5.rs) through
// `./invoke`.
import type { RepoInspection } from "../domains/modelsCatalog";
import type { CompanionStatus, DownloadPreflight, LicenseAcceptance, MediaDomain, SpeakOutcome, TtsStatus, VoiceSettings, VoiceStatus } from "../lanes/l5";
import { invoke } from "./invoke";

export const tauriMedia: MediaDomain = {
  inspectRepo(repo, revision) {
    return invoke<RepoInspection>("model_catalog_inspect", { repo, revision: revision ?? null });
  },
  preflight(id) {
    return invoke<DownloadPreflight>("model_catalog_preflight", { id });
  },
  acceptLicense(repo, commit, licenseKey, sheetId) {
    return invoke<LicenseAcceptance>("model_license_accept", { repo, commit, licenseKey, sheetId });
  },
  companionStatus() {
    return invoke<CompanionStatus>("model_companion_status", {});
  },
  companionDownload() {
    // A 560 MB download plus a sha256 verify and a server restart: no invoke deadline.
    return invoke<CompanionStatus>("model_companion_download", {}, Infinity);
  },
  voiceStatus() {
    return invoke<VoiceStatus>("voice_status", {});
  },
  voiceSettingsSet(settings: VoiceSettings) {
    return invoke<VoiceSettings>("voice_settings_set", { settings });
  },
  voiceModelDownload() {
    // A 60 MB download plus a sha256 verify: no invoke deadline.
    return invoke<VoiceStatus>("voice_model_download", {}, Infinity);
  },
  ttsStatus() {
    return invoke<TtsStatus>("voice_tts_status", {});
  },
  speak(text, personaVoice) {
    return invoke<SpeakOutcome>("voice_speak", { text, personaVoice });
  },
  stopSpeaking() {
    return invoke<void>("voice_stop", {});
  },
};
