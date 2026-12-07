// created: 2026-11-29 | branch: feat/v60-l6-wp11a-marketplace-tabs
// author: Larry Klosowski (L6 lane, L6-WP11a)
// status: active
//
// L6-WP11a: the Marketplace place body. Tabs MCP servers, Agents, Models and Apps; L6-WP11b adds
// Connected (`connectors_list`). L3 mounts this place (its routes and header); L6 owns what is inside it.
import { useState, type KeyboardEvent } from "react";
import { McpTab } from "./McpTab";
import { AgentsTab } from "./AgentsTab";
import { ModelsTab } from "./ModelsTab";
import { AppsTab } from "./AppsTab";
import { ConnectedTab } from "./ConnectedTab";

export type MarketplaceTab = "mcp" | "agents" | "models" | "apps" | "connected";

const TABS: { id: MarketplaceTab; label: string }[] = [
  { id: "mcp", label: "MCP servers" },
  { id: "agents", label: "Agents" },
  { id: "models", label: "Models" },
  { id: "apps", label: "Apps" },
  { id: "connected", label: "Connected" },
];

const tabId = (t: MarketplaceTab) => `marketplace-tab-${t}`;

export function MarketplacePlace({ initialTab = "mcp" }: { initialTab?: MarketplaceTab }) {
  const [tab, setTab] = useState<MarketplaceTab>(initialTab);
  const onKey = (e: KeyboardEvent) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    const i = TABS.findIndex((t) => t.id === tab);
    const next = TABS[(i + (e.key === "ArrowRight" ? 1 : TABS.length - 1)) % TABS.length].id;
    setTab(next);
    document.getElementById(tabId(next))?.focus();
  };
  return (
    <div data-surface="marketplace" style={{ display: "flex", flexDirection: "column", gap: 16, padding: "18px 26px" }}>
      <div role="tablist" aria-label="Marketplace" onKeyDown={onKey} style={{ display: "flex", gap: 4, borderBottom: "1px solid var(--line-1)" }}>
        {TABS.map((t) => {
          const on = t.id === tab;
          return (
            <button
              key={t.id}
              id={tabId(t.id)}
              type="button"
              role="tab"
              aria-selected={on}
              aria-controls="marketplace-panel"
              tabIndex={on ? 0 : -1}
              className="mono"
              onClick={() => setTab(t.id)}
              style={{
                fontSize: 11,
                letterSpacing: ".06em",
                padding: "7px 12px",
                border: "none",
                borderBottom: `2px solid ${on ? "var(--accent)" : "transparent"}`,
                borderRadius: 0,
                background: "transparent",
                color: on ? "var(--tx-1)" : "var(--tx-3)",
                cursor: "pointer",
              }}
            >
              {t.label}
            </button>
          );
        })}
      </div>
      <div id="marketplace-panel" role="tabpanel" aria-labelledby={tabId(tab)}>
        {tab === "mcp" && <McpTab />}
        {tab === "agents" && <AgentsTab />}
        {tab === "models" && <ModelsTab />}
        {tab === "apps" && <AppsTab />}
        {tab === "connected" && <ConnectedTab />}
      </div>
    </div>
  );
}
