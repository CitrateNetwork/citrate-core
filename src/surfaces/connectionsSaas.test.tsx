// L6-WP14 (AR-E8.5, F-17): Slack and Linear are never disabled placeholders. A row is a live
// connector or it is absent. Linear connects through its own MCP server (a pinned, verified brand
// row, L6-WP07), so its row opens Marketplace › MCP servers, which L6 registers at
// `marketplace/mcp`. Slack's MCP server needs a publisher approval first (L6-WP07 matrix), so
// Slack has no row at all until a verified connector exists. Gmail stays as it is until L6-WP15.
import { afterEach, describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Connections } from "./Connections";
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
});
async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<Connections store={store} s={freshState("p1")} />);
  });
}

describe("L6-WP14 Slack and Linear", () => {
  it("slack_and_linear_rows_route_to_marketplace_entries", async () => {
    store.setState({ route: "settings/connections", toast: null });
    await mount();
    // No placeholder for either.
    expect(host!.querySelector('[data-testid="saas-slack-unavailable"]')).toBeNull();
    expect(host!.querySelector('[data-testid="saas-linear-unavailable"]')).toBeNull();
    // Slack has no verified connector: no row at all.
    expect(host!.textContent).not.toMatch(/Slack/);
    // Linear routes to its Marketplace entry, with no disabled Connect button.
    const a = host!.querySelector('[data-testid="saas-linear-marketplace"]') as HTMLAnchorElement;
    expect(a).not.toBeNull();
    expect(a.getAttribute("href")).toBe("#/marketplace/mcp");
    // The copy matches what the MCP tab does today (it lists; install is behind its own flag).
    expect(a.textContent).toBe("See it in Marketplace › MCP servers →");
    const row = a.closest("[data-saas-row]") as HTMLElement;
    expect(row.querySelector("button[disabled]")).toBeNull();
    await act(async () => a.click());
    expect(store.state.route).toBe("marketplace/mcp");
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
