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

/** L6-WP07/WP09: how far an MCP catalog or search row is vouched for (core `mcp_catalog::TrustBadge`). */
export type TrustBadge = "verified_brand" | "curated" | "registry_unreviewed" | "member_added";

/** One Marketplace MCP row (core `mcp_catalog::McpCatalogEntry`). */
export interface McpCatalogEntry {
  entryId: string;
  name: string;
  summary: string;
  publisher: string;
  trust: TrustBadge;
  remoteUrl: string | null;
  packages: { registryType: "npm" | "pypi" | "oci"; identifier: string; version: string }[];
  /** `oauth`, `none`, or `unknown` when nothing reviewed says. */
  auth: string;
  /** `null` when it cannot be told (package rows, or the saved servers could not be read). */
  installed: boolean | null;
  reviewedAt: string | null;
  sourceUrl: string;
  registration: string;
  writeToolsDefault: boolean;
}

/** What `mcp_registry_search` returns: one page of the official MCP Registry. */
export interface RegistrySearchView {
  entries: McpCatalogEntry[];
  nextCursor: string | null;
  source: "registry.modelcontextprotocol.io";
}

/** L6-WP10: why an install call did not go ahead. `code` is `disabled`, `not_listed`,
 *  `already_installed`, `install_failed`, `invalid`, `stage_expired`, `changed` or `use_editor`. */
export interface McpInstallRefusal {
  code: string;
  message: string;
}

/** Exactly one of `ok` / `refused` (core `store_catalog::Outcome`). */
export interface McpInstallOutcome<T> {
  ok?: T;
  refused?: McpInstallRefusal;
}

/** The install sheet (core `mcp_catalog::install::McpInstallStaged`). */
export interface McpInstallStaged {
  stageId: string;
  entry: McpCatalogEntry;
  serverName: string;
  url: string;
  connectorId: string | null;
  /** Why the saved server cannot be checked yet (one that signs in waits for the agent gateway). */
  reviewNote: string | null;
  /** Unix seconds. */
  expiresAt: number;
}

/** The saved server (core `mcp_servers::ServerView`): always turned off and needing review. */
export interface McpInstalledServer {
  name: string;
  transport: "stdio" | "http";
  command: string | null;
  args: string[];
  cwd: string | null;
  url: string | null;
  env: { key: string; masked: string }[];
  allowWriteTools: boolean;
  enabled: boolean;
  needsReview: boolean;
}

export interface McpCatalogDomain {
  /** `mcp_install_stage`. Data source: the Marketplace catalog (pinned brand list and signed
   *  subregistry) and the saved MCP servers. Saves nothing and runs nothing. */
  installStage(entryId: string): Promise<McpInstallOutcome<McpInstallStaged>>;
  /** `mcp_install_approve`: the member approved the sheet. Saves the remote server turned off for
   *  the existing review; runs nothing. A package server is refused at stage with `use_editor`. */
  installApprove(stageId: string): Promise<McpInstallOutcome<McpInstalledServer>>;
  /** `mcp_registry_search`. Data source: the live official MCP Registry listing
   *  (`registry.modelcontextprotocol.io/v0.1/servers`), badged against `mcp_catalog_list`. Lists
   *  only; nothing is installed or run. Rejects with member copy when the registry is unreachable. */
  registrySearch(q: string, cursor?: string): Promise<RegistrySearchView>;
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
