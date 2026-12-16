// L6-WP14 (AR-E8.5, F-17): Slack and Linear are never disabled placeholders. A row is a live
// connector or it is absent. L6-WP20c: both are rows of the one list now (core offers their MCP
// servers for sign-in, `connectors_list`), so the Linear link to the Marketplace and the "Slack has
// no row" rule are gone (docs/adr/ADR-2026-12-14-l6-wp20c-connections-one-list-test-superseded.md).
// Gmail stays as it is until L6-WP15.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Connections } from "./Connections";
import { bridge } from "../bridge";
import type { ConnectorView } from "../bridge/lanes/l6";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import "../shell/routes";
import { surfaceForRoute } from "../shell/routes/registry";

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

function offered(id: string, name: string): ConnectorView {
  return {
    id,
    name,
    kind: "remote_mcp",
    trust: "verified_brand",
    connected: false,
    scope: null,
    connectedAt: null,
    agentTools: { live: false, count: 0, reason: null },
    clientMode: "relay",
    configured: true,
    notConfiguredReason: null,
    authRequired: false,
    state: "not_connected",
    stateReason: null,
  };
}

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<Connections store={store} s={freshState("p1")} />);
  });
}

describe("L6-WP14 Slack and Linear", () => {
  it("slack_and_linear_are_rows_of_the_one_list_with_no_placeholder", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([offered("mcp:linear", "Linear"), offered("mcp:slack", "Slack")]);
    const signIn = vi.spyOn(bridge.mcpCatalog, "connectorSignIn").mockResolvedValue(offered("mcp:slack", "Slack"));
    store.setState({ route: "settings/connections", toast: null });
    await mount();
    // No placeholder for either, and no second place to find Linear.
    expect(host!.querySelector('[data-testid="saas-slack-unavailable"]')).toBeNull();
    expect(host!.querySelector('[data-testid="saas-linear-unavailable"]')).toBeNull();
    expect(host!.querySelector('[data-testid="saas-linear-marketplace"]')).toBeNull();
    expect(host!.querySelector("[data-saas-row]")).toBeNull();
    for (const id of ["mcp:linear", "mcp:slack"]) {
      const row = host!.querySelector(`[data-connector="${id}"]`) as HTMLElement;
      expect(row).not.toBeNull();
      expect(row.querySelector("[data-connected]")?.textContent).toBe("Not connected");
      // A real action, never a disabled Connect.
      expect(row.querySelector("button[disabled]")).toBeNull();
      expect(row.querySelector('[data-testid="connector-sign-in"]')?.textContent).toBe("Sign in");
    }
    const slack = host!.querySelector('[data-connector="mcp:slack"] [data-testid="connector-sign-in"]') as HTMLButtonElement;
    await act(async () => slack.click());
    expect(signIn).toHaveBeenCalledWith("mcp:slack");
  });

  it("marketplace_mcp_route_is_registered_by_l6", () => {
    const d = surfaceForRoute("marketplace/mcp");
    expect(d?.lane).toBe("L6");
    // It opens in the Marketplace place; the tab strip itself is L3's.
    expect(d?.route.split("/")[0]).toBe("marketplace");
  });

  it("gmail_keeps_its_honest_placeholder_until_wp15", async () => {
    await mount();
    expect(host!.querySelector('[data-testid="saas-gmail-unavailable"]')?.textContent).toMatch(/not available in this build/);
  });
});
