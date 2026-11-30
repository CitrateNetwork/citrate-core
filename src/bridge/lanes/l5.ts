// L5 bridge namespace `bridge.media` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// media capabilities, image generation, speech to text, text to speech and LoRA teach. L5 owns this file and its two impls, src/bridge/tauri/l5.ts and
// src/bridge/sim/l5.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L5 adds names its data source (Rule 7) and lands with both impls: the tauri one
// invokes a registered L5 command, the sim one answers honestly or throws `Unavailable`
// (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { RepoInspection, RepoLicense } from "../domains/modelsCatalog";
import type { EvalFiles, EvalRun } from "../../models/loraEval";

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
  /** L5-WP16 `lora_eval_save`: a finished in-app eval run (src/models/loraEval.ts). Core checks it
   *  against its compiled-in held-out pin, the full sample and the adapter stamp, and writes the two
   *  scorecards to `<app data>/adapters/<sha256>.eval/`. Data source: the run's own scorecards.
   *  Returns the paths the eval gate request takes; it decides nothing. */
  saveEvalRun(adapterSha256: string, run: EvalRun): Promise<EvalFiles>;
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
