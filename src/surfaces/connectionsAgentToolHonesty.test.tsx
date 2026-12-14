// L6-WP01 (AR-E8.2, D8): a connected GitHub, Drive or Notion sign-in is sealed in the vault, but no
// agent tool uses it yet. The surfaces said "mounted as agent tool" and suffixed every Settings row
// with " · MCP tool". Until an MCP gateway reports a connector's tools as live, the row says the
// connection is not yet available to the agent, and no copy claims otherwise.
//
// The Settings half of the WP (drop " · MCP tool" and "mount as MCP tools" from Settings ›
// Connections) lives in src/surfaces/Settings.tsx, which the v60 ownership map gives to L3. It goes
// through the L3 seam with its own red test there; this file covers only what L6 owns.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { Connections } from "./Connections";
import { bridge } from "../bridge";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";
import type { ConnectorView } from "../bridge/lanes/l6";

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

// L6-WP20c: the rows are core's `connectors_list` rows (the one list); each carries its own agent
// column, so the surface has nothing of its own to claim.
const NO_GATEWAY = "The agent gateway does not carry connections in this version, so this is not an agent tool yet.";
function sealed(id: string, name: string): ConnectorView {
  return {
    id,
    name,
    kind: id.startsWith("mcp:") ? "remote_mcp" : "native",
    trust: "verified_brand",
    connected: true,
    scope: "repo read:org",
    connectedAt: 1_700_000_000,
    agentTools: { live: false, count: 0, reason: NO_GATEWAY },
    clientMode: "relay",
    configured: true,
    notConfiguredReason: null,
    authRequired: false,
    state: "connected",
    stateReason: null,
  };
}

async function mountConnected() {
  vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([sealed("native:github", "GitHub"), sealed("mcp:acme-1a2b3c4d", "acme")]);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<Connections store={store} s={freshState("p1")} />);
  });
  // let the status() promise resolve and the rows re-render
  await act(async () => {
    await Promise.resolve();
  });
}

describe("L6-WP01 Connections never claims an agent tool it does not have", () => {
  it("never_renders_mounted_as_agent_tool_without_gateway_report", async () => {
    await mountConnected();
    const text = host!.textContent ?? "";
    // The rows really are connected (the Disconnect action is offered for both).
    const disconnect = [...host!.querySelectorAll("button")].filter((b) => b.textContent === "Disconnect");
    expect(disconnect.length).toBe(2);
    expect(text).not.toMatch(/mounted as agent tool/i);
    // The honest note, once per signed-in row (GitHub and the member's own server).
    const notes = text.match(/Not yet available to your agent\./g) ?? [];
    expect(notes.length).toBe(2);
    expect(text).not.toMatch(/Available to your agent ·/);
    // L6-WP20c: neither row leads with "Connected": the agent cannot use them.
    const leads = [...host!.querySelectorAll("[data-connected]")].map((e) => [e.textContent?.split(" · ")[0], e.getAttribute("data-usable")]);
    expect(leads).toEqual([
      ["Signed in", "false"],
      ["Signed in", "false"],
    ]);
  });

  it("mcp_footer_does_not_claim_tools_mount", () => {
    const html = renderToStaticMarkup(<Connections store={{} as unknown as Store} s={freshState("p1")} />);
    expect(html).not.toMatch(/connected servers mount as tools/i);
    // It says where tokens live and which connectors the agent can use today.
    expect(html).toMatch(/sealed on this computer/i);
    expect(html).toMatch(/your agent can use Google Sheets and Google Calendar today/i);
  });

  it("connection_scopes_do_not_promise_agent_access", () => {
    // The scope line under GitHub, Drive and Notion describes what the sign-in covers, not what the
    // agent can do with it (it can do nothing with it until the gateway reports it live).
    const html = renderToStaticMarkup(<Connections store={{} as unknown as Store} s={freshState("p1")} />);
    expect(html).not.toMatch(/your agent can read/i);
    expect(html).not.toMatch(/read \+ propose|read \+ write/i);
  });
});
