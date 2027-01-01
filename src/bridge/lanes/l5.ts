// L5 bridge namespace `bridge.media` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// media capabilities, image generation, speech to text, text to speech and LoRA teach. L5 owns this file and its two impls, src/bridge/tauri/l5.ts and
// src/bridge/sim/l5.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L5 adds names its data source (Rule 7) and lands with both impls: the tauri one
// invokes a registered L5 command, the sim one answers honestly or throws `Unavailable`
// (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { RepoInspection, RepoLicense } from "../domains/modelsCatalog";
import type { EvalFiles, EvalRun } from "../../models/loraEval";
import type { AssistantMessage, EvalMessage } from "../../agent/eval/runner";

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
  /** L5-WP06 `model_capabilities_list`: what every reachable model can do. Data source: core's
   *  derivation over the local GGUF headers, the served model (`ServeState`), the connected
   *  providers' models (`providers_status` + the pinned vendor table) and the ModelRegistry read. */
  capabilitiesList(): Promise<ModelCapabilities[]>;
  /** L5-WP06 `model_capabilities_get`: one model's record; an unknown id is an error. */
  capabilitiesGet(id: string): Promise<ModelCapabilities>;
  /** L5-WP11b `voice_status`: voice input as this device can do it now. Data source: the member's
   *  `voice/settings.json`, the bundled whisper-server, the pinned whisper model's verify record and
   *  size, and the chat route (Local model only never sends speech to a provider). */
  voiceStatus(): Promise<VoiceStatus>;
  /** L5-WP11b `voice_settings_set`: store the member's voice settings; resolves with what was stored.
   *  Webview only: no agent tool maps here. */
  voiceSettingsSet(settings: VoiceSettings): Promise<VoiceSettings>;
  /** L5-WP11b `voice_model_download`: download the pinned on-device speech model (about 60 MB, MIT)
   *  from Hugging Face at its pinned commit and verify it against the pin. Resolves with the new
   *  status. */
  voiceModelDownload(): Promise<VoiceStatus>;
  /** L5-WP08 `media_options`: the image routes with availability, reason and cost line, and the
   *  write folders an image may be saved into. Data source: `media.json` settings, the effective
   *  tier, the configured AI provider (`ai.rs`), "Local model only" and the folder grants. */
  imageOptions(): Promise<MediaImageOptions>;
  /** L5-WP08 `media_consent_prepare`: core's one-time consent for one provider image of `prompt`,
   *  asked only after the member approved the call. Refused under "Local model only". */
  imageConsent(providerId: string, prompt: string): Promise<{ consentId: string }>;
  /** L5-WP08 `media_generate_for_chat`: make one image on a route and save it into a write folder
   *  grant (the only one when `grantId` is absent). Data source: the image route's backend reply
   *  (base64 bytes only), written into the grant and recorded in `<app data>/media/gallery.json`. */
  generateForChat(req: ChatImageRequest): Promise<ChatImageResult>;
  /** L5-WP16 `lora_eval_save`: a finished in-app eval run (src/models/loraEval.ts). Core checks it
   *  against its compiled-in held-out pin, the full sample and the adapter stamp, and writes the two
   *  scorecards to `<app data>/adapters/<sha256>.eval/`. Data source: the run's own scorecards.
   *  Returns the paths the eval gate request takes; it decides nothing. */
  saveEvalRun(adapterSha256: string, run: EvalRun): Promise<EvalFiles>;
  /** L5-WP16b `lora_eval_begin`: start the eval-only llama-server for the adapter at `adapterPath`
   *  (its sha256 as the member gave it). Core copies and re-hashes the file, starts a second server
   *  on its own loopback port beside chat when both fit (else chat pauses for the run). Data source:
   *  the selected base model, its serve plan and the adapter file. */
  evalBegin(adapterPath: string, adapterSha256: string): Promise<EvalSessionInfo>;
  /** L5-WP16b `lora_eval_complete`: one chat completion on the eval server only, temperature 0,
   *  fixed seed, the adapter off for `base` and on for `candidate`. Data source: the eval server's
   *  `/v1/chat/completions` reply. */
  evalComplete(sessionId: number, side: EvalSide, messages: EvalMessage[], tools: readonly unknown[]): Promise<AssistantMessage>;
  /** L5-WP16b `lora_eval_end`: end or cancel the eval session (stops the eval server, removes the
   *  copy, starts chat again if it paused). Resolves true when chat was paused. */
  evalEnd(sessionId: number): Promise<boolean>;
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
  /** L5-WP17 `lora_factory_list`: the on-chain adapter library. Data source: the address book's
   *  LoRAFactory, ModelRegistry's base hashes and LoRAFactory `totalAdapters`/`getModelLoRAs`/
   *  `getLoRA` over `eth_call`. Names and CIDs are written by their creators (untrusted). */
  loraLibrary(): Promise<LoraLibraryView>;
}

/** L5-WP16b: which run an eval request belongs to (Rust `lora_eval_serve::EvalSide`). */
export type EvalSide = "base" | "candidate";

/** L5-WP16b: a started eval session (Rust `lora_eval_serve::EvalSession`). */
export interface EvalSessionInfo {
  sessionId: number;
  placement: "beside" | "pause_chat";
  /** "chat pauses while the adapter is tested, ..." when chat stops for the run; else null. */
  note: string | null;
  /** The served base model's name (file name without .gguf), for the scorecards. */
  model: string;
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

/** L5-WP17: one on-chain adapter (Rust `lanes::l5::lora_factory::LoraEntry`). */
export interface LoraEntry {
  loraHash: string;
  baseModelHash: string;
  creator: string;
  name: string;
  ipfsCid: string;
  rank: number;
  isPublic: boolean;
  downloadable: boolean;
}

/** L5-WP17: the library as core reports it (Rust `LibraryView`). */
export interface LoraLibraryView {
  state: "no_address" | "empty" | "listed" | "unreadable";
  factory: string | null;
  totalAdapters: number | null;
  entries: LoraEntry[];
  note: string;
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

/** L5-WP08: one image route as `media_options` reports it (Rust `media::Route`). */
export interface MediaImageRoute {
  id: "local" | "remote";
  available: boolean;
  reason: string | null;
  destination: string;
  cost: string;
  model: string;
}

/** L5-WP08: the slice of `media_options` the image tool reads (Rust `media::MediaOptions`). */
export interface MediaImageOptions {
  image: MediaImageRoute[];
  sizes: string[];
  settings: { remoteProvider?: string | null };
  targets: { grantId: string; root: string }[];
  targetsError: string | null;
}

/** L5-WP08: the `media_generate_for_chat` arguments. */
export interface ChatImageRequest {
  prompt: string;
  size?: string;
  route: "local" | "remote";
  grantId?: string;
  consentId?: string;
}

/** L5-WP08: the frozen v1 chat-image record (Rust `lanes::l5::media_chat::ChatImageResult`).
 *  The bytes are read with `media_read(galleryId)`. */
export interface ChatImageResult {
  galleryId: string;
  mime: string;
  width: number | null;
  height: number | null;
  route: "local" | "remote";
  host: string;
  costLine: string;
  usage: Record<string, unknown> | null;
  /** L5-WP08n: the sealed copy in the media store (read with `media_intake_get`), absent when
   *  none was kept. */
  blobId?: string;
  sha256?: string;
  bytes?: number;
  /** Why no sealed copy was kept (the image was still saved in the folder). */
  keptError?: string;
}

/** L5-WP06: the frozen v1 capability record (Rust `lanes::l5::model_caps::ModelCapabilities`). */
export type CapName = "text" | "vision" | "audioIn" | "audioOut" | "imageGen" | "tools" | "reasoning";
export type CapState = "yes" | "no" | "unknown";
export interface CapNeed {
  cap: CapName;
  action: "download_companion" | "install_component" | "connect_key" | "accept_license";
  bytes?: number | null;
  label: string;
}
export interface CapEvidence {
  source: string;
  detail: string;
  asOfMs: number;
  url?: string | null;
}
export interface ModelCapabilities {
  schema: number;
  id: string;
  origin: "local" | "catalog" | "cloud" | "registry" | "store";
  caps: Record<CapName, CapState>;
  usable: Record<CapName, boolean>;
  needs: CapNeed[];
  context: { trainedTokens: number | null; servedTokens: number | null };
  license: RepoLicense;
  evidence: Partial<Record<string, CapEvidence[]>>;
}

/** L5-WP06: the event name core emits when capability records may have changed (a model switch,
 *  a companion); Rust `model_caps_ipc::CAPS_CHANGED_EVENT`. A type, since this file declares
 *  types only (L0-WP05). */
export type CapsChangedEvent = "model://capabilities-changed";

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
