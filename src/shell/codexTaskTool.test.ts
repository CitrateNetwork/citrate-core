// 0.6.3 (HERMES-CODEX): `codex_task` through the REAL store.handleTool. The run itself is covered
// in src/agent/codexTask.test.ts; here: the call reaches its branch, it is self-gated (one card of
// its own, not the generic HIC card on top), and outside the desktop app it refuses honestly before
// any card or session.
import { describe, it, expect, vi, afterEach } from "vitest";
import { store, SELF_GATED_TOOLS } from "./store";
import { bridge } from "../bridge";
import { BRIDGE_MODE } from "../bridge/mode";
import { CODEX_TASK_TOOL_NAME } from "../agent/codexTask";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("codex_task in Hermes's tool loop", () => {
  it("is self-gated: its own task card is the one HIC decision", () => {
    expect(SELF_GATED_TOOLS.has(CODEX_TASK_TOOL_NAME)).toBe(true);
  });

  it("outside the desktop app it says why and opens no card and no session", async () => {
    expect(BRIDGE_MODE).toBe("sim");
    const sig = vi.spyOn(store, "requestSig");
    const opened = vi.spyOn(bridge.acp, "sessionNew");
    const out = await store.handleTool(
      { id: "c1", name: CODEX_TASK_TOOL_NAME, arguments: JSON.stringify({ task: "add a test", folder: "/repo" }) },
      "m1",
      () => undefined,
      { hic: "required", hicReason: "the session read untrusted content" },
    );
    expect(out).toMatch(/agent sessions are off/);
    expect(out).toMatch(/Nothing was started/);
    expect(sig).not.toHaveBeenCalled();
    expect(opened).not.toHaveBeenCalled();
  });
});
