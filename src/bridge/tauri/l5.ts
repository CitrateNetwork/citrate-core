// L5 bridge impl, TAURI: `bridge.media` in the desktop app (src/bridge/lanes/l5.ts). Each member
// L5 adds here invokes one registered L5 command (src-tauri/src/commands/l5.rs) through
// `./invoke`.
import type { RepoInspection } from "../domains/modelsCatalog";
import type { ChatImageResult, CompanionStatus, DownloadPreflight, EvalSessionInfo, LicenseAcceptance, LoraLibraryView, MediaDomain, MediaImageOptions, ModelCapabilities, SpeakOutcome, TtsStatus, VoiceSettings, VoiceStatus } from "../lanes/l5";
import type { AssistantMessage } from "../../agent/eval/runner";
import type { EvalFiles } from "../../models/loraEval";
import { invoke } from "./invoke";

/** L5-WP08: the same deadline as `media_generate_image` in ./invoke (the local image server is
 *  bounded at 600 s in Rust), so core's own error arrives first. */
const IMAGE_FOR_CHAT_TIMEOUT_MS = 630_000;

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
  imageOptions() {
    return invoke<MediaImageOptions>("media_options");
  },
  imageConsent(providerId, prompt) {
    return invoke<{ consentId: string }>("media_consent_prepare", { providerId, prompt });
  },
  generateForChat(req) {
    return invoke<ChatImageResult>("media_generate_for_chat", {
      prompt: req.prompt,
      size: req.size ?? null,
      route: req.route,
      grantId: req.grantId ?? null,
      consentId: req.consentId ?? null,
      conversationId: null,
      messageId: null,
    }, IMAGE_FOR_CHAT_TIMEOUT_MS);
  },
  capabilitiesList() {
    return invoke<ModelCapabilities[]>("model_capabilities_list");
  },
  capabilitiesGet(id) {
    return invoke<ModelCapabilities>("model_capabilities_get", { id });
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
  saveEvalRun(adapterSha256, run) {
    return invoke<EvalFiles>("lora_eval_save", { adapterSha256, run });
  },
  evalBegin(adapterPath, adapterSha256) {
    // Loads the base model in a second server (or restarts chat after a pause): no invoke deadline.
    return invoke<EvalSessionInfo>("lora_eval_begin", { adapterPath, adapterSha256 }, Infinity);
  },
  evalComplete(sessionId, side, messages, tools) {
    // One completion on a local model (core bounds it at 180 s).
    return invoke<AssistantMessage>("lora_eval_complete", { sessionId, side, messages, tools }, Infinity);
  },
  evalEnd(sessionId) {
    return invoke<boolean>("lora_eval_end", { sessionId }, Infinity);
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
  loraLibrary() {
    return invoke<LoraLibraryView>("lora_factory_list", {});
  },
};
