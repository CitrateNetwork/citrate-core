// L1-WP17 part b: the Hermes session prompt follows the local server's serving window.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { store } from "../../store";
import { AGENT_SYSTEM_PROMPT, type ChatProvider } from "../../../agent/harness";
import { compactSidecarPrompt } from "../../../agent/compactPrompt";
import { agentRuntime } from "../../slices/agentRuntime";

const provider = (kind: string): ChatProvider => ({ kind, label: kind, send: async () => ({ role: "assistant", content: "" }) }) as unknown as ChatProvider;

describe("sidecarSystemPrompt follows the serving window", () => {
  let before: ChatProvider | null;
  beforeEach(() => {
    before = store.provider;
    agentRuntime.set({ servingWindow: null });
  });
  afterEach(() => {
    store.provider = before;
    agentRuntime.set({ servingWindow: null });
  });

  it("a local Hermes session on an 8k window gets the compact prompt and trimmed snapshot", () => {
    store.provider = provider("sidecar");
    agentRuntime.set({ servingWindow: { running: true, ctxTokens: 8192 } });
    const p = store.sidecarSystemPrompt();
    expect(p).toBe(compactSidecarPrompt(store.snapshot()));
    expect(p.startsWith(AGENT_SYSTEM_PROMPT)).toBe(false);
  });

  it("an unknown window, a large one or a cloud session keeps today's prompt", () => {
    store.provider = provider("sidecar");
    expect(store.sidecarSystemPrompt().startsWith(AGENT_SYSTEM_PROMPT)).toBe(true);
    agentRuntime.set({ servingWindow: { running: true, ctxTokens: 32_768 } });
    expect(store.sidecarSystemPrompt().startsWith(AGENT_SYSTEM_PROMPT)).toBe(true);
    store.provider = provider("sidecar-cloud");
    agentRuntime.set({ servingWindow: { running: true, ctxTokens: 8192 } });
    expect(store.sidecarSystemPrompt().startsWith(AGENT_SYSTEM_PROMPT)).toBe(true);
  });
});
