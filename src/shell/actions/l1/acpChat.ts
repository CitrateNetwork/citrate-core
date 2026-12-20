// L1-WP09: which conversations run over ACP, and the provider they run on (planset v060
// lanes/L1_AGENT_RUNTIME.md WP09 steps 2 and 3). The store's provider choice (L0, rebuildProvider)
// asks `chooseAcpProvider` first when a local or cloud model route exists; null keeps today's
// order (the HTTP sidecar loop, then the existing fallbacks), each with its own notice.
//
// ACP is used only when all hold: the ACP_CHAT build flag is on (the caller passes it), the app is
// the desktop app, the member's harness (agentProfile().harness, Hermes by default) is listed by
// core as runnable in this build (agent_runtimes_list: the lock row, its ACP support and the
// bundled binary), and the list could be read. Anything else falls back; nothing is guessed.
//
// ACP-061 (A61-3a): Hermes, the default harness, also needs core's `acpDefault` on its row, which
// core sets only once Hermes over ACP has the HTTP chat's tools (parity proven). Until then Hermes
// stays on the HTTP sidecar with its full tool set, and ACP is used when the member picks an ACP
// harness (goose, Codex), which exists only over ACP.
//
// Data source (Rule 7): core's agent_runtimes_list (release/agents.lock.json and the bundled
// binary); the session itself is core's (src/agent/acpProvider.ts).
import type { ChatProvider } from "../../../agent/harness";
import { createAcpProvider, type AcpOpened, type AcpSessionApi } from "../../../agent/acpProvider";
import type { AgentRuntimeInfo } from "../../../bridge/lanes/l1";
import { annotatedAgentTools } from "../../../agent/toolAnnotations";

/** The default harness, which runs over ACP only once core reports its tool parity. */
export const HERMES_HARNESS = "hermes";

export interface AcpChoiceDeps {
  /** The ACP_CHAT build flag (src/shell/flags.ts), read by the caller. */
  enabled: boolean;
  /** Only the desktop app has an ACP host. */
  desktop: boolean;
  /** The member's harness (agentProfile().harness). */
  harness: string;
  /** The agent's name (agentPlaceLabel()). */
  agentName: () => string;
  /** The member's cloud model through core's proxy (true) or core's local model (false). */
  cloud: boolean;
  systemPrompt: () => string;
  /** bridge.acp.runtimesList */
  runtimesList: () => Promise<AgentRuntimeInfo[]>;
  /** bridge.acp (the session members) */
  api: AcpSessionApi;
  /** Told once per new session where the agent works. */
  notice?: (text: string) => void;
  /** ACP-061: the chat's tools for a Hermes session (default: `annotatedAgentTools()`, the core
   *  and lane tools the HTTP chat offers). Other agents get none (core refuses them). */
  tools?: () => unknown[];
}

export interface AcpChoice {
  provider: ChatProvider;
  /** Same key = same provider settings: the store keeps the running session. */
  key: string;
}

/** The notice for a session that just opened: where the agent works (and on which branch). */
export function openedNotice(agent: string, o: AcpOpened): string {
  const where = o.branch ? `its own worktree on ${o.branch}` : o.workReason ? `${o.workPath} (${o.workReason})` : o.workPath;
  const line = `${agent} (${o.runtimeId} over ACP, ${o.cloud ? "cloud" : "local"} model ${o.model}) works in ${where}.`;
  // 0.6.4: core's line on why the agent starts read-only, shown as-is.
  return o.notice ? `${line} ${o.notice}` : line;
}

export async function chooseAcpProvider(d: AcpChoiceDeps): Promise<AcpChoice | null> {
  if (!d.enabled || !d.desktop) return null;
  let rows: AgentRuntimeInfo[];
  try {
    rows = await d.runtimesList();
  } catch {
    return null;
  }
  const row = rows.find((r) => r.id === d.harness && r.runnable === true);
  if (!row) return null;
  if (row.id === HERMES_HARNESS && row.acpDefault !== true) return null;
  const label = `${d.agentName()} · ${row.label} over ACP · ${d.cloud ? "cloud model" : "local model"}`;
  const provider = createAcpProvider(d.api, {
    runtimeId: row.id,
    agentName: d.agentName,
    systemPrompt: d.systemPrompt,
    cloud: d.cloud,
    worktree: true,
    label,
    onOpened: (o) => d.notice?.(openedNotice(d.agentName(), o)),
    ...(row.id === HERMES_HARNESS ? { tools: d.tools ?? (() => annotatedAgentTools()) } : {}),
  });
  return { provider, key: JSON.stringify({ acp: row.id, cloud: d.cloud }) };
}
