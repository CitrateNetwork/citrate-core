// L1 bridge namespace `bridge.acp` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// ACP agent sessions, the harness list and worktrees. L1 owns this file and its two impls, src/bridge/tauri/l1.ts and
// src/bridge/sim/l1.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// It starts with no members. Each member L1 adds names its data source (Rule 7) and lands with
// both impls: the tauri one invokes a registered L1 command, the sim one answers honestly or throws
// `Unavailable` (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { SessionPersonaChoice } from "../domains/agentHarness";

/** #691 (#693 review): one earlier message of a branched conversation, opened as session history
 *  (never the system prompt). Core and the sidecar accept only these two roles, bounded. */
export interface SessionSeedTurn {
  role: "user" | "assistant";
  content: string;
}

/** One ACP agent's private home (`<app data>/agents/<id>/home`), as core reports it. Metadata
 *  only: core never reads an agent's login files. */
export interface AgentHomeStatus {
  id: string;
  homeExists: boolean;
  /** Whether the agent's own sign-in file is present; `null` when core does not offer the
   *  agent's own sign-in (it signs in through the Citrate proxy, or needs none). */
  ownLoginPresent: boolean | null;
  ownLoginOffered: boolean;
  /** After a sign-out: what closing each of the agent's session worktrees did (absent when none
   *  was closed). A kept worktree names the branch that holds the work. */
  worktrees?: AgentWorktreeClose[];
}

/** What closing one session's worktree did (Rust `agent_runtime_ipc::WorktreeClose`). */
export interface AgentWorktreeClose {
  session: string;
  outcome:
    | { kind: "removed" }
    | { kind: "kept"; branch: string; path: string; reason: string }
    | { kind: "failed"; error: string };
}

/** L1-WP21c: the default workspace folder (`~/Citrate Workspace`), from Rust
 *  `lanes::l1::workspace_status::WorkspaceStatus`. */
export interface WorkspaceStatus {
  path: string;
  /** A live read grant and a live write grant name exactly this folder. */
  granted: boolean;
  /** A new install whose first run granted the folder: the terminal default is on. False on an
   *  upgrade, with no readable first-run marker, and on Windows. */
  freshDefault: boolean;
}

/** L1-WP17b `hermes_serving_window`: the local model server's context window. `ctxTokens` is
 *  null while the server is not running. */
export interface ServingWindow {
  running: boolean;
  ctxTokens: number | null;
}

/** L1-WP09/WP20b `agent_runtimes_list`: one row of the harness picker (Rust `acp_chat::RuntimeInfo`). */
export interface AgentRuntimeInfo {
  id: string;
  label: string;
  version: string;
  license: string;
  wire: string;
  vetted: string;
  delivery: string;
  acp: string;
  /** Whether a session can start with this agent in this build. */
  runnable: boolean;
  /** ACP-061: whether chat uses it over ACP without the member picking it (Rust
   *  `acp_chat::acp_by_default`: Hermes only once its ACP tool parity is proven; never another agent). */
  acpDefault: boolean;
  /** Why not, when it cannot. */
  reason: string | null;
}

/** 0.6.3 (HERMES-CODEX) `agent_session_new` `folder` / `readOnly` (Rust `acp_chat::Placement`): the
 *  session works in `folder`, which core checks against the member's active folder grants (for
 *  writing too unless `readOnly`); a read-only session launches at HIC-1 at most and core refuses
 *  its write asks. */
export interface AcpPlacement {
  folder: string;
  readOnly: boolean;
}

/** L1-WP09 `agent_session_new`: the session core started (Rust `acp_chat::SessionOpened`). */
export interface AcpSessionOpened {
  sessionId: string;
  runtimeId: string;
  model: string;
  cloud: boolean;
  workPath: string;
  branch: string | null;
  workReason: string | null;
  /** 0.6.4: core's one plain line on how the agent was started, when it differs from the level. */
  notice?: string | null;
}

/** One ACP session event (Rust `citrate_acp_host::events::AgentEvent`): `kind` is message_chunk,
 *  thought_chunk, tool_call, tool_call_update, plan, mode, commands, permission, stopped, error,
 *  exited or update; `body` is the agent's redacted `session/update` (or the host's own record). */
export interface AcpSessionEvent {
  seq: number;
  kind: string;
  body: Record<string, unknown>;
}

/** What `agent_session_close` did (Rust `acp_chat::SessionClosed`). */
export interface AcpSessionClosed {
  closed: boolean;
  worktree: AgentWorktreeClose | null;
}

/** Mirrors Rust `connector_tools::CardDetail`. */
export interface ApprovalCardDetail {
  /** Connector, Tool, Kind, Sends to, then one row per decoded argument. */
  rows: [string, string][];
  /** The arguments as they are, when core could not decode them into rows. */
  raw: string | null;
  requiresRawAck: boolean;
}

/** Mirrors Rust `acp_permission::CardView`. */
/** L1-WP26b: one connector's "agents may read" switch (`native:<service>` or `mcp:<id>`). */
export interface ConnectorReadSwitch {
  connector: string;
  agentsMayRead: boolean;
}

export interface ApprovalCardOpen {
  cardId: string;
  sessionId: string;
  route: string;
  summary: string;
  /** When the card ends unanswered. Absent on an ACP permission card: the agent's run waits for
   *  the member with no deadline (0.6.3 AI-6, owner D6). */
  expiresAtMs?: number;
  /** When the card opened (0.6.3 AI-6). */
  openedAtMs?: number;
  detail?: ApprovalCardDetail;
}

/** Mirrors Rust `hermes_waiting::HermesWaiting` (0.6.3, AI-6 notify half). */
export interface HermesWaiting {
  sessionId: string;
  /** How many of the session's own approval cards wait for the member (1 to 99). */
  waiting: number;
}

export interface AcpDomain {
  /** `agent_runtime_auth_status`. Data source: core's app data folder (metadata only). Only an
   *  agent `release/agents.lock.json` names is accepted. */
  authStatus(id: string): Promise<AgentHomeStatus>;
  /** `agent_runtime_sign_out`: revokes the agent's proxy routes and empties its home. Data source:
   *  core's app data folder and the in-process model proxy. */
  signOut(id: string): Promise<AgentHomeStatus>;
  /** `agent_runtime_remove`: the uninstall cleanup (routes revoked, the agent's folder deleted).
   *  Resolves whether anything was removed. */
  removeAgent(id: string): Promise<boolean>;
  /** #691 `hermes_session_steer`: add the member's message to the running Hermes turn `runId` of
   *  sidecar session `id`, taken at its next step boundary. Data source: the bundled Hermes
   *  sidecar's `POST /sessions/:id/steer` (citrate-agent-runtime#109). Resolves with how many
   *  messages wait; rejects with the sidecar's status in the message ("returned 409": no running
   *  chat turn can take it; "returned 404": an older sidecar without the route). */
  sessionSteer(id: string, runId: string, text: string): Promise<number>;
  /** #691 (#693 review) `hermes_session_open` / `hermes_session_open_cloud` with `history`: open a
   *  Hermes session for a branched conversation, its earlier turns given as session history, and
   *  `branchOf` the sessions they came from (the sidecar carries their taint; empty = untraced,
   *  so the branch starts tainted). Data source: the same Rust-owned session body as the plain
   *  open (agentHarness.sessionOpen / sessionOpenCloud). Resolves with the session id. */
  sessionOpenBranch(cloud: boolean, systemPrompt: string, toolsJson: string, persona: SessionPersonaChoice | null, history: SessionSeedTurn[], branchOf: string[]): Promise<string>;
  /** L1-WP21c `workspace_default_status`, read only. Data source: the grant document
   *  (`<app data>/agent/agent-grants.json`), the member's home folder and the first-run marker of
   *  the Hermes data folder. Read by the terminal default and the upgrade checklist card. */
  workspaceStatus(): Promise<WorkspaceStatus>;
  /** 0.6.4 `workspace_default_grant`: the member confirmed Auto for safe actions on a card that
   *  names the workspace; core creates `~/Citrate Workspace` when missing and grants it for reading
   *  and writing through first run's own path (same checks, recorded). Refused with the reason
   *  (on Windows always: grant a folder in Settings). Resolves with the status after the grant.
   *  Data source: the member's home folder, the folder on disk and the grant document. */
  workspaceGrant(): Promise<WorkspaceStatus>;
  /** L1-WP17b `hermes_serving_window`. Data source: the running llama-server's plan in core
   *  (`ServeState::ctx_size`), the same window `hermes_session_open` sends as `contextTokens`. */
  servingWindow(): Promise<ServingWindow>;
  /** L1-WP20c `agent_avatar_save`: keep the member's agent picture (base64 of a PNG, JPEG or WebP,
   *  at most 1 MB; core checks it again) as `<app data>/agent/avatar/<sha256>`. Resolves with the
   *  lowercase sha256 name the profile stores. Data source: the member's own picture. */
  avatarSave(dataBase64: string): Promise<string>;
  /** L1-WP20c `agent_avatar_read`: a kept picture as a `data:` URL for an `<img>`; rejects a name
   *  that is not a sha256 or a file changed on disk. Data source: `<app data>/agent/avatar`. */
  avatarRead(sha256: string): Promise<string>;
  /** L1-WP09/WP20b `agent_runtimes_list`. Data source: `release/agents.lock.json` and whether core's
   *  bundled Hermes binary is present. */
  runtimesList(): Promise<AgentRuntimeInfo[]>;
  /** L1-WP09 `agent_session_new`: start an ACP session with `runtimeId` (only "hermes" runs in this
   *  build) on the member's cloud model (`cloud`, only while remote sends are allowed) or core's
   *  local model, in its own worktree of the granted workspace when `worktree`. Data source: the
   *  agent process's ACP stdio through core's host. `tools` (ACP-061, Hermes only): the chat's tool
   *  list (`annotatedAgentTools()`), offered to the agent as `chat__*` tools of core's MCP gateway.
   *  `place` (0.6.3, Hermes's `codex_task`): a granted folder and read-only, checked by core. */
  sessionNew(runtimeId: string, systemPrompt: string, cloud: boolean, worktree: boolean, tools?: unknown[] | null, place?: AcpPlacement): Promise<AcpSessionOpened>;
  /** L1-WP09 `agent_session_prompt`: one member turn; resolves with its stop reason. */
  sessionPrompt(sessionId: string, text: string): Promise<{ stopReason: string }>;
  /** L1-WP09 `agent_session_cancel`: Stop the running turn. */
  sessionCancel(sessionId: string): Promise<void>;
  /** L1-WP09 `agent_session_events`: the events after `after` (long-poll up to `waitMs`). */
  sessionEvents(sessionId: string, after: number, waitMs: number): Promise<{ events: AcpSessionEvent[]; lastSeq: number }>;
  /** L1-WP09 `agent_session_close`: stop the agent, revoke its route, close its worktree. */
  sessionClose(sessionId: string): Promise<AcpSessionClosed>;
  /** L1-WP06 `acp_permission_decide`: the member's answer to an approval card. Data source: core's
   *  open card list (an unknown, decided or expired card is refused). */
  permissionDecide(cardId: string, allow: boolean, rawAck?: boolean): Promise<void>;
  /** L1-WP26a `acp_permission_cards`: the open approval cards. A gateway tool card carries
   *  `detail` (the decoded call, or its raw arguments with `requiresRawAck`). Data source: core's
   *  in-memory card list. */
  permissionCards(): Promise<ApprovalCardOpen[]>;
  /** 0.6.3 (AI-6 notify half) `hermes_sessions_waiting`: the Hermes sessions whose approval cards
   *  (action, command and MCP cards) wait for the member. Data source: the bundled Hermes
   *  sidecar's `GET /sessions` (`waitingForMember`, citrate-agent-runtime #166). Empty when the
   *  sidecar is not running or is older than #166; rejects when a running sidecar errors. */
  hermesWaiting(): Promise<HermesWaiting[]>;
  /** L1-WP26a: called when core opens an approval card (`hic://approval-requested`). Resolves
   *  with the unsubscribe. */
  onApprovalRequested(cb: () => void): Promise<() => void>;
  /** L1-WP26a `gateway_connector_tools`: the connector tools the built-in agent may call in chat
   *  `sessionId`, as MCP tool entries. Data source: core's native catalog and each enabled remote
   *  MCP server's own tool list. */
  connectorTools(sessionId: string): Promise<unknown[]>;
  /** L1-WP26a `gateway_connector_call`: run one connector tool through core's gateway path (HIC
   *  decision, approval card, audit line). Resolves with an MCP tool result whose text is
   *  untrusted outside content. Data source: the provider's API through core; no token reaches
   *  the webview. */
  connectorCall(sessionId: string, name: string, args: unknown): Promise<unknown>;
  /** L1-WP26b `gateway_connector_reads`: the member's "agents may read" switch for every
   *  connector the gateway could serve. A connection that existed before this build first ran
   *  starts off. Data source: core's `connector-reads.json` in the app's agent folder. */
  connectorReads(): Promise<ConnectorReadSwitch[]>;
  /** L1-WP26b `gateway_connector_read_set`: the member turns "agents may read" on or off for one
   *  connector. Data source: the same file, written by core only. */
  setConnectorRead(connector: string, on: boolean): Promise<void>;
  /** ACP-061 `agent_session_tool_result`: the chat's answer to a `core_tool_call` event (status
   *  ok, denied or error). Data source: the chat tool run in this app; core refuses a call that is
   *  not waiting (answered, timed out or never made). */
  sessionToolResult(sessionId: string, callId: string, status: "ok" | "denied" | "error", content: string): Promise<void>;
}
