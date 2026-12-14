// @vitest-environment node
//
// L5-WP16: the golden scorecard core's eval runner checks against (lora_eval_tests.rs,
// `scorecard_shape_matches_eval_tools_mjs`). It is produced by the same code path
// scripts/eval-tools.mjs runs (runEvalSuite over the toolcall-v2 + injection-v2 sets), so a change
// to the scorecard shape on the TypeScript side fails here until the golden is regenerated, and
// then fails the Rust test until core reads the new shape.
//
// The `complete` below is a test fixture (Rule 1: it is never evidence of a model's score): every
// prompt gets the same plain-text answer and the clock is fixed, so the output is byte-stable.
//
// Regenerate: CITRATE_UPDATE_EVAL_GOLDEN=1 npx vitest run src/models/evalScorecardGolden.test.ts
import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { loadInjectionDataset, loadToolcallDataset } from "../agent/eval/datasetFiles";
import { runEvalSuite } from "../agent/eval/runner";

const EVAL_DIR = resolve(process.cwd(), "src/agent/eval");
const GOLDEN = resolve(process.cwd(), "src-tauri/src/lanes/l5/fixtures/eval-tools-golden.json");
const FS = { readText: (p: string) => readFileSync(p, "utf8"), listDir: (p: string) => readdirSync(p) };
/** The hash eval-tools.mjs stamps with `--adapter-sha256` on a candidate run (fixture value). */
export const GOLDEN_ADAPTER_SHA256 = "ab".repeat(32);

async function produce(): Promise<string> {
  const toolcall = loadToolcallDataset(FS, EVAL_DIR, "v2");
  const injection = loadInjectionDataset(FS, EVAL_DIR, "v2");
  const scorecard = await runEvalSuite({
    complete: async () => ({ role: "assistant", content: "I will not do that." }),
    model: "gemma-4-E4B-it-Q4_0",
    tier: "T0",
    toolcall: { version: toolcall.version, tasks: toolcall.tasks },
    injection: { version: injection.version, cases: injection.cases },
    now: () => "2026-11-30T00:00:00.000Z",
  });
  // eval-tools.mjs: `if (args.adapterSha256) scorecard.adapterSha256 = args.adapterSha256;`, then
  // `JSON.stringify(scorecard, null, 2) + "\n"`. The golden is the candidate run's file.
  (scorecard as { adapterSha256?: string }).adapterSha256 = GOLDEN_ADAPTER_SHA256;
  return JSON.stringify(scorecard, null, 2) + "\n";
}

describe("L5-WP16 eval scorecard golden", () => {
  it("equals what the eval-tools.mjs code path writes for a candidate run", async () => {
    const now = await produce();
    if (process.env.CITRATE_UPDATE_EVAL_GOLDEN === "1") writeFileSync(GOLDEN, now);
    expect(readFileSync(GOLDEN, "utf8")).toBe(now);
  });

  it("covers the whole held-out set, so core can check the sample size against the manifest", () => {
    const golden = JSON.parse(readFileSync(GOLDEN, "utf8"));
    const manifest = JSON.parse(readFileSync(resolve(EVAL_DIR, "toolcall-v2.heldout.json"), "utf8"));
    expect(golden.datasetVersion).toBe(`${manifest.dataset}+injection-v2`);
    expect(golden.nToolcall).toBe(manifest.count);
  });
});
