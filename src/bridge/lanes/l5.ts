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
  /** L5-WP06 `model_capabilities_list`: what every reachable model can do. Data source: core's
   *  derivation over the local GGUF headers, the served model (`ServeState`), the connected
   *  providers' models (`providers_status` + the pinned vendor table) and the ModelRegistry read. */
  capabilitiesList(): Promise<ModelCapabilities[]>;
  /** L5-WP06 `model_capabilities_get`: one model's record; an unknown id is an error. */
  capabilitiesGet(id: string): Promise<ModelCapabilities>;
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
