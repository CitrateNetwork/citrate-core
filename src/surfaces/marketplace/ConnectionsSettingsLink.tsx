// created: 2026-11-30 | branch: feat/v60-l6-wp19-settings-connections
// author: Larry Klosowski (L6 lane, L6-WP19)
// status: active
//
// L6-WP19 (AR-E12, F-10): one place to connect accounts. Settings › Connections shows this block
// only: how many connections are connected and a link to Marketplace › Connected
// (`marketplace/connected`, registered in src/shell/routes/l6.tsx). Data source (Rule 7): core's
// `connectors_list`. No placeholder rows: Planner, Trello and Outlook have no verified connector
// (L6-WP07), so they are not listed; Linear connects through its MCP server in the Marketplace.
// L3 replaces the Settings connections block with one import of this component.
import { useEffect, useState } from "react";
import type { Store } from "../../shell/store";
import { bridge } from "../../bridge";
import { isUnavailable } from "../../bridge/types";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function ConnectionsSettingsLink({ store }: { store: Store }) {
  const [count, setCount] = useState<string>("Reading your connections…");
  useEffect(() => {
    let live = true;
    bridge.mcpCatalog
      .connectorsList()
      .then((rows) => {
        if (live) setCount(`${rows.filter((r) => r.connected).length} of ${rows.length} connected`);
      })
      .catch((e: unknown) => {
        if (live) setCount(isUnavailable(e) ? "Connections are counted by the desktop app." : message(e));
      });
    return () => {
      live = false;
    };
  }, []);
  return (
    <div className="surface" style={{ display: "flex", alignItems: "center", gap: 12, padding: "12px 16px" }}>
      <span style={{ flex: 1, minWidth: 0 }}>
        <span style={{ display: "block", fontSize: 13, fontWeight: 500 }}>Connections</span>
        <span className="mono" role="status" data-testid="connections-count" style={{ display: "block", fontSize: 10.5, color: "var(--tx-3)", marginTop: 2 }}>
          {count}
        </span>
      </span>
      <a
        href="#/marketplace/connected"
        data-testid="connections-marketplace-link"
        onClick={(e) => {
          e.preventDefault();
          store.go("marketplace/connected");
        }}
        className="mono"
        style={{ fontSize: 10.5, color: "var(--accent-text)", textDecoration: "none" }}
      >
        Manage in Marketplace › Connected →
      </a>
    </div>
  );
}
