// L3-WP05 card "local-model": done only when model_status reports a real SHA-256 verify
// (modelState "ready"). Download progress is a measured fraction of real bytes; a skip is an
// honest opt-out, not done.
import { describe, expect, it } from "vitest";
import { freshState, type AppState } from "../../shell/state";
import { localModelCard } from "./localModel";

const ctx = (patch: Partial<AppState>) => ({ s: { ...freshState("p1"), ...patch } as AppState, slices: {}, now: 1_000 });

describe("local-model card", () => {
  it("todo_when_source_empty", () => {
    const p = localModelCard.progress(ctx({ modelState: "notPresent" }));
    expect(p.status).toBe("todo");
    expect(p.source).toMatch(/model_status/);
  });

  it("done_only_from_source", () => {
    expect(localModelCard.progress(ctx({ modelState: "ready" })).status).toBe("done");
    for (const modelState of ["notPresent", "downloading", "paused", "verifying"] as const) {
      expect(localModelCard.progress(ctx({ modelState })).status, modelState).not.toBe("done");
    }
    // Every byte on disk is still not a verified model.
    expect(localModelCard.progress(ctx({ modelState: "downloading", modelDownloadedBytes: 100, modelTotalBytes: 100 })).status).toBe("running");
  });

  it("download_progress_is_measured_bytes", () => {
    const p = localModelCard.progress(ctx({ modelState: "downloading", modelDownloadedBytes: 1_000_000_000, modelTotalBytes: 4_000_000_000 }));
    expect(p.status).toBe("running");
    expect(p.pct).toBeCloseTo(0.25);
    expect(p.detail).toMatch(/1\.0 of 4\.0 GB/);
    expect(localModelCard.progress(ctx({ modelState: "downloading", modelDownloadedBytes: 5, modelTotalBytes: 0 })).pct).toBeNull();
    expect(localModelCard.progress(ctx({ modelState: "verifying" })).pct).toBeNull();
  });

  it("skipped_is_todo_and_says_chat_runs_on_the_gateway", () => {
    const p = localModelCard.progress(ctx({ modelState: "notPresent", modelSkipped: true }));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/gateway/);
  });

  it("unavailable_when_source_errors", () => {
    const p = localModelCard.progress(ctx({ modelState: "error", modelError: "disk full" }));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/disk full/);
  });

  it("revert_check_source_removed_reads_unavailable", () => {
    const s = { ...freshState("p1") } as Partial<AppState>;
    delete s.modelState;
    expect(localModelCard.progress({ s: s as AppState, slices: {}, now: 1 }).status).toBe("unavailable");
  });

  it("opens_models", () => {
    expect(localModelCard.action).toMatchObject({ kind: "route", route: "store/models" });
  });
});
