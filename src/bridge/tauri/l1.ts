// L1 bridge impl, TAURI: `bridge.acp` in the desktop app (src/bridge/lanes/l1.ts). Each member
// L1 adds here invokes one registered L1 command (src-tauri/src/commands/l1.rs) through
// `./invoke`.
import type { AcpDomain, AgentHomeStatus, ServingWindow, WorkspaceStatus } from "../lanes/l1";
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
  servingWindow() {
    return invoke<ServingWindow>("hermes_serving_window");
  },
  avatarSave(dataBase64) {
    return invoke<string>("agent_avatar_save", { dataBase64 });
  },
  avatarRead(sha256) {
    return invoke<string>("agent_avatar_read", { sha256 });
  },
};
