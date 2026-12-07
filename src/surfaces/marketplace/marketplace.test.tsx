// created: 2026-11-29 | branch: feat/v60-l6-wp11a-marketplace-tabs
// author: Larry Klosowski (L6 lane, L6-WP11a)
// status: active
//
// L6-WP11a: the Marketplace place body. Tabs MCP servers, Agents, Models, Apps (Connected is
// WP11b). The MCP tab reads `mcp_catalog_list` and "Search all" reads `mcp_registry_search`; the
// Agents tab reads `agent_signin_list`; Models and Apps are the signed Store catalog. Nothing
// here installs an MCP server (WP10).
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createRoot, type Root } from "react-dom/client";
import { MarketplacePlace } from "./MarketplacePlace";
import { McpCatalogSection } from "./McpTab";
import { bridge } from "../../bridge";
import { isUnavailable } from "../../bridge/types";
import type { AgentSignInView, McpCatalogEntry, McpCatalogView } from "../../bridge/lanes/l6";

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
    root?.render(<MarketplacePlace />);
  });
}

const text = () => host?.textContent ?? "";
const tabs = () => Array.from(host?.querySelectorAll('[role="tab"]') ?? []) as HTMLButtonElement[];
async function click(el: Element | null | undefined) {
  expect(el).toBeTruthy();
  await act(async () => {
    (el as HTMLElement).click();
  });
}
async function openTab(label: string) {
  await click(tabs().find((t) => t.textContent === label));
}
async function type(input: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function entry(patch: Partial<McpCatalogEntry> = {}): McpCatalogEntry {
  return {
    entryId: "brand:linear",
    name: "Linear",
    summary: "Issues and projects.",
    publisher: "Linear",
    trust: "verified_brand",
    remoteUrl: "https://mcp.linear.app/mcp",
    packages: [],
    auth: "oauth",
    installed: false,
    reviewedAt: "2026-11-20",
    sourceUrl: "https://linear.app/docs/mcp",
    registration: "cimd",
    writeToolsDefault: false,
    ...patch,
  };
}

function view(patch: Partial<McpCatalogView> = {}): McpCatalogView {
  return {
    source: "pinned",
    signed: false,
    refused: { code: "no_key", message: "Signed catalog not available yet: signing key not issued" },
    sequence: null,
    notice: null,
    installedUnavailable: null,
    entries: [entry()],
    ...patch,
  };
}

function agent(patch: Partial<AgentSignInView> = {}): AgentSignInView {
  return {
    agentId: "codex",
    vendor: "openai",
    methods: ["vendor_login", "node_proxy_key"],
    unsupported: [],
    active: null,
    credentialLocation: "none",
    status: "signed_out",
    note: null,
    ...patch,
  };
}

describe("L6-WP11a Marketplace place", () => {
  it("tabs_match_design", async () => {
    await mount();
    expect(tabs().map((t) => t.textContent)).toEqual(["MCP servers", "Agents", "Models", "Apps", "Connected"]);
    expect(tabs().map((t) => t.getAttribute("aria-selected"))).toEqual(["true", "false", "false", "false", "false"]);
    expect(host?.querySelector('[role="tablist"]')?.getAttribute("aria-label")).toBe("Marketplace");
    await openTab("Agents");
    expect(tabs().map((t) => t.getAttribute("aria-selected"))).toEqual(["false", "true", "false", "false", "false"]);
    const panel = host?.querySelector('[role="tabpanel"]');
    expect(panel?.getAttribute("aria-labelledby")).toBe(tabs()[1].id);
  });

  it("verified_badge_only_from_pinned_or_signed_source", () => {
    const pinned = renderToStaticMarkup(<McpCatalogSection view={view()} />);
    expect(pinned).toContain("Verified brand server");
    expect(pinned).toContain("Signed catalog not available yet: signing key not issued");

    // A subregistry document that did not verify never makes a row "Verified" or "Reviewed".
    const unsigned = renderToStaticMarkup(
      <McpCatalogSection
        view={view({ source: "subregistry", signed: false, refused: null, entries: [entry(), entry({ entryId: "c", name: "Notes", trust: "curated" })] })}
      />,
    );
    expect(unsigned).not.toMatch(/verified/i);
    expect(unsigned).not.toContain("Reviewed by Citrate");
    expect(unsigned).toContain("Unreviewed · official MCP Registry");

    const signed = renderToStaticMarkup(
      <McpCatalogSection view={view({ source: "subregistry", signed: true, refused: null, sequence: 4, entries: [entry({ trust: "curated" })] })} />,
    );
    expect(signed).toContain("Reviewed by Citrate");
  });

  it("no_em_dash_in_copy", async () => {
    vi.spyOn(bridge.mcpCatalog, "mcpCatalogList").mockResolvedValue(
      view({ installedUnavailable: "Installed status unknown: the saved servers could not be read", entries: [entry({ installed: null })] }),
    );
    vi.spyOn(bridge.mcpCatalog, "agentSigninList").mockResolvedValue([
      agent(),
      agent({ agentId: "claude", vendor: "anthropic", methods: ["node_proxy_key"], unsupported: [{ method: "vendor_login", reason: "Not offered" }], active: "node_proxy_key", credentialLocation: "os_keychain", status: "signed_in" }),
      agent({ agentId: "grok", vendor: "xai", methods: [], status: "unsupported", note: "Not in this version" }),
    ]);
    await mount();
    for (const label of ["MCP servers", "Agents", "Models", "Apps"]) {
      await openTab(label);
      expect(text().length).toBeGreaterThan(0);
      expect(text()).not.toMatch(/—|–/);
    }
  });

  it("web_preview_says_desktop_needed", async () => {
    await expect(bridge.mcpCatalog.mcpCatalogList()).rejects.toSatisfy(isUnavailable);
    await expect(bridge.mcpCatalog.agentSigninList()).rejects.toSatisfy(isUnavailable);
    await mount();
    expect(text()).toContain("MCP servers are listed by the desktop app");
    await openTab("Agents");
    expect(text()).toContain("Agent sign-in is managed by the desktop app");
    await openTab("Models");
    expect(text()).toContain("The Store needs the desktop app");
  });

  it("the MCP tab offers no install button yet", async () => {
    vi.spyOn(bridge.mcpCatalog, "mcpCatalogList").mockResolvedValue(view());
    await mount();
    expect(text()).toContain("Linear");
    const buttons = Array.from(host?.querySelectorAll("button") ?? []).map((b) => b.textContent ?? "");
    expect(buttons.filter((b) => /install/i.test(b))).toEqual([]);
  });
});

describe("L6-WP11a Search all", () => {
  async function search(q: string) {
    const input = host?.querySelector('[data-testid="mcp-search-input"]') as HTMLInputElement;
    expect(input).not.toBeNull();
    expect(input.maxLength).toBe(128);
    await type(input, q);
    await click(host?.querySelector('[data-testid="mcp-search-go"]'));
  }

  it("an unreviewed registry result shows its badge text", async () => {
    vi.spyOn(bridge.mcpCatalog, "mcpCatalogList").mockResolvedValue(view());
    const rs = vi.spyOn(bridge.mcpCatalog, "registrySearch").mockResolvedValue({
      entries: [entry({ entryId: "registry:pg", name: "Postgres tools", trust: "registry_unreviewed", publisher: "io.example/pg" })],
      nextCursor: null,
      source: "registry.modelcontextprotocol.io",
    });
    await mount();
    await search("postgres");
    expect(rs).toHaveBeenCalledWith("postgres", undefined);
    const results = host?.querySelector('[data-testid="mcp-search-results"]')?.textContent ?? "";
    expect(results).toContain("Postgres tools");
    expect(results).toContain("Unreviewed · official MCP Registry");
    expect(results).not.toMatch(/verified/i);
  });

  it("a search error is shown as core gave it", async () => {
    vi.spyOn(bridge.mcpCatalog, "mcpCatalogList").mockResolvedValue(view());
    vi.spyOn(bridge.mcpCatalog, "registrySearch").mockRejectedValue(new Error("The official MCP Registry could not be reached: timed out"));
    await mount();
    await search("postgres");
    expect(host?.querySelector('[data-testid="mcp-search-error"]')?.textContent).toBe(
      "The official MCP Registry could not be reached: timed out",
    );
  });
});

describe("L6-WP11a Agents tab", () => {
  async function mountAgents(list: AgentSignInView[]) {
    vi.spyOn(bridge.mcpCatalog, "mcpCatalogList").mockResolvedValue(view());
    vi.spyOn(bridge.mcpCatalog, "agentSigninList").mockResolvedValue(list);
    await mount();
    await openTab("Agents");
  }
  const row = (id: string) => host?.querySelector(`[data-agent="${id}"]`) as HTMLElement | null;

  it("no view shows a key or token", async () => {
    // Fields core never sends; if one ever arrived, the tab still renders only the view's own fields.
    const secret = ["sk", "proj", "0123456789abcdef".repeat(3)].join("-");
    const leaky = { ...agent({ active: "node_proxy_key", status: "signed_in", credentialLocation: "os_keychain" }), apiKey: secret, token: secret } as AgentSignInView;
    await mountAgents([leaky]);
    expect(text()).toContain("Codex");
    expect(text()).not.toContain(secret);
    expect(text()).not.toMatch(/token/i);
    expect(row("codex")?.textContent).toContain("keychain");
  });

  it("an unsupported method is listed with its reason", async () => {
    const reason = "Claude subscription sign-in is not available in Core; use an Anthropic API key in Settings › Models";
    await mountAgents([
      agent({ agentId: "claude", vendor: "anthropic", methods: ["node_proxy_key"], unsupported: [{ method: "vendor_login", reason }] }),
      agent({ agentId: "grok", vendor: "xai", methods: [], unsupported: [{ method: "oauth", reason: "Sign-in for this agent is not available in this version of Core yet" }], status: "unsupported" }),
    ]);
    expect(row("claude")?.textContent).toContain(reason);
    expect(row("grok")?.textContent).toContain("Sign-in for this agent is not available in this version of Core yet");
    expect(row("grok")?.querySelectorAll("button").length).toBe(0);
  });

  it("start records a method; remove asks first and says what it clears", async () => {
    const start = vi.spyOn(bridge.mcpCatalog, "agentSigninStart").mockResolvedValue(
      agent({ active: "vendor_login", status: "signed_out", credentialLocation: "app_data_vendor_file" }),
    );
    const remove = vi.spyOn(bridge.mcpCatalog, "agentSigninRemove").mockResolvedValue(agent());
    await mountAgents([agent()]);
    await click(row("codex")?.querySelector('[data-method="vendor_login"]'));
    expect(start).toHaveBeenCalledWith("codex", "vendor_login");
    expect(row("codex")?.textContent).toContain("this agent's own folder");

    await click(row("codex")?.querySelector('[data-testid="agent-remove"]'));
    expect(remove).not.toHaveBeenCalled();
    expect(row("codex")?.textContent).toMatch(/settings and sessions/);
    await click(row("codex")?.querySelector('[data-testid="agent-remove-confirm"]'));
    expect(remove).toHaveBeenCalledWith("codex");
  });

  it("a refused start shows core's reason as given", async () => {
    vi.spyOn(bridge.mcpCatalog, "agentSigninStart").mockRejectedValue(new Error("Add your OpenAI key in Settings › Models first"));
    await mountAgents([agent()]);
    await click(row("codex")?.querySelector('[data-method="node_proxy_key"]'));
    expect(row("codex")?.querySelector('[role="alert"]')?.textContent).toBe("Add your OpenAI key in Settings › Models first");
  });
});
