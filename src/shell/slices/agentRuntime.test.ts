// L1-WP17 part b: the local server's serving window, read from core before each send.
import { describe, it, expect, beforeEach } from "vitest";
import { agentRuntime, refreshServingWindow } from "./agentRuntime";

describe("agentRuntime slice: serving window", () => {
  beforeEach(() => agentRuntime.set({ servingWindow: null }));

  it("starts unknown", () => {
    expect(agentRuntime.get().servingWindow).toBeNull();
  });

  it("keeps what core reports", async () => {
    await refreshServingWindow(async () => ({ running: true, ctxTokens: 8192 }));
    expect(agentRuntime.get().servingWindow).toEqual({ running: true, ctxTokens: 8192 });
    await refreshServingWindow(async () => ({ running: false, ctxTokens: null }));
    expect(agentRuntime.get().servingWindow).toEqual({ running: false, ctxTokens: null });
  });

  it("an unreadable answer is unknown, never a guessed window", async () => {
    await refreshServingWindow(async () => ({ running: true, ctxTokens: 8192 }));
    await refreshServingWindow(async () => {
      throw new Error("core unreachable");
    });
    expect(agentRuntime.get().servingWindow).toBeNull();
    await refreshServingWindow(async () => ({ running: true, ctxTokens: -1 }) as never);
    expect(agentRuntime.get().servingWindow).toBeNull();
    await refreshServingWindow(async () => ({ running: "yes", ctxTokens: 8192 }) as never);
    expect(agentRuntime.get().servingWindow).toBeNull();
  });
});
