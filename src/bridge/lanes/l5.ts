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
