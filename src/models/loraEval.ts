// =====================================================================
// citrate-core — L5-WP16b part 1: the in-app LoRA eval runner (AR-E7.5).
//
// Runs the deterministic scorers (src/agent/eval/runner.ts, the code scripts/eval-tools.mjs runs)
// over the toolcall-v2 + injection-v2 sets twice, base model alone and then base plus the adapter,
// and hands both scorecards to core (`lora_eval_save`, L5-WP16a), which checks them against the
// pinned held-out set and writes them where the eval gate reads them. The gate decides; nothing
// here loads an adapter or decides anything.
//
// Data sources (Rule 7):
// - the eval datasets and the held-out manifest under src/agent/eval/, bundled into the app as raw
//   JSON (a lazy chunk, loaded only when an eval runs) and merged by the same datasetFiles.ts code
//   the CLI uses, so the app and the script score the same tasks;
// - the two model transports the caller passes in (`base`, `candidate`). Chat completions
//   originate in core, never the webview (ai.rs), so the production transports are core commands
//   against a loopback llama-server; which server serves the candidate is WP16b part 2.
// =====================================================================
import { readRawDataset, type DatasetFs } from "../agent/eval/datasetFiles";
import {
  parseInjectionDataset,
  parseToolcallDataset,
  runEvalSuite,
  type CompleteFn,
  type InjectionDataset,
  type ToolcallDataset,
} from "../agent/eval/runner";

/** What core's `lora_eval_save` takes (Rust `lora_eval::EvalRun`). */
export interface EvalRun {
  heldoutSha256: string;
  base: string;
  candidate: string;
}

/** Where core wrote the scorecards (Rust `lora_eval::EvalFiles`), the gate request's paths. */
export interface EvalFiles {
  adapterSha256: string;
  dir: string;
  baseToolsPath: string;
  candidateToolsPath: string;
}

const EVAL_DIR = "../agent/eval";
const HELDOUT = `${EVAL_DIR}/toolcall-v2.heldout.json`;
// Every dataset file and fragment, as text, in a lazy chunk.
const RAW = import.meta.glob<string>(["../agent/eval/*.json", "../agent/eval/*.d/*.json"], {
  query: "?raw",
  import: "default",
});

let files: Promise<Map<string, string>> | null = null;
function bundled(): Promise<Map<string, string>> {
  files ??= Promise.all(Object.entries(RAW).map(async ([p, load]) => [p, await load()] as const)).then(
    (es) => new Map(es),
  );
  return files;
}

function memFs(m: Map<string, string>): DatasetFs {
  return {
    readText(p) {
      const t = m.get(p);
      if (t === undefined) throw new Error(`eval dataset file ${p} is not bundled`);
      return t;
    },
    listDir(dir) {
      const pre = `${dir.replace(/\/+$/, "")}/`;
      return [...m.keys()].filter((k) => k.startsWith(pre) && !k.slice(pre.length).includes("/")).map((k) => k.slice(pre.length));
    },
  };
}

/** The v2 tool-call and injection sets, merged exactly as `loadToolcallDataset(…, "v2")` does. */
export async function loadEvalDatasets(): Promise<{ toolcall: ToolcallDataset; injection: InjectionDataset }> {
  const fs = memFs(await bundled());
  return {
    toolcall: parseToolcallDataset(readRawDataset(fs, "toolcall", EVAL_DIR, "toolcall-v2.json")),
    injection: parseInjectionDataset(readRawDataset(fs, "injection", EVAL_DIR, "injection-v2.json")),
  };
}

/** SHA-256 of the bundled held-out manifest, which core compares with its compiled-in pin. */
export async function heldoutSha256(): Promise<string> {
  const text = (await bundled()).get(HELDOUT);
  if (text === undefined) throw new Error("the held-out manifest is not bundled");
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export interface LoraEvalOptions {
  adapterSha256: string;
  /** The served base model's name, as eval-tools.mjs's `--model`. */
  model: string;
  tier?: string;
  /** The base model alone. */
  base: CompleteFn;
  /** The base model with this adapter. */
  candidate: CompleteFn;
  /** Core's `lora_eval_save` (bridge.media.saveEvalRun). */
  save: (adapterSha256: string, run: EvalRun) => Promise<EvalFiles>;
  now?: () => string;
  onProgress?: (phase: "base" | "candidate", id: string, pass: boolean) => void;
}

/** Run both evals in order and save them. A transport error aborts the run and saves nothing. */
export async function runLoraEval(o: LoraEvalOptions): Promise<EvalFiles> {
  const sha = o.adapterSha256.trim().toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(sha)) throw new Error("the adapter hash must be a sha256 hex string (64 characters)");
  const ds = await loadEvalDatasets();
  const suite = (phase: "base" | "candidate", complete: CompleteFn) =>
    runEvalSuite({
      complete,
      model: o.model,
      tier: o.tier,
      toolcall: { version: ds.toolcall.version, tasks: ds.toolcall.tasks },
      injection: { version: ds.injection.version, cases: ds.injection.cases },
      now: o.now,
      onProgress: (id, pass) => o.onProgress?.(phase, id, pass),
    });
  const base = await suite("base", o.base);
  const candidate = await suite("candidate", o.candidate);
  // As eval-tools.mjs: `scorecard.adapterSha256 = …`, then JSON.stringify(…, null, 2) + "\n".
  (candidate as { adapterSha256?: string }).adapterSha256 = sha;
  const text = (s: unknown) => JSON.stringify(s, null, 2) + "\n";
  return o.save(sha, { heldoutSha256: await heldoutSha256(), base: text(base), candidate: text(candidate) });
}
