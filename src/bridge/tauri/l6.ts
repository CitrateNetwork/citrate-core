// L6 bridge impl, TAURI: `bridge.mcpCatalog` in the desktop app (src/bridge/lanes/l6.ts). Each member
// L6 adds here invokes one registered L6 command (src-tauri/src/commands/l6.rs) through
// `./invoke`.
import type {
  AgentSignInView,
  ConnectorHealth,
  ConnectorView,
  McpCatalogDomain,
  McpCatalogView,
  McpInstallOutcome,
  McpInstallStaged,
  McpInstalledServer,
  RegistrySearchView,
  WebhookAdded,
  WebhookDelivery,
  WebhookView,
} from "../lanes/l6";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "./invoke";

/** The event core emits when a connection row changed (core `sign_in::CHANGED_EVENT`). */
export const CONNECTORS_CHANGED_EVENT = "l6:connectors-changed";

/** Only `{ connectorId: string }` is a notice; anything else is dropped. */
export function changedId(p: unknown): string | null {
  if (typeof p !== "object" || p === null) return null;
  const id = (p as { connectorId?: unknown }).connectorId;
  return typeof id === "string" && id.length > 0 ? id : null;
}

export const tauriMcpCatalog: McpCatalogDomain = {
  connectorsList() {
    return invoke<ConnectorView[]>("connectors_list");
  },
  connectorRevoke(connectorId) {
    return invoke<ConnectorView>("connector_revoke", { connectorId });
  },
  connectorHealth(connectorId) {
    return invoke<ConnectorHealth>("connector_health", { connectorId });
  },
  connectorSignIn(connectorId) {
    return invoke<ConnectorView>("connector_sign_in", { connectorId });
  },
  onConnectorsChanged(cb) {
    return listen<unknown>(CONNECTORS_CHANGED_EVENT, (ev) => {
      const id = changedId(ev.payload);
      if (id) cb(id);
    });
  },
  installStage(entryId) {
    return invoke<McpInstallOutcome<McpInstallStaged>>("mcp_install_stage", { entryId });
  },
  installApprove(stageId) {
    return invoke<McpInstallOutcome<McpInstalledServer>>("mcp_install_approve", { stageId });
  },
  mcpCatalogList() {
    return invoke<McpCatalogView>("mcp_catalog_list");
  },
  agentSigninList() {
    return invoke<AgentSignInView[]>("agent_signin_list");
  },
  agentSigninStart(agentId, method) {
    return invoke<AgentSignInView>("agent_signin_start", { agentId, method });
  },
  agentSigninRemove(agentId) {
    return invoke<AgentSignInView>("agent_signin_remove", { agentId });
  },
  registrySearch(q, cursor) {
    return invoke<RegistrySearchView>("mcp_registry_search", { q, cursor: cursor ?? null });
  },
  webhooksList() {
    return invoke<WebhookView[]>("webhooks_list");
  },
  webhookAdd(url, events) {
    return invoke<WebhookAdded>("webhook_add", { url, events });
  },
  webhookRemove(id) {
    return invoke<WebhookView[]>("webhook_remove", { id });
  },
  webhookTest(id) {
    return invoke<WebhookDelivery>("webhook_test", { id });
  },
  webhookDeliveries() {
    return invoke<WebhookDelivery[]>("webhook_deliveries");
  },
};
