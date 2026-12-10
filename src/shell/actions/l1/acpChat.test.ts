// L1-WP09: when a conversation runs over ACP, and when it falls back (fallback_order_acp_http_local:
// null here keeps the store's existing order, the HTTP sidecar loop and then its fallbacks).
import { describe, it, expect } from "vitest";
import { chooseAcpProvider, openedNotice, type AcpChoiceDeps } from "./acpChat";
import type { AgentRuntimeInfo } from "../../../bridge/lanes/l1";
import type { AcpSessionApi } from "../../../agent/acpProvider";

const hermesRow: AgentRuntimeInfo = {
  id: "hermes", label: "Hermes", version: "4e0f6f91", license: "Apache-2.0", wire: "chat", vetted: "vetting",
  delivery: "bundled", acp: "supported", runnable: true, reason: null,
};
const codexRow: AgentRuntimeInfo = { ...hermesRow, id: "codex", label: "Codex", delivery: "signed_component", runnable: false, reason: "Codex: not installable in this build" };

const unusedApi = new Proxy({}, { get: () => () => Promise.reject(new Error("not called")) }) as AcpSessionApi;

function deps(over: Partial<AcpChoiceDeps> = {}): AcpChoiceDeps {
  return {
    enabled: true,
    desktop: true,
    harness: "hermes",
    agentName: () => "Agent",
    cloud: false,
    systemPrompt: () => "sys",
    runtimesList: async () => [hermesRow, codexRow],
    api: unusedApi,
    ...over,
  };
}

describe("L1-WP09 provider choice", () => {
  it("Hermes over ACP when the flag is on and core lists Hermes as runnable", async () => {
    const c = await chooseAcpProvider(deps());
    expect(c?.provider.kind).toBe("acp");
    expect(c?.provider.label).toBe("Agent · Hermes over ACP · local model");
    expect(c?.key).toBe(JSON.stringify({ acp: "hermes", cloud: false }));
  });

  it("the cloud choice is part of the key, so switching it opens a new session", async () => {
    const local = await chooseAcpProvider(deps());
    const cloud = await chooseAcpProvider(deps({ cloud: true }));
    expect(local?.key).not.toBe(cloud?.key);
    expect(cloud?.provider.label).toContain("cloud model");
  });

  it("fallback_order_acp_http_local: flag off, web preview, unreadable list, or a harness core cannot run all fall back", async () => {
    expect(await chooseAcpProvider(deps({ enabled: false }))).toBeNull();
    expect(await chooseAcpProvider(deps({ desktop: false }))).toBeNull();
    expect(await chooseAcpProvider(deps({ runtimesList: async () => { throw new Error("unavailable"); } }))).toBeNull();
    expect(await chooseAcpProvider(deps({ harness: "codex" }))).toBeNull();
    expect(await chooseAcpProvider(deps({ runtimesList: async () => [{ ...hermesRow, runnable: false, reason: "missing" }] }))).toBeNull();
    expect(await chooseAcpProvider(deps({ harness: "nope" }))).toBeNull();
  });

  it("the opened notice says where the agent works", () => {
    const base = { sessionId: "hermes:1", runtimeId: "hermes", model: "qwen.gguf", cloud: false, workPath: "/w/.citrate/worktrees/1", branch: "agent/hermes/1", workReason: null };
    expect(openedNotice("Juniper", base)).toBe("Juniper (hermes over ACP, local model qwen.gguf) works in its own worktree on agent/hermes/1.");
    expect(openedNotice("Juniper", { ...base, branch: null, workPath: "/home/agent", workReason: "no granted workspace" })).toContain("/home/agent (no granted workspace)");
  });
});
