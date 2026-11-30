// L6-WP19 (AR-E12, F-10): one place to connect accounts. Settings › Connections shows how many
// connections are connected (core's `connectors_list`) and links to Marketplace › Connected, which
// L6 registers at `marketplace/connected`. No "not yet available" placeholder rows (Linear,
// Planner, Trello, Outlook) remain in this block: L3 replaces the Settings block with this one
// component.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { ConnectionsSettingsLink } from "./ConnectionsSettingsLink";
import { bridge } from "../../bridge";
import { Unavailable } from "../../bridge/types";
import type { ConnectorView } from "../../bridge/lanes/l6";
import { store } from "../../shell/store";
import "../../shell/routes";
import { surfaceForRoute } from "../../shell/routes/registry";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement | null = null;
let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  host = null;
  root = null;
  vi.restoreAllMocks();
});
async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<ConnectionsSettingsLink store={store} />);
  });
}

function view(id: string, connected: boolean): ConnectorView {
  return {
    id,
    name: id,
    kind: id.startsWith("mcp:") ? "remote_mcp" : "native",
    trust: "verified_brand",
    connected,
    scope: null,
    connectedAt: null,
    agentTools: { live: false, count: 0, reason: null },
    clientMode: null,
    configured: true,
    notConfiguredReason: null,
  };
}

describe("L6-WP19 Settings › Connections link", () => {
  it("connected_count_from_connectors_list", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([
      view("native:github", true),
      view("native:gdrive", false),
      view("mcp:linear", true),
    ]);
    await mount();
    expect(host!.querySelector('[data-testid="connections-count"]')?.textContent).toBe("2 of 3 connected");
  });

  it("links_to_marketplace_connected", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([]);
    store.setState({ route: "settings/connections" });
    await mount();
    const a = host!.querySelector('[data-testid="connections-marketplace-link"]') as HTMLAnchorElement;
    expect(a.getAttribute("href")).toBe("#/marketplace/connected");
    await act(async () => a.click());
    expect(store.state.route).toBe("marketplace/connected");
    expect(surfaceForRoute("marketplace/connected")?.lane).toBe("L6");
  });

  it("no_placeholder_rows", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([view("native:github", false)]);
    await mount();
    const t = host!.textContent ?? "";
    expect(t).not.toMatch(/not yet available/i);
    for (const name of ["Linear", "Microsoft Planner", "Trello", "Microsoft Outlook"]) expect(t).not.toContain(name);
    expect(host!.querySelector("button[disabled]")).toBeNull();
  });

  it("the_web_preview_says_the_desktop_app_counts_connections", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockRejectedValue(new Unavailable("mcpCatalog", "connectorsList", "x"));
    await mount();
    expect(host!.querySelector('[data-testid="connections-count"]')?.textContent).toMatch(/desktop app/);
    // The link still works: the Connected tab says the same thing there.
    expect(host!.querySelector('[data-testid="connections-marketplace-link"]')).not.toBeNull();
  });
});
