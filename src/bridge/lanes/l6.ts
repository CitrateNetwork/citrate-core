// L6 bridge namespace `bridge.mcpCatalog` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// the signed MCP mirror, installs and the gateway policy. L6 owns this file and its two impls, src/bridge/tauri/l6.ts and
// src/bridge/sim/l6.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// It starts with no members. Each member L6 adds names its data source (Rule 7) and lands with
// both impls: the tauri one invokes a registered L6 command, the sim one answers honestly or throws
// `Unavailable` (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
/** L6-WP17a: an event a webhook endpoint asks for (core `webhooks::store::WebhookEvent`). */
export type WebhookEvent = "ceremony_outcome" | "node_state" | "cluster_health";

/** One saved webhook endpoint. It never carries the signing secret. */
export interface WebhookView {
  id: string;
  url: string;
  events: WebhookEvent[];
  /** Unix seconds. */
  createdAt: number;
}

/** What `webhook_add` returns: the endpoint and its signing secret, shown to the member once. */
export interface WebhookAdded {
  endpoint: WebhookView;
  secretOnce: string;
}

export interface McpCatalogDomain {
  /** `webhooks_list`. Data source: `<app local data>/webhooks/endpoints.json` (docs/WEBHOOKS.md). */
  webhooksList(): Promise<WebhookView[]>;
  /** `webhook_add`: saves the endpoint and keeps a new signing secret in the OS keychain
   *  (`webhook-secret:<id>`); the result is the only time the secret is returned. Rejects with the
   *  reason for a URL that is not https or points at this computer, a link-local or a metadata
   *  address. */
  webhookAdd(url: string, events: WebhookEvent[]): Promise<WebhookAdded>;
  /** `webhook_remove`: removes the endpoint and its keychain item; resolves with those left. */
  webhookRemove(id: string): Promise<WebhookView[]>;
}
