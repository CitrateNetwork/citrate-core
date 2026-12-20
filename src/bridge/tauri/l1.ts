// L1 bridge impl, TAURI: `bridge.acp` in the desktop app (src/bridge/lanes/l1.ts). Each member
// L1 adds here invokes one registered L1 command (src-tauri/src/commands/l1.rs) through
// `./invoke`.
import type { AcpDomain, ApprovalCardOpen, AcpSessionClosed, ConnectorReadSwitch, AcpSessionEvent, AcpSessionOpened, AgentHomeStatus, AgentRuntimeInfo, HermesWaiting, ServingWindow, WorkspaceStatus } from "../lanes/l1";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "./invoke";

export const tauriAcp: AcpDomain = {
  authStatus(id) {
    return invoke<AgentHomeStatus>("agent_runtime_auth_status", { id });
  },
  signOut(id) {
    return invoke<AgentHomeStatus>("agent_runtime_sign_out", { id });
  },
  removeAgent(id) {
    return invoke<boolean>("agent_runtime_remove", { id });
  },
  sessionSteer(id, runId, text) {
    return invoke<number>("hermes_session_steer", { id, runId, text });
  },
  sessionOpenBranch(cloud, systemPrompt, toolsJson, persona, history, branchOf) {
    // The persona travels as for a plain open (HUP-S3.3); core checks the history and its parents.
    const extra = persona ? ("persona" in persona ? { persona: persona.persona } : { customPersona: persona.customPersona }) : {};
    return invoke<string>(cloud ? "hermes_session_open_cloud" : "hermes_session_open", { systemPrompt, toolsJson, ...extra, history, branchOf });
  },
  workspaceStatus() {
    return invoke<WorkspaceStatus>("workspace_default_status");
  },
  workspaceGrant() {
    return invoke<WorkspaceStatus>("workspace_default_grant");
  },
  servingWindow() {
    return invoke<ServingWindow>("hermes_serving_window");
  },
  avatarSave(dataBase64) {
    return invoke<string>("agent_avatar_save", { dataBase64 });
  },
  avatarRead(sha256) {
    return invoke<string>("agent_avatar_read", { sha256 });
  },
  runtimesList() {
    return invoke<AgentRuntimeInfo[]>("agent_runtimes_list");
  },
  sessionNew(runtimeId, systemPrompt, cloud, worktree, tools, place) {
    // 0.6.3: a task's folder and read-only travel only when given; core checks the folder's grant.
    const extra = place ? { folder: place.folder, readOnly: place.readOnly } : {};
    return invoke<AcpSessionOpened>("agent_session_new", { runtimeId, systemPrompt, cloud, worktree, tools: tools ?? null, ...extra });
  },
  sessionPrompt(sessionId, text) {
    return invoke<{ stopReason: string }>("agent_session_prompt", { sessionId, text });
  },
  sessionCancel(sessionId) {
    return invoke<void>("agent_session_cancel", { sessionId });
  },
  sessionEvents(sessionId, after, waitMs) {
    return invoke<{ events: AcpSessionEvent[]; lastSeq: number }>("agent_session_events", { sessionId, after, waitMs });
  },
  sessionClose(sessionId) {
    return invoke<AcpSessionClosed>("agent_session_close", { sessionId });
  },
  sessionToolResult(sessionId, callId, status, content) {
    return invoke<void>("agent_session_tool_result", { sessionId, callId, status, content });
  },
  permissionDecide(cardId, allow, rawAck) {
    return invoke<void>("acp_permission_decide", rawAck ? { cardId, allow, rawAck: true } : { cardId, allow });
  },
  permissionCards() {
    return invoke<ApprovalCardOpen[]>("acp_permission_cards");
  },
  hermesWaiting() {
    return invoke<HermesWaiting[]>("hermes_sessions_waiting");
  },
  async onApprovalRequested(cb) {
    return listen<unknown>("hic://approval-requested", () => cb());
  },
  connectorTools(sessionId) {
    return invoke<unknown[]>("gateway_connector_tools", { sessionId });
  },
  connectorCall(sessionId, name, args) {
    return invoke<unknown>("gateway_connector_call", { sessionId, name, arguments: args });
  },
  connectorReads() {
    return invoke<ConnectorReadSwitch[]>("gateway_connector_reads");
  },
  setConnectorRead(connector, on) {
    return invoke<void>("gateway_connector_read_set", { connector, on });
  },
};
