// L1 slice `l1.agentRuntime` (planset v060, lanes/L1_AGENT_RUNTIME.md section 3.1).
//
// L1-WP17 part b: the local model server's serving window, read from core before each send to the
// local Hermes session (`bridge.acp.servingWindow`, data source: the running llama-server's plan
// in core). The session prompt reads it synchronously when Hermes opens a session: a window of 16k
// tokens or less gets the compact prompt (src/agent/compactPrompt.ts). Unknown is null, never a
// guessed window, and null keeps today's prompt. Not persisted: a window is only true while that
// server runs.
import { createSlice } from "./createSlice";
import { registerSlice } from "./registry";
import type { ServingWindow } from "../../bridge/lanes/l1";

export interface AgentRuntimeState {
  servingWindow: ServingWindow | null;
}

export const agentRuntime = registerSlice({ id: "l1.agentRuntime", lane: "L1", slice: createSlice<AgentRuntimeState>({ servingWindow: null }) });

function valid(w: unknown): w is ServingWindow {
  if (!w || typeof w !== "object") return false;
  const { running, ctxTokens } = w as Record<string, unknown>;
  if (typeof running !== "boolean") return false;
  return ctxTokens === null || (typeof ctxTokens === "number" && Number.isInteger(ctxTokens) && ctxTokens > 0);
}

/** Read the serving window again; anything unreadable leaves it unknown. */
export async function refreshServingWindow(read: () => Promise<ServingWindow>): Promise<void> {
  let next: ServingWindow | null = null;
  try {
    const w = await read();
    if (valid(w)) next = { running: w.running, ctxTokens: w.ctxTokens };
  } catch {
    next = null;
  }
  agentRuntime.set({ servingWindow: next });
}
