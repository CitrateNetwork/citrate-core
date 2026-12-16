// L6-WP20c (inventory C-13, C-15, C-19): Settings › Connections shows the one list of connections,
// read from core's `connectors_list`. The surface builds no row of its own: what core lists is what
// is shown, a row leads with "Connected" only when the agent can use it, and nothing is offered for
// a service core does not list (the stray Hugging Face button is gone).
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { Connections } from "./Connections";
import { bridge } from "../bridge";
import { Unavailable } from "../bridge/types";
import type { ConnectorView } from "../bridge/lanes/l6";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";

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

const NO_GATEWAY = "The agent gateway does not carry connections in this version, so this is not an agent tool yet.";
const CHAT = "Through Hermes's chat tools. An agent you run over another harness does not have them.";

function view(patch: Partial<ConnectorView>): ConnectorView {
  return {
    id: "native:github",
    name: "GitHub",
    kind: "native",
    trust: "verified_brand",
    connected: false,
    scope: null,
    connectedAt: null,
    agentTools: { live: false, count: 0, reason: NO_GATEWAY },
    clientMode: "relay",
    configured: true,
    notConfiguredReason: null,
    authRequired: false,
    state: patch.connected ? "connected" : "not_connected",
    stateReason: null,
    ...patch,
  };
}

// The rows core lists for the 0.6.2 working set (Hugging Face is not listed by core).
const WORKING_SET: ConnectorView[] = [
  view({ connected: true, scope: "repo" }),
  view({ id: "native:gdrive", name: "Google Drive" }),
  view({ id: "native:notion", name: "Notion" }),
  view({ id: "native:gsheets", name: "Google Sheets", connected: true, agentTools: { live: true, count: 2, reason: CHAT } }),
  view({ id: "native:gcal", name: "Google Calendar" }),
  ...["notion", "linear", "asana", "hubspot", "slack", "github"].map((id) =>
    view({ id: `mcp:${id}`, name: id, kind: "remote_mcp", configured: false, notConfiguredReason: "Signing in to MCP servers is not turned on in this version" }),
  ),
];

async function mount(rows: ConnectorView[] = WORKING_SET) {
  const list = vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(rows);
  const legacy = vi.spyOn(bridge.connections, "status");
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<Connections store={store} s={freshState("p1")} />);
  });
  return { list, legacy };
}
const ids = () => [...(host?.querySelectorAll("[data-connector]") ?? [])].map((e) => e.getAttribute("data-connector"));
const row = (id: string) => host?.querySelector(`[data-connector="${id}"]`) as HTMLElement;

describe("L6-WP20c Settings › Connections is the one list", () => {
  it("every_row_is_a_row_core_lists_and_nothing_else", async () => {
    const { list, legacy } = await mount();
    expect(ids()).toEqual(WORKING_SET.map((v) => v.id));
    expect(list).toHaveBeenCalledTimes(1);
    // The surface no longer reads the older status list to build rows of its own.
    expect(legacy).not.toHaveBeenCalled();
  });

  it("no_row_and_no_button_for_a_service_core_does_not_list", async () => {
    await mount();
    expect(ids()).not.toContain("native:hf");
    const labels = [...host!.querySelectorAll("button")].map((b) => b.textContent);
    expect(labels).not.toContain("hf");
    expect(host!.textContent).not.toMatch(/Hugging Face/);
  });

  it("a_row_leads_with_connected_only_when_the_agent_can_use_it", async () => {
    await mount();
    const lead = (id: string) => row(id).querySelector("[data-connected]")?.textContent?.split(" · ")[0];
    expect(lead("native:github")).toBe("Signed in");
    expect(lead("native:gsheets")).toBe("Connected");
    expect(lead("native:gdrive")).toBe("Not connected");
    const usable = [...host!.querySelectorAll('[data-usable="true"]')].map((e) => e.closest("[data-connector]")?.getAttribute("data-connector"));
    expect(usable).toEqual(["native:gsheets"]);
    // The signed-in row says what is missing; the usable row says through what.
    expect(row("native:github").textContent).toContain(`Not yet available to your agent. ${NO_GATEWAY}`);
    expect(row("native:gsheets").textContent).toContain(`Available to your agent · 2 tools. ${CHAT}`);
    // The surface explains the two words once.
    expect(host!.querySelector('[data-testid="connections-meaning"]')?.textContent).toMatch(/Connected only when your agent can use it/);
  });

  it("a_row_that_cannot_start_says_why_and_has_no_action", async () => {
    await mount();
    for (const id of ["mcp:notion", "mcp:linear", "mcp:asana", "mcp:hubspot", "mcp:slack", "mcp:github"]) {
      expect(row(id).textContent).toMatch(/not turned on in this version/);
      expect(row(id).querySelector("button")).toBeNull();
    }
  });

  it("a_native_row_signs_in_through_core_with_its_row_id", async () => {
    await mount();
    const signIn = vi.spyOn(bridge.mcpCatalog, "connectorSignIn").mockResolvedValue(view({ id: "native:gdrive", name: "Google Drive" }));
    const start = vi.spyOn(bridge.connections, "start");
    const btn = row("native:gdrive").querySelector('[data-testid="connector-sign-in"]') as HTMLButtonElement;
    await act(async () => btn.click());
    expect(signIn.mock.calls).toEqual([["native:gdrive"]]);
    expect(start).not.toHaveBeenCalled();
  });

  it("the_web_preview_says_the_desktop_app_reads_connections", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockRejectedValue(new Unavailable("mcpCatalog", "connectorsList", "x"));
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      root?.render(<Connections store={store} s={freshState("p1")} />);
    });
    expect(ids()).toEqual([]);
    expect(host.textContent).toMatch(/read by the desktop app/);
  });

  it("the_copy_claims_no_agent_access_and_has_no_em_dash_in_the_list", async () => {
    await mount();
    const html = renderToStaticMarkup(<Connections store={{} as unknown as Store} s={freshState("p1")} />);
    expect(html).not.toMatch(/these connections are not agent tools yet/);
    expect(html).not.toMatch(/mounted as agent tool|mount as tools/i);
    expect(html).not.toMatch(/OS keyring, never in the app/);
    for (const el of host!.querySelectorAll("[data-connector]")) expect(el.textContent).not.toContain("—");
    expect(host!.querySelector('[data-testid="connections-meaning"]')?.textContent).not.toContain("—");
  });
});
