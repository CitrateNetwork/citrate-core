// =====================================================================
// citrate-core: L5-WP16c, the in-app adapter eval on screen (AR-E7.5; Groups, Rounds, Adapters).
//
// One button that runs `runAdapterEval` for the adapter file and SHA-256 the member entered: core
// starts the eval-only model server, the bundled tool-call and injection tasks are asked of the
// base model and then of the base model with the adapter, core checks and writes both scorecards,
// and the server is stopped. The view then hands the two scorecard paths to the gate form. It
// decides nothing and loads nothing: the member still runs the eval gate, and the gate decides.
// The QA scorecards stay optional and still come from scripts/eval-qa.mjs.
//
// Data source (Rule 7): core's lora_eval_begin / lora_eval_complete / lora_eval_end /
// lora_eval_save through bridge.media (adapterEval.ts); progress is the runner's own callbacks.
// Tested by adapterEvalRunner.test.tsx.
// =====================================================================
import { useEffect, useRef, useState } from "react";
import { runAdapterEval, type AdapterEvalOptions, type AdapterEvalResult } from "./adapterEval";
import type { EvalFiles } from "./loraEval";
import type { MediaDomain } from "../bridge/lanes/l5";

export type EvalMedia = Pick<MediaDomain, "evalBegin" | "evalComplete" | "evalEnd" | "saveEvalRun">;
export type EvalRunFn = (media: EvalMedia, o: AdapterEvalOptions) => Promise<AdapterEvalResult>;

const SHA_NEEDED = "Add the adapter's SHA-256 (64 hex characters) first: the app tests exactly that file.";

function isSha256(s: string): boolean {
  if (s.length !== 64) return false;
  for (const ch of s) if (!"0123456789abcdef".includes(ch)) return false;
  return true;
}

/** Why the eval cannot start yet, in words; null when it can. */
export function evalBlocker(adapterPath: string, adapterSha256: string): string | null {
  if (!adapterPath.trim()) return "Add the adapter file first.";
  if (!isSha256(adapterSha256.trim().toLowerCase())) return SHA_NEEDED;
  return null;
}

type Phase =
  | { kind: "idle" }
  | { kind: "running"; base: number; candidate: number; note: string | null }
  | { kind: "done"; chatPaused: boolean }
  | { kind: "failed"; reason: string };

export interface AdapterEvalRunnerProps {
  media: EvalMedia;
  /** The adapter file and hash from the gate form. */
  adapterPath: string;
  adapterSha256: string;
  /** Core wrote both scorecards: their paths, for the gate form. */
  onScorecards: (files: EvalFiles) => void;
  run?: EvalRunFn;
}

export function AdapterEvalRunner({ media, adapterPath, adapterSha256, onScorecards, run = runAdapterEval }: AdapterEvalRunnerProps) {
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  const blocker = evalBlocker(adapterPath, adapterSha256);
  const running = phase.kind === "running";

  const start = async () => {
    if (blocker || running) return;
    setPhase({ kind: "running", base: 0, candidate: 0, note: null });
    const step = (f: (p: Extract<Phase, { kind: "running" }>) => Phase) => {
      if (live.current) setPhase((p) => (p.kind === "running" ? f(p) : p));
    };
    try {
      const out = await run(media, {
        adapterPath: adapterPath.trim(),
        adapterSha256: adapterSha256.trim().toLowerCase(),
        onNote: (note) => step((p) => ({ ...p, note })),
        onProgress: (side) => step((p) => (side === "base" ? { ...p, base: p.base + 1 } : { ...p, candidate: p.candidate + 1 })),
      });
      if (!live.current) return;
      onScorecards(out.files);
      setPhase({ kind: "done", chatPaused: out.chatPaused });
    } catch (e) {
      if (live.current) setPhase({ kind: "failed", reason: e instanceof Error ? e.message : String(e) });
    }
  };

  return (
    <div data-testid="eval-runner" style={{ display: "flex", flexDirection: "column", gap: 8 }}>
      <span className="fl-muted" style={{ fontSize: 12.5 }}>
        The app asks the local model in use the bundled tool-call and injection tasks, first alone and then with this adapter, and writes both tool-call scorecards. It can take a while. Nothing is loaded or decided: the eval gate does that.
      </span>
      <div style={{ display: "flex", gap: 10, alignItems: "center", flexWrap: "wrap" }}>
        <button type="button" className="btn btn-secondary" data-testid="eval-run" disabled={blocker !== null || running} aria-busy={running} onClick={() => void start()}>
          {running ? "Running the eval" : "Run the eval here"}
        </button>
        {blocker && !running && (
          <span className="fl-faint" data-testid="eval-blocker" style={{ fontSize: 12 }}>
            {blocker}
          </span>
        )}
      </div>
      {phase.kind === "running" && (
        <p role="status" data-testid="eval-progress" style={{ margin: 0, fontSize: 12.5 }}>
          Base model: {phase.base} tasks answered. With the adapter: {phase.candidate}.{phase.note ? ` Note: ${phase.note}.` : ""}
        </p>
      )}
      {phase.kind === "done" && (
        <p role="status" data-testid="eval-done" style={{ margin: 0, fontSize: 12.5 }}>
          Both scorecards were written and added below. Run the eval gate to compare them.{phase.chatPaused ? " Chat was paused for the run and has started again." : ""}
        </p>
      )}
      {phase.kind === "failed" && (
        <p role="alert" data-testid="eval-failed" style={{ margin: 0, fontSize: 12.5, color: "var(--danger)" }}>
          The eval did not finish: {phase.reason}. No scorecard was added.
        </p>
      )}
    </div>
  );
}
