// =====================================================================
// citrate-core: what the member is told about each agent harness (0.6.2, inventory row A-02).
//
// One row of the harness picker says, in plain words, whether that agent can answer a chat on this
// computer: ready, built in (Hermes on its own service), not installed, not on Windows yet, or not
// available in this build. The verdict is core's (agent_runtimes_list: `runnable` and `reason`,
// from release/agents.lock.json, the bundled launch table and the files core found); this module
// only names it, in the member's words, and keeps core's own reason apart as a detail line.
// Nothing here decides that an agent runs: a row core reports as not runnable is never "ready".
//
// There is no "installing" state: every agent that runs in this build is bundled, and a signed
// agent download does not exist yet (the component key is not set), so no install can be in
// progress. When agent downloads land, their progress gets a state here with its own data source.
//
// Data source (Rule 7): core's agent_runtimes_list row, passed in.
// =====================================================================

/** The fields of core's row this module reads (bridge `AgentRuntimeInfo`). */
export interface HarnessAvailabilityRow {
  id: string;
  label: string;
  delivery: string;
  acp: string;
  runnable: boolean;
  acpDefault?: boolean;
  reason: string | null;
}

export type HarnessState = "ready" | "builtin" | "not_installed" | "not_on_windows" | "unavailable";

export interface HarnessAvailability {
  state: HarnessState;
  /** The short status shown beside the agent's name. */
  status: string;
  /** One sentence under the row, in the member's words: what this means for them. */
  detail: string;
  /** Core's own reason, word for word without its label prefix, shown as a separate detail line;
   *  null when the row runs or core gave none. */
  why: string | null;
}

/** The phrase core's Windows refusal carries (Rust `acp_chat::runnable`). A source test pins that
 *  acp_chat.rs still writes it, so this cannot drift from core without a red test. */
export const CORE_WINDOWS_PHRASE = "not on Windows yet";

/** The default agent, which answers through its own service on this computer in this build. */
export const HERMES_ID = "hermes";

/** What the picker says once, above the agents that act on the member's files. */
export const EXTERNAL_AGENT_SAFETY =
  "goose and Codex are in beta. Each one asks before it acts: changing a file, running a command or reaching the network waits for your approval on a card, one action at a time. Nothing is approved for you.";

/** Core's reason, word for word, without the leading "<Label>: " it writes for its own logs. */
export function plainReason(row: HarnessAvailabilityRow): string {
  const raw = (row.reason ?? "").trim();
  const lead = row.label + ": ";
  return raw.startsWith(lead) ? raw.slice(lead.length) : raw;
}

export function harnessAvailability(row: HarnessAvailabilityRow): HarnessAvailability {
  if (row.id === HERMES_ID && row.acpDefault !== true && row.runnable === true) {
    // Hermes answers through its own service in this build, not over ACP: core's `runnable` is the
    // ACP launch check, so it is not read as "Ready" here. The row names the service instead.
    return { state: "builtin", status: "Built in", detail: "Answers through its own service on this computer, with every chat tool. One Hermes conversation is open at a time; earlier ones stay in History.", why: null };
  }
  if (row.runnable === true) {
    return { state: "ready", status: "Ready", detail: "Runs on this computer in its own session and its own copy of your workspace.", why: null };
  }
  const why = plainReason(row) || null;
  if ((row.reason ?? "").includes(CORE_WINDOWS_PHRASE)) {
    return { state: "not_on_windows", status: "Not available on Windows yet", detail: "This agent does not run on Windows in this build.", why };
  }
  if (row.delivery !== "bundled") {
    return { state: "not_installed", status: "Not installed", detail: "This agent is not part of this build and cannot be installed from it yet.", why };
  }
  return { state: "unavailable", status: "Not available in this build", detail: why ? "This agent is part of this build but cannot start on this computer." : "This agent cannot start on this computer, and this build did not say why.", why };
}

/** Which agent answers a new chat. The chosen agent only when chat's provider choice would run it
 *  (`chooseAcpProvider`, src/shell/actions/l1/acpChat.ts): the ACP_CHAT flag is on, this is the
 *  desktop app, core's list was read, and core reports the chosen agent runnable. In every other
 *  case chat falls back to Hermes, so Hermes answers. Hermes chosen is Hermes either way (over ACP
 *  or its own service). `rows` null means the list could not be read. A table test in
 *  AgentIdentityChip.test.tsx holds this to the same answer as chooseAcpProvider. */
export function answeringHarness(d: { acpChat: boolean; desktop: boolean; chosen: string; rows: HarnessAvailabilityRow[] | null }): string {
  if (!d.acpChat || !d.desktop || d.rows === null) return HERMES_ID;
  const row = d.rows.find((r) => r.id === d.chosen && r.runnable === true);
  return row ? row.id : HERMES_ID;
}
