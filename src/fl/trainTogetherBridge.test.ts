// L8-WP03b: bridge.trainTogether.rounds() invokes fl_together_rounds in the app and is honestly
// unavailable in the browser preview.
import { describe, expect, it, vi } from "vitest";

vi.mock("../bridge/tauri/invoke", () => ({ invoke: vi.fn(() => Promise.resolve({ state: "notPublished", reason: "r" })) }));

describe("bridge.trainTogether", () => {
  it("tauri rounds() invokes fl_together_rounds with no arguments", async () => {
    const { invoke } = await import("../bridge/tauri/invoke");
    const { tauriTrainTogether } = await import("../bridge/tauri/l8");
    await expect(tauriTrainTogether.rounds()).resolves.toEqual({ state: "notPublished", reason: "r" });
    expect(invoke).toHaveBeenCalledWith("fl_together_rounds");
  });

  it("tauri roundDetail() invokes fl_round_detail with the round id only", async () => {
    const { invoke } = await import("../bridge/tauri/invoke");
    const { tauriTrainTogether } = await import("../bridge/tauri/l8");
    await tauriTrainTogether.roundDetail("0x" + "ab".repeat(32));
    expect(invoke).toHaveBeenCalledWith("fl_round_detail", { roundId: "0x" + "ab".repeat(32) });
  });

  it("sim roundDetail() is Unavailable, never an invented round", async () => {
    const { simTrainTogether, NO_COORDINATOR_IN_PREVIEW } = await import("../bridge/sim/l8");
    const { isUnavailable } = await import("../bridge/types");
    const err = await simTrainTogether({} as never).roundDetail("0x" + "ab".repeat(32)).catch((e: unknown) => e);
    expect(isUnavailable(err)).toBe(true);
    expect(String(err)).toContain(NO_COORDINATOR_IN_PREVIEW);
  });

  it("sim rounds() is Unavailable and names why, never an invented round", async () => {
    const { simTrainTogether, NO_COORDINATOR_IN_PREVIEW } = await import("../bridge/sim/l8");
    const { isUnavailable } = await import("../bridge/types");
    const err = await simTrainTogether({} as never).rounds().catch((e: unknown) => e);
    expect(isUnavailable(err)).toBe(true);
    expect(String(err)).toContain(NO_COORDINATOR_IN_PREVIEW);
  });
});
