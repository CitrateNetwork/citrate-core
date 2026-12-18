// created: 2026-12-17 | branch: fix/063-connector-read-toggle
// author: Larry Klosowski (FIX-063 lane, #1891)
// status: active
//
// #1891: the per-connection "Let agents read" switch, in Settings › Connections. A connection made
// before 0.6.2 starts with agent reads off (core lanes/l1/connector_reads.rs), and an agent's
// refused read tells the member to turn this on here (core lanes/l1/connector_tools.rs).
//
// Data source (Rule 7): core's `gateway_connector_reads` (bridge.acp.connectorReads) and
// `gateway_connector_read_set` (bridge.acp.setConnectorRead), both over
// `<app local data>/agent/connector-reads.json`, written by core only. Names come from core's
// `connectors_list` (bridge.mcpCatalog.connectorsList); an id it does not name is shown as is.
//
// Member-initiated only: a switch changes only on the member's click in this window. No agent
// tool, chat tool or MCP route reaches `setConnectorRead` (agentReadSwitches.test.tsx checks the
// source tree for any other caller).
import { useEffect, useState } from "react";
import { bridge } from "../bridge";
import { isUnavailable } from "../bridge/types";
import type { ConnectorReadSwitch } from "../bridge/lanes/l1";

/** The control's label. Core's refusal text names it (connector_tools.rs). */
export const LET_AGENTS_READ = "Let agents read";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const muted = { fontSize: 11, color: "var(--tx-3)", lineHeight: 1.5 } as const;

/** What one switch says under its name. */
export function readsText(on: boolean): string {
  return on ? "Your agents can read from this connection." : "Your agents cannot read from this connection.";
}

export function AgentReadSwitches() {
  const [switches, setSwitches] = useState<ConnectorReadSwitch[] | null>(null);
  const [names, setNames] = useState<Record<string, string>>({});
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});

  const load = async () => {
    try {
      setSwitches(await bridge.acp.connectorReads());
      setLoadError(null);
    } catch (e) {
      setSwitches(null);
      setLoadError(isUnavailable(e) ? null : message(e));
    }
  };
  useEffect(() => {
    void load();
    bridge.mcpCatalog
      .connectorsList()
      .then((rows) => setNames(Object.fromEntries(rows.map((r) => [r.id, r.name]))))
      .catch(() => {
        /* names are a nicety: an id is shown as is */
      });
  }, []);

  const set = async (connector: string, on: boolean) => {
    setBusy(connector);
    setErrors((cur) => ({ ...cur, [connector]: "" }));
    try {
      await bridge.acp.setConnectorRead(connector, on);
    } catch (e) {
      setErrors((cur) => ({ ...cur, [connector]: message(e) }));
    } finally {
      // What core holds now, whether or not the change was kept.
      await load();
      setBusy(null);
    }
  };

  if (loadError) {
    return (
      <div className="surface" role="status" data-testid="agent-reads-error" style={{ padding: "12px 18px", fontSize: 12 }}>
        Agent reads could not be read: {loadError}
      </div>
    );
  }
  // The web preview has no core, so there is no switch to show.
  if (!switches || switches.length === 0) return null;
  return (
    <div className="surface" data-testid="agent-reads" style={{ display: "flex", flexDirection: "column" }}>
      <div style={{ padding: "14px 18px", borderBottom: "1px solid var(--line-1)", display: "flex", flexDirection: "column", gap: 3 }}>
        <span className="eyebrow">Agent reads · per connection</span>
        <span style={{ fontSize: 12, color: "var(--tx-3)" }}>
          A connection made before version 0.6.2 starts with agent reads off. Turn on {LET_AGENTS_READ} for a connection to let your agents read from it.
        </span>
      </div>
      {switches.map((sw) => {
        const name = names[sw.connector] ?? sw.connector;
        const id = `agent-read-${sw.connector.replace(/[^a-z0-9_-]/g, "-")}`;
        return (
          <div key={sw.connector} data-read-connector={sw.connector} style={{ display: "flex", alignItems: "center", gap: 14, padding: "12px 18px", borderBottom: "1px solid var(--line-1)" }}>
            <span style={{ flex: 1, minWidth: 0 }}>
              <span style={{ display: "block", fontSize: 13, fontWeight: 500 }}>{name}</span>
              <span style={{ display: "block", ...muted, marginTop: 2 }}>{readsText(sw.agentsMayRead)}</span>
              {errors[sw.connector] && (
                <span role="alert" style={{ display: "block", ...muted, color: "var(--warn)", marginTop: 2 }}>
                  {errors[sw.connector]}
                </span>
              )}
            </span>
            <label htmlFor={id} style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 12 }}>
              <input
                id={id}
                type="checkbox"
                data-testid="agent-read-switch"
                checked={sw.agentsMayRead}
                disabled={busy === sw.connector}
                onChange={(e) => void set(sw.connector, e.currentTarget.checked)}
              />
              {LET_AGENTS_READ}
            </label>
          </div>
        );
      })}
    </div>
  );
}
