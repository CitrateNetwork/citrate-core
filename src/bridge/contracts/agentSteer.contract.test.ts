// #691 bridge contract: a steer for the running Hermes turn, and the run id a send returns.
// Rust side: `hermes::hermes_session_steer`, `hermes::hermes_session_send`.
import { describe, it, expect, vi } from "vitest";
import { bridge } from "../index";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
import { tauriAgentHarness } from "../tauri/agent";
import { tauriAcp } from "../tauri/l1";

describe("#691 bridge contract: steering the running turn", () => {
  it("invokes hermes_session_steer with the session, its run and the text", async () => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValueOnce(2);
    expect(await tauriAcp.sessionSteer("s1-ab", "t-3", "also skip Fridays")).toBe(2);
    expect(invokeMock).toHaveBeenCalledWith("hermes_session_steer", { id: "s1-ab", runId: "t-3", text: "also skip Fridays" });
  });

  it("a send resolves with the run id the sidecar named, or null from an older one", async () => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValueOnce("t-4").mockResolvedValueOnce(null).mockResolvedValueOnce(undefined);
    expect(await tauriAgentHarness.sessionSend("s1-ab", "hi")).toBe("t-4");
    expect(await tauriAgentHarness.sessionSend("s1-ab", "hi")).toBeNull();
    expect(await tauriAgentHarness.sessionSend("s1-ab", "hi")).toBeNull();
    expect(invokeMock).toHaveBeenCalledWith("hermes_session_send", { id: "s1-ab", text: "hi" });
  });

  it("sim is honest (Rule 1): there is no running turn to steer outside the desktop app", async () => {
    expect(typeof bridge.acp.sessionSteer).toBe("function");
    if (bridge.mode !== "sim") return;
    await expect(bridge.acp.sessionSteer("s1-ab", "t-1", "x")).rejects.toThrow(/unavailable/);
  });
});

describe("#691 bridge contract: a branch opens its session with its earlier turns", () => {
  it("invokes the local or the cloud open with the history and the sessions it came from", async () => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue("s9");
    const history = [{ role: "user" as const, content: "Network status" }];
    expect(await tauriAcp.sessionOpenBranch(false, "sys", "[]", { persona: "builder" }, history, ["s1-ab"])).toBe("s9");
    await tauriAcp.sessionOpenBranch(true, "sys", "[]", null, history, []);
    expect(invokeMock.mock.calls).toEqual([
      ["hermes_session_open", { systemPrompt: "sys", toolsJson: "[]", persona: "builder", history, branchOf: ["s1-ab"] }],
      ["hermes_session_open_cloud", { systemPrompt: "sys", toolsJson: "[]", history, branchOf: [] }],
    ]);
  });
});
