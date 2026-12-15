// L5-WP16c: the in-app eval runner on screen (Groups, Rounds, Adapters). The media object and the
// runner passed in are fixtures standing in for core's eval commands; their answers are fixtures,
// never a model score (Rule 1).
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { AdapterEvalRunner, evalBlocker, type EvalRunFn } from "./AdapterEvalRunner";
import { AdaptersView } from "../fl/Adapters";
import type { EvalFiles } from "./loraEval";
import type { FlOverview, FlRoundsDomain } from "../bridge/domains";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const SHA = "ab".repeat(32);
const FILES: EvalFiles = { adapterSha256: SHA, dir: "/data/adapters/x.eval", baseToolsPath: "/data/adapters/x.eval/base.tools.json", candidateToolsPath: "/data/adapters/x.eval/candidate.tools.json" };
const media = { evalBegin: vi.fn(), evalComplete: vi.fn(), evalEnd: vi.fn(), saveEvalRun: vi.fn() };

function deferred<T>() {
  let resolve: (v: T) => void = () => undefined;
  let reject: (e: unknown) => void = () => undefined;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function mount(node: React.ReactElement) {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(node));
  return {
    el,
    button: () => el.querySelector<HTMLButtonElement>('[data-testid="eval-run"]'),
    done: () => {
      act(() => root.unmount());
      el.remove();
    },
  };
}

describe("L5-WP16c evalBlocker: what the eval needs before it can start", () => {
  it("needs the adapter file, then a 64 character sha256", () => {
    expect(evalBlocker("", SHA)).toBe("Add the adapter file first.");
    expect(evalBlocker("/a.gguf", "")).toBe("Add the adapter's SHA-256 (64 hex characters) first: the app tests exactly that file.");
    expect(evalBlocker("/a.gguf", "abc")).toBe("Add the adapter's SHA-256 (64 hex characters) first: the app tests exactly that file.");
    expect(evalBlocker(" /a.gguf ", ` ${SHA.toUpperCase()} `)).toBeNull();
  });
});

describe("L5-WP16c AdapterEvalRunner", () => {
  it("cannot start without the adapter file and its hash, and says which is missing", async () => {
    const run = vi.fn();
    const m = await mount(<AdapterEvalRunner media={media} adapterPath="" adapterSha256="" onScorecards={() => {}} run={run} />);
    expect(m.button()?.disabled).toBe(true);
    expect(m.el.textContent).toContain("Add the adapter file first.");
    m.done();
  });

  it("runs the eval for exactly the file and hash given, shows progress and core's note, then hands over the scorecards", async () => {
    const d = deferred<{ files: EvalFiles; chatPaused: boolean }>();
    const run = vi.fn<EvalRunFn>(async (_media, o) => {
      o.onNote?.("chat pauses while the adapter is tested, and starts again when it is done");
      o.onProgress?.("base", "t1", true);
      o.onProgress?.("base", "t2", false);
      o.onProgress?.("candidate", "t1", true);
      return d.promise;
    });
    const got: EvalFiles[] = [];
    const m = await mount(<AdapterEvalRunner media={media} adapterPath=" /a.gguf " adapterSha256={SHA.toUpperCase()} onScorecards={(f) => got.push(f)} run={run} />);
    expect(m.button()?.disabled).toBe(false);
    await act(async () => m.button()?.click());
    expect(run).toHaveBeenCalledTimes(1);
    expect(run.mock.calls[0][0]).toBe(media);
    expect(run.mock.calls[0][1]).toMatchObject({ adapterPath: "/a.gguf", adapterSha256: SHA });
    const status = m.el.querySelector('[data-testid="eval-progress"]');
    expect(status?.getAttribute("role")).toBe("status");
    expect(status?.textContent).toContain("Base model: 2 tasks answered. With the adapter: 1.");
    expect(m.el.textContent).toContain("chat pauses while the adapter is tested, and starts again when it is done");
    // One run at a time.
    expect(m.button()?.disabled).toBe(true);
    await act(async () => d.resolve({ files: FILES, chatPaused: true }));
    expect(got).toEqual([FILES]);
    expect(m.el.querySelector('[data-testid="eval-done"]')?.textContent).toBe(
      "Both scorecards were written and added below. Run the eval gate to compare them. Chat was paused for the run and has started again.",
    );
    expect(m.button()?.disabled).toBe(false);
    m.done();
  });

  it("a run that fails says why and hands over nothing", async () => {
    const run = vi.fn<EvalRunFn>(async () => {
      throw new Error("no local model is selected");
    });
    const onScorecards = vi.fn();
    const m = await mount(<AdapterEvalRunner media={media} adapterPath="/a.gguf" adapterSha256={SHA} onScorecards={onScorecards} run={run} />);
    await act(async () => m.button()?.click());
    const alert = m.el.querySelector('[role="alert"]');
    expect(alert?.textContent).toBe("The eval did not finish: no local model is selected. No scorecard was added.");
    expect(onScorecards).not.toHaveBeenCalled();
    expect(m.el.querySelector('[data-testid="eval-done"]')).toBeNull();
    m.done();
  });

  it("a run that ends after the view is gone changes nothing", async () => {
    const d = deferred<{ files: EvalFiles; chatPaused: boolean }>();
    const onScorecards = vi.fn();
    const m = await mount(<AdapterEvalRunner media={media} adapterPath="/a.gguf" adapterSha256={SHA} onScorecards={onScorecards} run={async () => d.promise} />);
    await act(async () => m.button()?.click());
    m.done();
    await act(async () => d.resolve({ files: FILES, chatPaused: false }));
    expect(onScorecards).not.toHaveBeenCalled();
  });
});

describe("L5-WP16c the Adapters view runs the eval and fills in the scorecards", () => {
  const overview: FlOverview = {
    config: { url: null, source: "none", settingsUrl: null, note: null },
    starts: [],
    gates: [],
    activeAdapter: null,
    rememberedAdapter: null,
    restoreError: null,
    consentedRounds: [],
    consentFile: null,
    consentError: null,
    storeError: null,
  };
  const fl = { overview: vi.fn(async () => overview), gateAdapter: vi.fn(), loadAdapter: vi.fn(), unloadAdapter: vi.fn() } as unknown as FlRoundsDomain;
  const set = (el: HTMLInputElement, v: string) => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    setter?.call(el, v);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };

  it("after an eval run the two tool-call scorecard paths are core's, and the gate can run", async () => {
    const evalMedia = {
      evalBegin: vi.fn(async () => ({ sessionId: 3, placement: "beside" as const, note: null, model: "gemma-4-E4B-it-Q4_0" })),
      evalComplete: vi.fn(async () => ({ role: "assistant" as const, content: "" })),
      evalEnd: vi.fn(async () => false),
      saveEvalRun: vi.fn(async () => FILES),
    };
    const m = await mount(<AdaptersView fl={fl} media={evalMedia} toast={() => {}} go={() => {}} pick={async () => null} />);
    const input = (id: string) => m.el.querySelector<HTMLInputElement>(`[data-testid="gate-${id}"]`)!;
    expect(m.el.querySelector<HTMLButtonElement>('[data-testid="gate-run"]')?.disabled).toBe(true);
    await act(async () => {
      set(input("adapter"), "/a.gguf");
      set(input("sha"), SHA);
    });
    await act(async () => m.button()?.click());
    await vi.waitFor(() => expect(evalMedia.evalEnd).toHaveBeenCalledWith(3), { timeout: 60_000 });
    await act(async () => void (await Promise.resolve()));
    expect(evalMedia.evalBegin).toHaveBeenCalledWith("/a.gguf", SHA);
    expect(evalMedia.saveEvalRun).toHaveBeenCalledTimes(1);
    expect(input("baseTools").value).toBe(FILES.baseToolsPath);
    expect(input("candTools").value).toBe(FILES.candidateToolsPath);
    expect(m.el.querySelector<HTMLButtonElement>('[data-testid="gate-run"]')?.disabled).toBe(false);
    // The eval decides nothing: the gate was not run for the member.
    expect((fl.gateAdapter as ReturnType<typeof vi.fn>)).not.toHaveBeenCalled();
    m.done();
  }, 90_000);
});
