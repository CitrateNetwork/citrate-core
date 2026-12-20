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

/** L6-WP17b: one delivery in the log (core `webhooks::deliver::DeliveryRecord`). No body, secret or URL. */
export interface WebhookDelivery {
  id: string;
  endpointId: string;
  /** `ping` (a Test click) for now. */
  event: string;
  /** Unix seconds of the first attempt. */
  at: number;
  /** Posts made; 0 when the delivery was refused before any (for example the name now points inside). */
  attempts: number;
  ok: boolean;
  status: number | null;
  error: string | null;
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

/** Why the signed section of the catalog is not shown (core `mcp_catalog::CatalogRefusal`). */
export interface CatalogRefusal {
  code: string;
  message: string;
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

/** What `mcp_catalog_list` returns (core `mcp_catalog::McpCatalogView`). */
export interface McpCatalogView {
  /** `pinned`: the brand list compiled into the app. `subregistry`: a verified signed document
   *  merged with it. */
  source: "pinned" | "subregistry";
  signed: boolean;
  refused: CatalogRefusal | null;
  sequence: number | null;
  /** Shown beside a signed view (the copy saved on this computer, and why). */
  notice: string | null;
  /** Why the installed flags are unknown; `null` when the saved servers were read. */
  installedUnavailable: string | null;
  entries: McpCatalogEntry[];
}

/** L6-WP18: how an ACP agent signs in (core `agent_signin::Method`). */
export type AgentSignInMethod = "vendor_login" | "node_proxy_key" | "oauth";

/** One agent's sign-in record (core `agent_signin::AgentSignInView`). It never holds a credential. */
export interface AgentSignInView {
  /** The agent id in `release/agents.lock.json` (`codex`, `claude`, `gemini`, `goose`, `grok`, `muse`). */
  agentId: string;
  vendor: "openai" | "anthropic" | "gemini" | "xai" | "meta" | "multi";
  methods: AgentSignInMethod[];
  /** Methods the vendor has that Core does not offer for this agent, with the reason. */
  unsupported: { method: AgentSignInMethod; reason: string }[];
  active: AgentSignInMethod | null;
  credentialLocation: "os_keychain" | "app_data_vendor_file" | "none";
  status: "signed_in" | "signed_out" | "needs_review" | "unsupported";
  note: string | null;
}

/** One connection the member can make (core `lanes::l6::connectors::ConnectorView`, lanes/L6
 *  section 3.4). It never carries a token. */
export interface ConnectorView {
  /** `native:<service>` (GitHub, Google, Notion, Hugging Face over OAuth) or `mcp:<connectorId>`
   *  (a saved remote MCP server whose sign-in names its URL). */
  id: string;
  name: string;
  kind: "native" | "remote_mcp";
  trust: TrustBadge;
  connected: boolean;
  scope: string | null;
  /** Unix seconds. */
  connectedAt: number | null;
  /** Live only when L1's MCP gateway reports this connection's tools are offered to the agent. */
  agentTools: { live: boolean; count: number; reason: string | null };
  clientMode: "public_pkce" | "cimd" | "dcr" | "relay" | null;
  configured: boolean;
  notConfiguredReason: string | null;
  /** A remote MCP row whose sign-in expired or was refused and cannot be refreshed: core asked the
   *  member to reconnect (`l6:connector-auth-required`) for this record. Native rows: false. */
  authRequired: boolean;
  /** L6-WP20b: where the row stands (core `sign_in::state_of`). `connecting`, `revoked` and
   *  `error` are what this run of the app saw; after a restart such a row reads `not_connected`.
   *  `connected` says a sign-in is sealed; whether the agent can use it is `agentTools`. */
  state: ConnectorState;
  /** Why the row is in `error` or `needs_reconsent`, in the flow's own words; null otherwise. */
  stateReason: string | null;
  /** L0-WP09p: the saved MCP server behind a remote row (core `connectors::ServerRef`): its name
   *  in `mcp-servers.json`, whether it is turned on under a review that still matches, and its
   *  switch for tools that change things. `toolsChanged`: the server lists a tool now that is
   *  not one the member reviewed (added or changed since); that tool is held back from every
   *  agent until the member reviews again. Null for a native row and for an offered server that
   *  is not saved yet. Never a URL or a token. */
  server?: { name: string; enabled: boolean; allowWriteTools: boolean; toolsChanged?: boolean } | null;
}

/** The states of a connection row (core `lanes::l6::sign_in::State`). */
export type ConnectorState = "not_connected" | "connecting" | "connected" | "needs_reconsent" | "revoked" | "error";

/** What `connector_health` returns (core `lanes::l6::connectors::ConnectorHealth`). */
export interface ConnectorHealth {
  id: string;
  ok: boolean;
  /** Unix seconds. */
  checkedAt: number;
  latencyMs: number | null;
  error: string | null;
  /** Unix seconds: when the sealed access token says it expires (not a promise of renewal). */
  tokenExpiresAt: number | null;
}

export interface McpCatalogDomain {
  /** `connectors_list`. Data source: the custody vault slots `connection-<service>` and
   *  `connection-mcp-<connectorId>` (scope and time only), `mcp-servers.json`, the compiled provider
   *  registry and brand rows, and L1's MCP gateway report (absent in this build). */
  connectorsList(): Promise<ConnectorView[]>;
  /** `connector_revoke { connectorId }`: revoked at the provider where it supports that, removed
   *  from this computer whatever the answer. Resolves with the row after; rejects with what
   *  happened when the provider did not confirm (the sign-in is gone either way). */
  connectorRevoke(connectorId: string): Promise<ConnectorView>;
  /** `connector_health { connectorId }`: a remote MCP row is probed with the unauthenticated MCP
   *  probe (no token is sent) and carries its access token's stated expiry. A native row is
   *  refused: it is not checked with its provider from here. */
  connectorHealth(connectorId: string): Promise<ConnectorHealth>;
  /** `connector_sign_in { connectorId }`: sign in to one row of `connectorsList` in the system
   *  browser and seal the result in the vault. Takes the row id only; the endpoint is the saved
   *  server's or the one pinned in the app. Resolves with the row after; rejects with the reason
   *  (the row then reads `error` with that reason). Never returns a token or a URL.
   *  Data source: `connectors_list`'s sources, the server's own OAuth metadata, the Citrate relay
   *  for a pre-registered client, and the vault slot the sign-in is sealed in. */
  connectorSignIn(connectorId: string): Promise<ConnectorView>;
  /** The event `l6:connectors-changed { connectorId }`: a sign-in started or ended, or a row was
   *  disconnected; and the agent gateway's `l1:connector-report { connectorId }`: its background
   *  check of a remote server's tool list ended. `cb` gets the row id; read the list again.
   *  Resolves with the unsubscribe (for both). */
  onConnectorsChanged(cb: (connectorId: string) => void): Promise<() => void>;
  /** `mcp_catalog_list`. Data source: the verified brand servers compiled into the app, the
   *  signed subregistry when the catalog key is issued (refused with the reason otherwise), and
   *  the saved MCP servers for the installed flag. */
  mcpCatalogList(): Promise<McpCatalogView>;
  /** `agent_signin_list`. Data source: core's method table, keychain presence of the vendor key
   *  (never its value), vendor sign-in file presence in each agent's home, and the records file. */
  agentSigninList(): Promise<AgentSignInView[]>;
  /** `agent_signin_start { agentId, method }`: records the method. Rejects with the reason for a
   *  method that is not offered or a key that is missing. */
  agentSigninStart(agentId: string, method: AgentSignInMethod): Promise<AgentSignInView>;
  /** `agent_signin_remove { agentId }`: signs the agent out (its routes revoked, its own home
   *  emptied); the keychain is not touched. */
  agentSigninRemove(agentId: string): Promise<AgentSignInView>;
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
  /** `webhook_test`: sends one signed `ping` to the endpoint now and logs it. Data source: the
   *  saved endpoint, its keychain secret and the endpoint's answer (docs/WEBHOOKS.md). */
  webhookTest(id: string): Promise<WebhookDelivery>;
  /** `webhook_deliveries`: the delivery log, newest first, at most 50
   *  (`<app local data>/webhooks/deliveries.json`). */
  webhookDeliveries(): Promise<WebhookDelivery[]>;
}
