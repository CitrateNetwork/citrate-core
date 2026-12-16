// L6-WP01 (AR-E8.2, D8): whether a connection is available to the member's agent.
//
// Data source (Rule 7): the MCP gateway status report, `mcp_gateway_status` (L1 AR-E1.10, interface
// in lanes/L6 section 3.6). A connector counts as an agent tool only when that report lists a live
// server for it with at least one tool. L6-WP20c: the agent gateway is part of the app and serves
// the node's own tools, but it mounts no connection's server in this version, so for connections
// the report is: not running, no servers. The rows themselves come from core's `connectors_list`,
// which carries this report on each row (`ConnectorView.agentTools`); the words here are core's
// (`connectors::GATEWAY_NO_CONNECTIONS`, checked by a Rust test).

/** One server in the gateway report (frozen shape from L1's `mcp_gateway_status`). */
export interface GatewayServer {
  name: string;
  connectorId?: string;
  live: boolean;
  toolCount: number;
  error: string | null;
}

export interface GatewayReport {
  running: boolean;
  /** Why the gateway is not running, in member words; null while it runs. */
  reason: string | null;
  servers: GatewayServer[];
}

export const GATEWAY_NO_CONNECTIONS = "The agent gateway does not carry connections in this version, so this is not an agent tool yet.";

/** The gateway status of this build. */
export function gatewayReport(): GatewayReport {
  return { running: false, reason: GATEWAY_NO_CONNECTIONS, servers: [] };
}

export interface AgentToolState {
  live: boolean;
  reason: string | null;
}

/** Whether the connector `service` is an agent tool according to `report`. */
export function agentToolsFor(report: GatewayReport, service: string): AgentToolState {
  if (!report.running) return { live: false, reason: report.reason };
  const server = report.servers.find((s) => s.connectorId === service);
  if (!server) return { live: false, reason: "The MCP gateway reports no server for this connection." };
  if (!server.live || server.toolCount < 1) return { live: false, reason: server.error ?? "The MCP gateway reports no tools for this connection." };
  return { live: true, reason: null };
}

/** The label a signed-in row carries. "Connected" is said only when the agent can use it. */
export function connectedLabel(state: AgentToolState): string {
  return state.live ? "Connected. Available to your agent" : "Signed in. Not yet available to your agent";
}
