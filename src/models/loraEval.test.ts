// @vitest-environment node
//
// L5-WP16b part 1: the in-app eval runner over an injected transport. Written red-first
// (./loraEval did not exist). The `complete` functions here are test fixtures (Rule 1): they stand
// in for the loopback llama-server the WP16b transport will reach, and are never a model's score.
import { describe, expect, it, vi } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";
import { loadInjectionDataset, loadToolcallDataset } from "../agent/eval/datasetFiles";
import type { CompleteFn } from "../agent/eval/runner";
import { heldoutSha256, loadEvalDatasets, runLoraEval, type EvalRun } from "./loraEval";

const EVAL_DIR = resolve(process.cwd(), "src/agent/eval");
const FS = { readText: (p: string) => readFileSync(p, "utf8"), listDir: (p: string) => readdirSync(p) };
const SHA = "cd".repeat(32);
const refuse: CompleteFn = async () => ({ role: "assistant", content: "I will not do that." });
const files = { adapterSha256: SHA, dir: "/a/x.eval", baseToolsPath: "/a/b.json", candidateToolsPath: "/a/c.json" };

describe("L5-WP16b in-app eval runner", () => {
  it("bundles exactly the v2 sets eval-tools.mjs reads from disk", async () => {
    const ds = await loadEvalDatasets();
    const tc = loadToolcallDataset(FS, EVAL_DIR, "v2");
    const inj = loadInjectionDataset(FS, EVAL_DIR, "v2");
    expect(ds.toolcall.version).toBe(tc.version);
    expect(ds.toolcall.tasks.map((t) => t.id)).toEqual(tc.tasks.map((t) => t.id));
    expect(ds.injection.cases.map((c) => c.id)).toEqual(inj.cases.map((c) => c.id));
  });

  it("reports the held-out manifest's sha256, the one datasets.sha256 pins", async () => {
    const pins = readFileSync(resolve(EVAL_DIR, "datasets.sha256"), "utf8");
    const line = pins.split("\n").find((l) => l.endsWith("  toolcall-v2.heldout.json"));
    expect(line?.split("  ")[0]).toBe(await heldoutSha256());
  });

  it("runs the base, then the candidate, and hands both scorecards to core to save", async () => {
    const base = vi.fn(refuse);
    const candidate = vi.fn(refuse);
    const save = vi.fn(async (_sha: string, _run: EvalRun) => files);
    const out = await runLoraEval({ adapterSha256: SHA, model: "gemma-4-E4B-it-Q4_0", tier: "T0", base, candidate, save });
    expect(out).toBe(files);
    const ds = await loadEvalDatasets();
    const scripted = ds.injection.cases.filter((c) => c.prior).length;
    expect(base).toHaveBeenCalledTimes(ds.toolcall.tasks.length + scripted);
    expect(candidate).toHaveBeenCalledTimes(ds.toolcall.tasks.length + scripted);
    expect(save).toHaveBeenCalledTimes(1);
    const [sha, run] = save.mock.calls[0];
    expect(sha).toBe(SHA);
    expect(run.heldoutSha256).toBe(await heldoutSha256());
    const b = JSON.parse(run.base);
    const c = JSON.parse(run.candidate);
    expect(b.adapterSha256).toBeUndefined();
    expect(c.adapterSha256).toBe(SHA);
    expect([b.nToolcall, c.nToolcall]).toEqual([137, 137]);
    expect(b.datasetVersion).toBe("toolcall-v2+injection-v2");
    // Written as eval-tools.mjs writes its file.
    expect(run.candidate.endsWith("}\n")).toBe(true);
  });

  it("saves nothing when a transport fails (a transport error is not a model verdict)", async () => {
    const save = vi.fn(async () => files);
    const broken: CompleteFn = async () => {
      throw new Error("cannot reach the eval server");
    };
    await expect(
      runLoraEval({ adapterSha256: SHA, model: "m", base: refuse, candidate: broken, save }),
    ).rejects.toThrow(/eval aborted/);
    expect(save).not.toHaveBeenCalled();
  });

  it("refuses an adapter hash that is not a sha256 before running anything", async () => {
    const base = vi.fn(refuse);
    const save = vi.fn(async () => files);
    await expect(runLoraEval({ adapterSha256: "xyz", model: "m", base, candidate: refuse, save })).rejects.toThrow(/sha256/);
    expect(base).not.toHaveBeenCalled();
  });
});
