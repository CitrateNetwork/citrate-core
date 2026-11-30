// L5 bridge namespace `bridge.media` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// media capabilities, image generation, speech to text, text to speech and LoRA teach. L5 owns this file and its two impls, src/bridge/tauri/l5.ts and
// src/bridge/sim/l5.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L5 adds names its data source (Rule 7) and lands with both impls: the tauri one
// invokes a registered L5 command, the sim one answers honestly or throws `Unavailable`
// (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { RepoInspection, RepoLicense } from "../domains/modelsCatalog";

export interface MediaDomain {
  /** L5-WP03 `model_catalog_inspect`: a Hugging Face repo at `revision` (a 40-hex commit) or its
   *  current commit: every file with its role, size and checksum, the licence, the capability
   *  record, whether it ships code, and warnings. Data source: the Hugging Face API repo facts
   *  (`/api/models/{repo}?expand[]=sha&...`) and tree at that commit, read by core with no token.
   *  Reads only: nothing is downloaded. */
  inspectRepo(repo: string, revision?: string): Promise<RepoInspection>;
  /** L5-WP04 `model_catalog_preflight`: what the download of a catalog id needs before a byte is
   *  requested. Data source: the Hugging Face card at the id's commit (licence, link, gated), the
   *  member's acceptances (`models/licenses.json`) and the free space of the models disk. */
  preflight(id: string): Promise<DownloadPreflight>;
  /** L5-WP04 `model_license_accept`: the member pressed Accept on the licence sheet. `sheetId` is the
   *  sheet's single-use id; the acceptance is recorded for this repo, commit and licence. */
  acceptLicense(repo: string, commit: string, licenseKey: string, sheetId: string): Promise<LicenseAcceptance>;
  /** L5-WP07 `model_companion_status`: the selected local model's pinned vision projector: its
   *  file and size, whether it is downloaded and verified against its pin, and whether the running
   *  llama-server was started with it. Data source: core's pinned projector constants, the
   *  projector folder's verify record and the running server's `--mmproj`. */
  companionStatus(): Promise<CompanionStatus>;
  /** L5-WP07 `model_companion_download`: download the selected model's pinned projector from
   *  Hugging Face at the pinned commit, verify it against the pin, and restart a running
   *  llama-server with it. Resolves with the new status. */
  companionDownload(): Promise<CompanionStatus>;
  /** L5-WP11b `voice_status`: voice input as this device can do it now. Data source: the member's
   *  `voice/settings.json`, the bundled whisper-server, the pinned whisper model's verify record and
   *  bytes, and the chat route (Local model only never sends speech to a provider). */
  voiceStatus(): Promise<VoiceStatus>;
  /** L5-WP11b `voice_settings_set`: store the member's voice settings; resolves with what was stored.
   *  Webview only: no agent tool maps here. */
  voiceSettingsSet(settings: VoiceSettings): Promise<VoiceSettings>;
  /** L5-WP11b `voice_model_download`: download the pinned on-device speech model (about 60 MB, MIT)
   *  from Hugging Face at its pinned commit and verify it against the pin. Resolves with the new
   *  status. */
  voiceModelDownload(): Promise<VoiceStatus>;
  /** L5-WP12 `voice_tts_status`: the system speech service and its voices (lead decision Q4: system
   *  voices only). Data source: the OS speech service found on this machine (macOS `say`, Windows
   *  System.Speech, Linux speech-dispatcher) and its voice listing; `voice/settings.json`. */
  ttsStatus(): Promise<TtsStatus>;
  /** L5-WP12 `voice_speak`: read `text` aloud with the persona's voice, else the member's default,
   *  else the system default, stopping whatever is being read. The text reaches the service on its
   *  stdin only. */
  speak(text: string, personaVoice: string | null): Promise<SpeakOutcome>;
  /** L5-WP12 `voice_stop`: stop reading aloud at once. */
  stopSpeaking(): Promise<void>;
}

/** L5-WP12: the system speech service (Rust `voice_tts::TtsBackend`). */
export type TtsBackend =
  | { kind: "macSay"; program: string }
  | { kind: "windowsSapi"; program: string }
  | { kind: "speechDispatcher"; program: string }
  | { kind: "unavailable"; reason: string };

/** L5-WP12: one installed system voice. */
export interface SystemVoice {
  name: string;
  lang: string;
}

/** L5-WP12: the read-aloud status (Rust `voice_tts::TtsStatus`). */
export interface TtsStatus {
  backend: TtsBackend;
  voices: SystemVoice[];
  /** The member's default voice when it is installed here; null = the system default. */
  defaultVoice: string | null;
  speaking: boolean;
  maxSpokenChars: number;
}

/** L5-WP12: what `speak` did; `voice` null = the system default voice. */
export interface SpeakOutcome {
  voice: string | null;
}

/** L5-WP11b: which speech-to-text engine the member wants (Rust `voice::SttEngine`). */
export type SttEngine = "auto" | "local" | "provider" | "off";

/** L5-WP11b: the member's voice settings (Rust `voice::VoiceSettings`). */
export interface VoiceSettings {
  /** Push to talk in chat (flag voice.ptt; off keeps today's dictation). */
  pushToTalk: boolean;
  sttEngine: SttEngine;
  /** ISO 639 code, lower case; null = detect. */
  language: string | null;
  /** L5-WP12: the system voice for read aloud when the persona names none; null = system default. */
  systemVoice: string | null;
  changedAtMs?: number | null;
}

/** L5-WP11b: where an utterance would go now (Rust `voice::EngineChoice`). */
export type VoiceEngineChoice = { kind: "local" } | { kind: "provider" } | { kind: "none"; reason: string };

/** L5-WP11b: microphone access (Rust `voice::MicAccess`). The OS states arrive with native capture,
 *  after core #1328; this build reports only that capture is not in it (typing works everywhere). */
export type MicAccess = "not_in_this_build";

/** L5-WP11b: the voice status (Rust `voice::VoiceStatus`). */
export interface VoiceStatus {
  settings: VoiceSettings;
  settingsError: string | null;
  microphone: MicAccess;
  /** The OS page where the microphone is allowed (macOS, Windows); null on Linux. */
  micSettingsLink: string | null;
  localBinaryBundled: boolean;
  localModelFile: string;
  localModelSizeBytes: number;
  localModelVerified: boolean;
  providerAvailable: boolean;
  engine: VoiceEngineChoice;
  /** Provider speech asks before each send (lead decision Q7). */
  asksEachTime: boolean;
  maxUtteranceSecs: number;
}

/** L5-WP04: the download preflight (Rust `model_catalog::DownloadPreflight`). */
export interface DownloadPreflight {
  id: string;
  repo: string;
  commit: string;
  file: string;
  sizeBytes: number;
  license: RepoLicense;
  licenseKey: string;
  /** Present only when the licence needs the member's acceptance and none is recorded. */
  sheetId: string | null;
  gatedNote: string | null;
  freeBytes: number | null;
  needBytes: number;
  /** The `DiskFull:` refusal when the disk is too full. */
  diskError: string | null;
}

/** L5-WP04: one recorded acceptance (Rust `model_license::LicenseAcceptance`). */
export interface LicenseAcceptance {
  repo: string;
  commit: string;
  licenseKey: string;
  acceptedAtMs: number;
}

/** L5-WP07: the selected model's vision projector (Rust `model_companion::CompanionStatus`). */
export interface CompanionStatus {
  baseFile: string;
  /** The projector's file name; null when the model has no pinned projector. */
  file: string | null;
  sizeBytes: number | null;
  /** Downloaded and verified against its pin. */
  verified: boolean;
  /** Passed as `--mmproj` to the llama-server that is running now. */
  inUse: boolean;
}
