// =====================================================================
// citrate-core: L5-WP16b part 2, one in-app adapter eval (AR-E7.5).
//
// `runAdapterEval` opens an eval session in core (the eval-only llama-server, lead decision
// 2026-11-30T08:31Z), runs `runLoraEval` with the two transports bound to that session (the base
// run with the adapter off, the candidate run with it on), lets core save both scorecards, and
// ALWAYS ends the session, on success, on a failed request and on cancel, so the eval server
// stops and chat starts again if it paused. It decides nothing: the eval gate reads the saved
// scorecards.
//
// Data source (Rule 7): core's lora_eval_begin / lora_eval_complete / lora_eval_end /
// lora_eval_save through bridge.media; the bundled eval datasets (loraEval.ts).
// Tested by adapterEval.test.ts.
// =====================================================================
import type { MediaDomain } from "../bridge/lanes/l5";
import { runLoraEval, type EvalFiles } from "./loraEval";

export interface AdapterEvalOptions {
  /** The adapter file the member picked. */
  adapterPath: string;
  /** Its sha256, as the gate request will carry it. */
  adapterSha256: string;
  tier?: string;
  /** Shown while the eval runs (e.g. "chat pauses while the adapter is tested ..."). */
  onNote?: (note: string) => void;
  onProgress?: (phase: "base" | "candidate", id: string, pass: boolean) => void;
}

export interface AdapterEvalResult {
  files: EvalFiles;
  /** Chat stopped for the run (it has been started again). */
  chatPaused: boolean;
}

type EvalMedia = Pick<MediaDomain, "evalBegin" | "evalComplete" | "evalEnd" | "saveEvalRun">;

export async function runAdapterEval(media: EvalMedia, o: AdapterEvalOptions): Promise<AdapterEvalResult> {
  const sha = o.adapterSha256.trim().toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(sha)) throw new Error("the adapter hash must be a sha256 hex string (64 characters)");
  const session = await media.evalBegin(o.adapterPath, sha);
  if (session.note) o.onNote?.(session.note);
  let files: EvalFiles;
  try {
    files = await runLoraEval({
      adapterSha256: sha,
      // The model core serves for this session, never a name the caller supplies.
      model: session.model,
      tier: o.tier,
      base: (messages, tools) => media.evalComplete(session.sessionId, "base", messages, tools),
      candidate: (messages, tools) => media.evalComplete(session.sessionId, "candidate", messages, tools),
      save: (s, run) => media.saveEvalRun(s, run),
      onProgress: o.onProgress,
    });
  } catch (e) {
    await media.evalEnd(session.sessionId).catch(() => false);
    throw e;
  }
  const chatPaused = await media.evalEnd(session.sessionId);
  return { files, chatPaused };
}
