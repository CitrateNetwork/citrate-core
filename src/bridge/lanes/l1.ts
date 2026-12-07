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
}
