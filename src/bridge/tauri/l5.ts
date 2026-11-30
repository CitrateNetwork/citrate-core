// L5 bridge impl, TAURI: `bridge.media` in the desktop app (src/bridge/lanes/l5.ts). Each member
// L5 adds here invokes one registered L5 command (src-tauri/src/commands/l5.rs) through
// `./invoke`.
import type { RepoInspection } from "../domains/modelsCatalog";
import type { DownloadPreflight, EvalSessionInfo, LicenseAcceptance, MediaDomain } from "../lanes/l5";
import type { AssistantMessage } from "../../agent/eval/runner";
import type { EvalFiles } from "../../models/loraEval";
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
};
