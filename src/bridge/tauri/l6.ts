// L6 bridge impl, TAURI: `bridge.mcpCatalog` in the desktop app (src/bridge/lanes/l6.ts). Each member
// L6 adds here invokes one registered L6 command (src-tauri/src/commands/l6.rs) through
// `./invoke`.
import type {
  McpCatalogDomain,
  McpInstallOutcome,
  McpInstallStaged,
  McpInstalledServer,
  RegistrySearchView,
  WebhookAdded,
  WebhookView,
} from "../lanes/l6";
import { invoke } from "./invoke";

export const tauriMcpCatalog: McpCatalogDomain = {
  installStage(entryId) {
    return invoke<McpInstallOutcome<McpInstallStaged>>("mcp_install_stage", { entryId });
  },
  installApprove(stageId) {
    return invoke<McpInstallOutcome<McpInstalledServer>>("mcp_install_approve", { stageId });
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
};
