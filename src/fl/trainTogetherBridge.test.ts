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

  it("tauri plan/apply/withdraw invoke the one-consent commands with core's argument names", async () => {
    const { invoke } = await import("../bridge/tauri/invoke");
    const { tauriTrainTogether } = await import("../bridge/tauri/l8");
    const choice = { roundId: "0x" + "11".repeat(32), data: { kind: "conversations" as const, max: 50 }, share: "light" as const };
    await tauriTrainTogether.plan(choice);
    expect(invoke).toHaveBeenCalledWith("fl_together_plan", { choice });
    await tauriTrainTogether.apply("0x" + "ab".repeat(32));
    expect(invoke).toHaveBeenCalledWith("fl_together_consent_apply", { consentHash: "0x" + "ab".repeat(32) });
    await tauriTrainTogether.withdraw(choice.roundId);
    expect(invoke).toHaveBeenCalledWith("fl_together_withdraw", { roundId: choice.roundId });
  });

  it("sim plan/apply/withdraw are Unavailable, never an invented card or receipt", async () => {
    const { simTrainTogether, NO_CONSENT_STORE_IN_PREVIEW } = await import("../bridge/sim/l8");
    const { isUnavailable } = await import("../bridge/types");
    const s = simTrainTogether({} as never);
    for (const p of [s.plan({ roundId: "r", data: { kind: "conversations", max: 1 }, share: "full" }), s.apply("h"), s.withdraw("r")]) {
      const err = await p.catch((e: unknown) => e);
      expect(isUnavailable(err)).toBe(true);
      expect(String(err)).toContain(NO_CONSENT_STORE_IN_PREVIEW);
    }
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

  it("tauri enrollment members invoke the L8-WP05 commands with core's argument names", async () => {
    const { invoke } = await import("../bridge/tauri/invoke");
    const { tauriTrainTogether } = await import("../bridge/tauri/l8");
    const mock = vi.mocked(invoke);
    mock.mockClear();
    await tauriTrainTogether.workerKeyStatus();
    await tauriTrainTogether.workerKeyCreate();
    await tauriTrainTogether.workerBindingRequest("0xabc");
    await tauriTrainTogether.workerJoinRequest({ chainId: 40204, ledger: "0xl", clusterId: "0xc", label: "Mac", wallet: "0xw", bindingSignature: "0xs" });
    expect(mock.mock.calls).toEqual([
      ["fl_worker_key_status"],
      ["fl_worker_key_create"],
      ["fl_worker_binding_request", { wallet: "0xabc" }],
      ["fl_worker_join_request", { chainId: 40204, ledger: "0xl", clusterId: "0xc", label: "Mac", wallet: "0xw", bindingSignature: "0xs" }],
    ]);
  });

  it("sim enrollment members are Unavailable and name why, never an invented key", async () => {
    const { simTrainTogether, NO_WORKER_KEY_IN_PREVIEW } = await import("../bridge/sim/l8");
    const { isUnavailable } = await import("../bridge/types");
    const sim = simTrainTogether({} as never);
    const calls = [sim.workerKeyStatus(), sim.workerKeyCreate(), sim.workerBindingRequest("0xabc"), sim.workerJoinRequest({ chainId: 1, ledger: "", clusterId: "", label: "", wallet: "", bindingSignature: "" })];
    for (const c of calls) {
      const err = await c.catch((e: unknown) => e);
      expect(isUnavailable(err)).toBe(true);
      expect(String(err)).toContain(NO_WORKER_KEY_IN_PREVIEW);
    }
  });
});
