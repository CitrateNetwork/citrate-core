// L5-WP16b part 2: one in-app adapter eval session over bridge.media. The media object is a test
// fixture standing in for core's commands, and its answers are fixtures, never a model score (Rule 1).
import { describe, it, expect, vi } from "vitest";
import { runAdapterEval } from "./adapterEval";
import type { EvalFiles, EvalRun } from "./loraEval";
import type { EvalSide } from "../bridge/lanes/l5";

const SHA = "ab".repeat(32);
const files: EvalFiles = { adapterSha256: SHA, dir: "/a", baseToolsPath: "/a/b", candidateToolsPath: "/a/c" };

function media(opts: { failSide?: EvalSide; note?: string | null } = {}) {
  const sides: EvalSide[] = [];
  return {
    sides,
    evalBegin: vi.fn(async () => ({ sessionId: 7, placement: opts.note ? ("pause_chat" as const) : ("beside" as const), note: opts.note ?? null, model: "gemma-4-E4B-it-Q4_0" })),
    evalComplete: vi.fn(async (_id: number, side: EvalSide) => {
      sides.push(side);
      if (side === opts.failSide) throw new Error("the eval model did not answer");
      return { role: "assistant" as const, content: "" };
    }),
    evalEnd: vi.fn(async () => Boolean(opts.note)),
    saveEvalRun: vi.fn(async (_sha: string, _run: EvalRun) => files),
  };
}

describe("runAdapterEval", () => {
  it("runs base then candidate on one session, saves once and always ends the session", async () => {
    const m = media({ note: "chat pauses while the adapter is tested, and starts again when it is done" });
    const notes: string[] = [];
    const out = await runAdapterEval(m, { adapterPath: "/x.gguf", adapterSha256: SHA, onNote: (n) => notes.push(n) });
    expect(out).toEqual({ files, chatPaused: true });
    expect(m.evalBegin).toHaveBeenCalledWith("/x.gguf", SHA);
    expect(m.evalComplete.mock.calls.every((c) => c[0] === 7)).toBe(true);
    const firstCandidate = m.sides.indexOf("candidate");
    expect(firstCandidate).toBeGreaterThan(0);
    expect(m.sides.slice(0, firstCandidate).every((s) => s === "base")).toBe(true);
    expect(m.sides.slice(firstCandidate).every((s) => s === "candidate")).toBe(true);
    expect(m.saveEvalRun).toHaveBeenCalledTimes(1);
    // Both scorecards name the model core serves for the session.
    const run = m.saveEvalRun.mock.calls[0][1];
    expect(JSON.stringify(JSON.parse(run.base))).toContain('"gemma-4-E4B-it-Q4_0"');
    expect(JSON.stringify(JSON.parse(run.candidate))).toContain('"gemma-4-E4B-it-Q4_0"');
    expect(m.evalEnd).toHaveBeenCalledWith(7);
    expect(notes).toEqual(["chat pauses while the adapter is tested, and starts again when it is done"]);
  }, 30_000);

  it("ends the session and saves nothing when a request fails", async () => {
    const m = media({ failSide: "candidate" });
    await expect(runAdapterEval(m, { adapterPath: "/x.gguf", adapterSha256: SHA })).rejects.toThrow("did not answer");
    expect(m.saveEvalRun).not.toHaveBeenCalled();
    expect(m.evalEnd).toHaveBeenCalledWith(7);
  }, 30_000);

  it("starts nothing for a bad hash", async () => {
    const m = media();
    await expect(runAdapterEval(m, { adapterPath: "/x.gguf", adapterSha256: "nope" })).rejects.toThrow();
    expect(m.evalBegin).not.toHaveBeenCalled();
  });
});
