// 0.6.3 (HERMES-CODEX, review on #1872): the exposure gate in Store.rebuildProvider. Hermes's
// session tools include `codex_task` only when the ACP_CHAT flag is on and core's agent list says
// Codex is ready; a list that fails, or a Codex that is missing or not runnable, offers none.
// Driven through the REAL rebuildProvider (the CH-1 bridge shape, sidecar up on the local model).
import { describe, it, expect, vi, beforeEach } from "vitest";

const h = {
  acpChat: true,
  rows: [] as unknown[],
  listFails: false,
  listCalls: 0,
};

vi.mock("../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    chat: {
      providerStatus: async () => [],
      inferenceState: async () => "ready",
      inferLocal: async () => "a plain local reply",
      route: async () => ({ route: "ask_first", loadError: null }),
    },
    providers: { preferredGet: async () => ({ preferred: null, loadError: null }), status: async () => [] },
    model: { serveStart: async () => {}, serveStop: async () => {} },
    agentHarness: {
      status: async () => ({ running: true, skills: 0, pendingApprovals: 0 }),
      sessionOpen: async () => "s-1",
      sessionOpenCloud: async () => "s-1",
      sessionSend: async () => {},
      sessionEvents: async () => ({ events: [], lastSeq: 0, busy: false, pendingCoreCalls: [] }),
      sessionStop: async () => {},
      sessionClose: async () => {},
      skills: async () => [],
      pendingApprovals: async () => [],
      registrySkills: async () => [],
    },
    escalation: { endpoints: async () => [] },
    acp: {
      runtimesList: async () => {
        h.listCalls++;
        if (h.listFails) throw new Error("agent_runtimes_list: core is not answering");
        return h.rows;
      },
    },
  },
}));
vi.mock("../bridge/mode", () => ({ BRIDGE_MODE: "tauri", assertSimAllowed: () => {} }));
vi.mock("./flags", async (orig) => {
  const m = await orig<typeof import("./flags")>();
  return { ...m, flag: (id: Parameters<typeof m.flag>[0]) => (id === "ACP_CHAT" ? h.acpChat : m.flag(id)) };
});

import { Store } from "./store";
import { CODEX_TASK_TOOL_NAME } from "../agent/codexTask";

const hermes = { id: "hermes", label: "Hermes", delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null };
const codex = { id: "codex", label: "Codex", delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null };

async function toolNames(): Promise<string[]> {
  const store = new Store();
  vi.spyOn(store, "toast").mockImplementation(() => {});
  store.setState({ chatMsgs: [], chatStatus: "ready", aiDefault: "gateway", hermesSidecarLoop: true });
  await store.rebuildProvider();
  expect(store.provider?.kind).toBe("sidecar");
  return store.chatToolNames();
}

beforeEach(() => {
  localStorage.clear();
  h.acpChat = true;
  h.rows = [hermes, codex];
  h.listFails = false;
  h.listCalls = 0;
});

describe("codex_task exposure in Hermes's session tools", () => {
  it("is offered when the flag is on and core lists Codex as ready", async () => {
    expect(await toolNames()).toContain(CODEX_TASK_TOOL_NAME);
  });

  it("is not offered with the ACP_CHAT flag off", async () => {
    h.acpChat = false;
    expect(await toolNames()).not.toContain(CODEX_TASK_TOOL_NAME);
  });

  it("is not offered when core's agent list fails, and the chat still opens", async () => {
    h.listFails = true;
    const names = await toolNames();
    expect(h.listCalls).toBeGreaterThan(0);
    expect(names).not.toContain(CODEX_TASK_TOOL_NAME);
    expect(names.length).toBeGreaterThan(0);
  });

  it("is not offered when Codex is not runnable or not in the list", async () => {
    h.rows = [hermes, { ...codex, runnable: false, reason: "Codex: not on Windows yet (sandbox)" }];
    expect(await toolNames()).not.toContain(CODEX_TASK_TOOL_NAME);
    h.rows = [hermes];
    expect(await toolNames()).not.toContain(CODEX_TASK_TOOL_NAME);
  });
});
