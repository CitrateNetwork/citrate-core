// L6-WP11b (part 1): Marketplace › Connected. Every row comes from core's `connectors_list`: whether
// it is connected, its trust badge, whether the agent can use it (L1's gateway report, carried on
// the row), and why it cannot connect when it cannot. A connected native row disconnects through
// `connection_disconnect` and the list is read again. Nothing here is invented: the web preview says
// the desktop app is needed.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { ConnectedTab } from "./ConnectedTab";
import { MarketplacePlace } from "./MarketplacePlace";
import { bridge } from "../../bridge";
import { Unavailable } from "../../bridge/types";
import type { ConnectorView } from "../../bridge/lanes/l6";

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

async function mount(node: React.ReactNode = <ConnectedTab />) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(node);
  });
}
const text = () => host?.textContent ?? "";
const row = (id: string) => host?.querySelector(`[data-connector="${id}"]`) as HTMLElement | null;

const GATEWAY = "The agent gateway does not carry connections in this version, so this is not an agent tool yet.";

function view(patch: Partial<ConnectorView>): ConnectorView {
  return {
    id: "native:github",
    name: "GitHub",
    kind: "native",
    trust: "verified_brand",
    connected: false,
    scope: null,
    connectedAt: null,
    agentTools: { live: false, count: 0, reason: GATEWAY },
    clientMode: "relay",
    configured: true,
    notConfiguredReason: null,
    authRequired: false,
    state: patch.connected ? "connected" : "not_connected",
    stateReason: null,
    ...patch,
  };
}

const ROWS: ConnectorView[] = [
  view({ connected: true, scope: "repo read:org", connectedAt: 1_800_000_000 }),
  view({
    id: "native:gdrive",
    name: "Google Drive",
    configured: false,
    notConfiguredReason: "no Google OAuth client is registered for release builds",
  }),
  view({
    id: "mcp:linear",
    name: "Linear",
    kind: "remote_mcp",
    connected: true,
    scope: "read",
    connectedAt: 1_800_000_100,
    agentTools: { live: true, count: 3, reason: null },
    clientMode: "cimd",
  }),
  view({ id: "mcp:acme-1a2b3c4d", name: "acme", kind: "remote_mcp", trust: "member_added", clientMode: null }),
];

describe("L6-WP11b Marketplace › Connected", () => {
  it("every_row_shows_state_trust_and_agent_column", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    await mount();
    const gh = row("native:github")!;
    // L6-WP20c: a sealed sign-in the agent cannot use yet is "Signed in", never "Connected".
    const lead = (el: HTMLElement) => el.querySelector("[data-connected]") as HTMLElement;
    expect(lead(gh).textContent).toMatch(/^Signed in/);
    expect(lead(gh).getAttribute("data-usable")).toBe("false");
    expect(gh.textContent).toMatch(/Verified brand server/);
    expect(gh.textContent).toMatch(/repo read:org/);
    expect(gh.textContent).toContain(GATEWAY);
    const linear = row("mcp:linear")!;
    expect(linear.textContent).toMatch(/Available to your agent · 3 tools/);
    expect(lead(linear).textContent).toMatch(/^Connected/);
    expect(lead(linear).getAttribute("data-usable")).toBe("true");
    expect(row("mcp:acme-1a2b3c4d")!.textContent).toMatch(/Added by you/);
    expect(row("mcp:acme-1a2b3c4d")!.textContent).toMatch(/Not connected/);
  });

  it("agent_column_reflects_gateway_report", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    await mount();
    // Only the row the gateway reports live claims the agent can use it.
    const claims = [...(host?.querySelectorAll("[data-agent-live]") ?? [])].map((e) => e.getAttribute("data-agent-live"));
    expect(claims).toEqual(["false", "false", "true", "false"]);
  });

  it("not_configured_row_says_why_and_offers_no_connect", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    await mount();
    const gd = row("native:gdrive")!;
    expect(gd.textContent).toMatch(/no Google OAuth client is registered/);
    expect(gd.querySelector("button")).toBeNull();
  });

  it("revoke_calls_disconnect_and_refreshes", async () => {
    const list = vi
      .spyOn(bridge.mcpCatalog, "connectorsList")
      .mockResolvedValueOnce(ROWS)
      .mockResolvedValueOnce([view({}), ...ROWS.slice(1)]);
    const disconnect = vi.spyOn(bridge.connections, "disconnect").mockResolvedValue(undefined);
    await mount();
    const btn = row("native:github")!.querySelector('[data-testid="connector-disconnect"]') as HTMLButtonElement;
    await act(async () => btn.click());
    // It asks first and says what happens.
    expect(row("native:github")!.textContent).toMatch(/revokes it at GitHub where GitHub supports that/);
    expect(disconnect).not.toHaveBeenCalled();
    const confirm = row("native:github")!.querySelector('[data-testid="connector-disconnect-confirm"]') as HTMLButtonElement;
    await act(async () => confirm.click());
    expect(disconnect).toHaveBeenCalledWith("github");
    expect(list).toHaveBeenCalledTimes(2);
    expect(row("native:github")!.textContent).toMatch(/Not connected/);
  });

  it("a_failed_disconnect_shows_core_text_and_reads_the_list_again", async () => {
    const list = vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    vi.spyOn(bridge.connections, "disconnect").mockRejectedValue(new Error("Disconnected on this device; GitHub did not confirm the revoke"));
    await mount();
    await act(async () => (row("native:github")!.querySelector('[data-testid="connector-disconnect"]') as HTMLButtonElement).click());
    await act(async () => (row("native:github")!.querySelector('[data-testid="connector-disconnect-confirm"]') as HTMLButtonElement).click());
    expect(row("native:github")!.querySelector('[role="alert"]')?.textContent).toMatch(/GitHub did not confirm the revoke/);
    expect(list).toHaveBeenCalledTimes(2);
  });

  it("no_approve_button_anywhere", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    await mount();
    expect(text()).not.toMatch(/approve/i);
  });

  it("web_preview_says_desktop_needed", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockRejectedValue(new Unavailable("mcpCatalog", "connectorsList", "x"));
    await mount();
    expect(text()).toMatch(/desktop app/);
  });

  it("no_em_dash_in_copy", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    await mount();
    expect(text()).not.toMatch(/—/);
  });

  it("the_place_has_a_connected_tab", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    vi.spyOn(bridge.mcpCatalog, "mcpCatalogList").mockRejectedValue(new Unavailable("mcpCatalog", "mcpCatalogList", "x"));
    await mount(<MarketplacePlace initialTab="connected" />);
    const tabs = [...(host?.querySelectorAll('[role="tab"]') ?? [])].map((t) => t.textContent);
    expect(tabs).toEqual(["MCP servers", "Agents", "Models", "Apps", "Connected"]);
    expect(row("mcp:linear")).not.toBeNull();
  });
});

describe("L6-WP11b part 2a remote revoke", () => {
  it("a_remote_row_disconnects_through_connector_revoke", async () => {
    const list = vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    const revoke = vi.spyOn(bridge.mcpCatalog, "connectorRevoke").mockResolvedValue(view({ id: "mcp:linear", kind: "remote_mcp", connected: false }));
    const native = vi.spyOn(bridge.connections, "disconnect");
    await mount();
    await act(async () => (row("mcp:linear")!.querySelector('[data-testid="connector-disconnect"]') as HTMLButtonElement).click());
    await act(async () => (row("mcp:linear")!.querySelector('[data-testid="connector-disconnect-confirm"]') as HTMLButtonElement).click());
    expect(revoke).toHaveBeenCalledWith("mcp:linear");
    expect(native).not.toHaveBeenCalled();
    expect(list).toHaveBeenCalledTimes(2);
  });
});

describe("L6-WP11d health", () => {
  it("health_shows_checked_time_and_error_text", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue(ROWS);
    const health = vi
      .spyOn(bridge.mcpCatalog, "connectorHealth")
      .mockResolvedValueOnce({ id: "mcp:linear", ok: true, checkedAt: 1_800_000_200, latencyMs: 120, error: null, tokenExpiresAt: 1_800_003_600 })
      .mockResolvedValueOnce({ id: "mcp:linear", ok: false, checkedAt: 1_800_000_300, latencyMs: null, error: "The server answered HTTP 503", tokenExpiresAt: null });
    await mount();
    const check = () => row("mcp:linear")!.querySelector('[data-testid="connector-check"]') as HTMLButtonElement;
    await act(async () => check().click());
    expect(health).toHaveBeenCalledWith("mcp:linear");
    const line = () => row("mcp:linear")!.querySelector('[data-testid="connector-health"]')?.textContent ?? "";
    expect(line()).toMatch(/Answering · 120 ms · checked /);
    expect(line()).toMatch(/access valid until /);
    expect(line()).not.toMatch(/renew/);
    await act(async () => check().click());
    expect(line()).toMatch(/Not answering: The server answered HTTP 503 · checked /);
    // Only connected rows offer a check.
    expect(row("mcp:acme-1a2b3c4d")!.querySelector('[data-testid="connector-check"]')).toBeNull();
    // A native row is not checked with its provider from here: no Check, so it never says "Answering".
    expect(row("native:github")!.querySelector('[data-testid="connector-check"]')).toBeNull();
  });
});

describe("L6-WP11e auth required", () => {
  it("auth_required_row_has_no_approve_button", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([
      ...ROWS.filter((v) => v.id !== "mcp:linear"),
      { ...ROWS[2], authRequired: true },
    ]);
    await mount();
    const r = row("mcp:linear")!;
    const line = r.querySelector('[data-testid="connector-auth-required"]')?.textContent ?? "";
    expect(line).toMatch(/Sign in again/);
    expect(line).toMatch(/expired/);
    expect(r.textContent).not.toMatch(/approve/i);
    // The actions are Check, Disconnect and (L6-WP20b) a real Sign in again; none approves anything.
    const labels = Array.from(r.querySelectorAll("button")).map((b) => b.textContent);
    expect(labels.every((l) => ["Check", "Disconnect", "Sign in again"].includes(l ?? ""))).toBe(true);
    // A row whose sign-in works says nothing about it.
    expect(row("native:github")!.querySelector('[data-testid="connector-auth-required"]')).toBeNull();
  });
});

describe("L6-WP20b sign in", () => {
  const SLACK = view({ id: "mcp:slack", name: "Slack", kind: "remote_mcp" });
  const signInButton = (id: string) => row(id)?.querySelector('[data-testid="connector-sign-in"]') as HTMLButtonElement | null;

  it("a_row_that_can_connect_signs_in_through_core_and_reads_the_list_again", async () => {
    const list = vi
      .spyOn(bridge.mcpCatalog, "connectorsList")
      .mockResolvedValueOnce([SLACK])
      .mockResolvedValueOnce([{ ...SLACK, connected: true, state: "connected", scope: "channels:read" }]);
    const signIn = vi.spyOn(bridge.mcpCatalog, "connectorSignIn").mockResolvedValue({ ...SLACK, connected: true, state: "connected" });
    await mount();
    expect(signInButton("mcp:slack")?.textContent).toBe("Sign in");
    await act(async () => signInButton("mcp:slack")!.click());
    // The row id is all the webview sends: no URL, no scope, no token.
    expect(signIn.mock.calls).toEqual([["mcp:slack"]]);
    expect(list).toHaveBeenCalledTimes(2);
    expect(row("mcp:slack")!.querySelector("[data-connected]")?.getAttribute("data-connected")).toBe("true");
    expect(signInButton("mcp:slack")).toBeNull();
  });

  it("a_failed_sign_in_shows_cores_reason_and_never_says_connected", async () => {
    const failed = { ...SLACK, state: "error" as const, stateReason: "Sign in to Citrate to connect" };
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValueOnce([SLACK]).mockResolvedValue([failed]);
    vi.spyOn(bridge.mcpCatalog, "connectorSignIn").mockRejectedValue(new Error("Sign in to Citrate to connect"));
    await mount();
    await act(async () => signInButton("mcp:slack")!.click());
    const note = row("mcp:slack")!.querySelector('[data-testid="connector-state"]');
    expect(note?.getAttribute("data-state")).toBe("error");
    expect(note?.textContent).toBe("Sign-in did not finish: Sign in to Citrate to connect");
    expect(row("mcp:slack")!.querySelector("[data-connected]")?.getAttribute("data-connected")).toBe("false");
    // It can be tried again.
    expect(signInButton("mcp:slack")?.textContent).toBe("Sign in");
  });

  it("a_row_mid_sign_in_says_so_and_offers_no_second_one", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([{ ...SLACK, state: "connecting" }]);
    await mount();
    expect(row("mcp:slack")!.querySelector('[data-testid="connector-state"]')?.textContent).toMatch(/finish in your browser/);
    expect(signInButton("mcp:slack")).toBeNull();
  });

  it("a_row_that_cannot_start_has_no_sign_in", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([
      { ...SLACK, configured: false, notConfiguredReason: "Signing in to MCP servers is not turned on in this version" },
    ]);
    await mount();
    expect(row("mcp:slack")!.textContent).toMatch(/not turned on in this version/);
    expect(row("mcp:slack")!.querySelector("button")).toBeNull();
  });

  it("an_expired_row_signs_in_again_through_core", async () => {
    const expired = { ...SLACK, connected: true, authRequired: true, state: "needs_reconsent" as const };
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([expired]);
    const signIn = vi.spyOn(bridge.mcpCatalog, "connectorSignIn").mockResolvedValue(expired);
    await mount();
    expect(signInButton("mcp:slack")?.textContent).toBe("Sign in again");
    await act(async () => signInButton("mcp:slack")!.click());
    expect(signIn).toHaveBeenCalledWith("mcp:slack");
  });

  it("a_disconnected_row_says_so_until_it_is_signed_in_again", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([{ ...SLACK, state: "revoked" }]);
    await mount();
    expect(row("mcp:slack")!.querySelector('[data-testid="connector-state"]')?.textContent).toMatch(/removed from this computer/);
    expect(signInButton("mcp:slack")?.textContent).toBe("Sign in");
  });

  it("the_list_is_read_again_when_core_says_a_row_changed", async () => {
    const list = vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([SLACK]);
    const got: { fire: ((id: string) => void) | null } = { fire: null };
    const off = vi.fn();
    vi.spyOn(bridge.mcpCatalog, "onConnectorsChanged").mockImplementation(async (cb) => {
      got.fire = cb;
      return off;
    });
    await mount();
    expect(list).toHaveBeenCalledTimes(1);
    await act(async () => got.fire?.("mcp:slack"));
    expect(list).toHaveBeenCalledTimes(2);
    act(() => root?.unmount());
    root = null;
    expect(off).toHaveBeenCalledTimes(1);
  });

  it("only_a_connector_id_is_a_change_notice", async () => {
    const { changedId } = await import("../../bridge/tauri/l6");
    expect(changedId({ connectorId: "mcp:slack" })).toBe("mcp:slack");
    for (const bad of [null, undefined, "mcp:slack", 7, {}, { connectorId: 7 }, { connectorId: "" }]) expect(changedId(bad)).toBeNull();
  });

  // CONN-FIX: the list never waits on the gateway's network check; the gateway says when a check
  // of a server ended (core `connector_app::REPORT_EVENT`), and the list is read again.
  it("the_list_is_read_again_when_the_gateway_ends_a_check_of_a_server", async () => {
    vi.resetModules();
    const handlers = new Map<string, (ev: { payload: unknown }) => void>();
    const offs: string[] = [];
    vi.doMock("@tauri-apps/api/event", () => ({
      listen: vi.fn(async (name: string, h: (ev: { payload: unknown }) => void) => {
        handlers.set(name, h);
        return () => offs.push(name);
      }),
    }));
    try {
      const { tauriMcpCatalog } = await import("../../bridge/tauri/l6");
      const got: string[] = [];
      const off = await tauriMcpCatalog.onConnectorsChanged((id) => got.push(id));
      handlers.get("l1:connector-report")?.({ payload: { connectorId: "mcp:linear-1" } });
      handlers.get("l6:connectors-changed")?.({ payload: { connectorId: "mcp:slack" } });
      handlers.get("l1:connector-report")?.({ payload: { nothing: true } });
      expect(got).toEqual(["mcp:linear-1", "mcp:slack"]);
      off();
      expect([...offs].sort()).toEqual(["l1:connector-report", "l6:connectors-changed"]);
    } finally {
      vi.doUnmock("@tauri-apps/api/event");
      vi.resetModules();
    }
  });
});

describe("L6-WP20c connected means the agent can use it", () => {
  const lead = (id: string) => row(id)?.querySelector("[data-connected]") as HTMLElement;

  it("only_a_row_the_agent_can_use_says_connected", async () => {
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([
      view({ connected: true }),
      view({ id: "native:gsheets", name: "Google Sheets", connected: true, agentTools: { live: true, count: 2, reason: "Through Hermes's chat tools. An agent you run over another harness does not have them." } }),
      view({ id: "mcp:slack", name: "Slack", kind: "remote_mcp", connected: true, agentTools: { live: false, count: 0, reason: "The connection expired. Connect it again." } }),
      // The gateway says live but nothing is sealed here: still not "Connected".
      view({ id: "mcp:linear", name: "Linear", kind: "remote_mcp", agentTools: { live: true, count: 3, reason: null } }),
      view({ id: "mcp:asana", name: "Asana", kind: "remote_mcp" }),
    ]);
    await mount();
    const words = ["native:github", "native:gsheets", "mcp:slack", "mcp:linear", "mcp:asana"].map((id) => [lead(id).textContent, lead(id).getAttribute("data-usable")]);
    expect(words).toEqual([
      ["Signed in", "false"],
      ["Connected", "true"],
      ["Signed in", "false"],
      ["Not connected", "false"],
      ["Not connected", "false"],
    ]);
    // What is missing is said on the row, in core's words.
    expect(row("mcp:slack")!.textContent).toContain("Not yet available to your agent. The connection expired. Connect it again.");
    expect(row("native:github")!.textContent).toContain(`Not yet available to your agent. ${GATEWAY}`);
    // A live row says through what when core says so.
    expect(row("native:gsheets")!.textContent).toContain("Available to your agent · 2 tools. Through Hermes's chat tools.");
  });
});
