// created: 2026-12-17 | branch: fix/063-connector-read-toggle
// author: Larry Klosowski (FIX-063 lane, #1891)
// status: active
//
// #1891: Settings › Connections has the per-connection "Let agents read" switch that core's refused
// read points to. It reads core's switches, changes one only on the member's click, and no other
// part of the app (no agent tool, chat tool or MCP route) calls the setter.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { AgentReadSwitches, LET_AGENTS_READ, readsText } from "./AgentReadSwitches";
import { bridge } from "../bridge";
import { Unavailable } from "../bridge/types";
import type { ConnectorView } from "../bridge/lanes/l6";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ROOT = resolve(__dirname, "../..");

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
    root?.render(<AgentReadSwitches />);
  });
}
const row = (id: string) => host?.querySelector(`[data-read-connector="${id}"]`) as HTMLElement | null;
const box = (id: string) => row(id)?.querySelector('[data-testid="agent-read-switch"]') as HTMLInputElement | null;

function named(id: string, name: string): ConnectorView {
  return { id, name } as ConnectorView;
}

describe("#1891 Settings › Connections: Let agents read", () => {
  it("shows_each_connections_switch_as_core_holds_it_with_its_name", async () => {
    vi.spyOn(bridge.acp, "connectorReads").mockResolvedValue([
      { connector: "native:github", agentsMayRead: false },
      { connector: "mcp:linear", agentsMayRead: true },
      { connector: "mcp:acme-1a2b", agentsMayRead: false },
    ]);
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([named("native:github", "GitHub"), named("mcp:linear", "Linear")]);
    await mount();
    expect(row("native:github")!.textContent).toContain("GitHub");
    expect(row("native:github")!.textContent).toContain(LET_AGENTS_READ);
    expect(row("native:github")!.textContent).toContain(readsText(false));
    expect(box("native:github")!.checked).toBe(false);
    expect(box("mcp:linear")!.checked).toBe(true);
    expect(row("mcp:linear")!.textContent).toContain(readsText(true));
    // An id the list does not name is shown as is.
    expect(row("mcp:acme-1a2b")!.textContent).toContain("mcp:acme-1a2b");
  });

  it("a_click_sets_that_one_switch_in_core_and_reads_them_again", async () => {
    const reads = vi
      .spyOn(bridge.acp, "connectorReads")
      .mockResolvedValueOnce([
        { connector: "native:github", agentsMayRead: false },
        { connector: "native:notion", agentsMayRead: false },
      ])
      .mockResolvedValueOnce([
        { connector: "native:github", agentsMayRead: true },
        { connector: "native:notion", agentsMayRead: false },
      ]);
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([]);
    const set = vi.spyOn(bridge.acp, "setConnectorRead").mockResolvedValue(undefined);
    await mount();
    expect(set).not.toHaveBeenCalled(); // nothing changes until the member clicks
    await act(async () => box("native:github")!.click());
    expect(set).toHaveBeenCalledTimes(1);
    expect(set).toHaveBeenCalledWith("native:github", true);
    expect(reads).toHaveBeenCalledTimes(2);
    expect(box("native:github")!.checked).toBe(true);
    expect(box("native:notion")!.checked).toBe(false);
  });

  it("turning_one_off_sends_false", async () => {
    vi.spyOn(bridge.acp, "connectorReads").mockResolvedValue([{ connector: "mcp:linear", agentsMayRead: true }]);
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([]);
    const set = vi.spyOn(bridge.acp, "setConnectorRead").mockResolvedValue(undefined);
    await mount();
    await act(async () => box("mcp:linear")!.click());
    expect(set).toHaveBeenCalledWith("mcp:linear", false);
  });

  it("a_refused_change_shows_cores_reason_and_the_switch_as_core_holds_it", async () => {
    vi.spyOn(bridge.acp, "connectorReads").mockResolvedValue([{ connector: "native:github", agentsMayRead: false }]);
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([]);
    vi.spyOn(bridge.acp, "setConnectorRead").mockRejectedValue(new Error("unknown connector"));
    await mount();
    await act(async () => box("native:github")!.click());
    expect(row("native:github")!.querySelector('[role="alert"]')!.textContent).toBe("unknown connector");
    expect(box("native:github")!.checked).toBe(false);
  });

  it("the_preview_with_no_core_shows_no_switch", async () => {
    vi.spyOn(bridge.acp, "connectorReads").mockResolvedValue([]);
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockRejectedValue(new Unavailable("mcpCatalog", "connectorsList", "preview"));
    await mount();
    expect(host!.querySelector('[data-testid="agent-reads"]')).toBeNull();
  });

  it("a_failed_read_says_so_and_invents_no_switch", async () => {
    vi.spyOn(bridge.acp, "connectorReads").mockRejectedValue(new Error("the member's servers could not be read"));
    vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValue([]);
    await mount();
    expect(host!.querySelector('[data-testid="agent-reads-error"]')!.textContent).toContain("the member's servers could not be read");
    expect(host!.querySelector('[data-testid="agent-read-switch"]')).toBeNull();
  });

  it("settings_connections_shows_the_switches", () => {
    const settings = readFileSync(join(ROOT, "src/surfaces/Settings.tsx"), "utf8");
    const section = settings.slice(settings.indexOf('s.sSec === "connections" &&'), settings.indexOf('s.sSec === "models" &&'));
    expect(section).toContain("<AgentReadSwitches />");
  });

  it("core_refusal_text_names_this_control_and_this_place", () => {
    const rust = readFileSync(join(ROOT, "src-tauri/src/lanes/l1/connector_tools.rs"), "utf8");
    const at = rust.indexOf("pub(crate) fn read_off_text(");
    expect(at).toBeGreaterThan(-1);
    const body = rust.slice(at, rust.indexOf("\n}\n", at));
    expect(body).toContain(`\\"${LET_AGENTS_READ}\\"`);
    expect(body).toContain("Settings › Connections");
  });

  it("only_this_screen_calls_the_setter_no_agent_path_reaches_it", () => {
    // Every TypeScript caller of the setter, outside tests and the bridge that defines it.
    const callers: string[] = [];
    const walk = (dir: string) => {
      for (const name of readdirSync(dir)) {
        const p = join(dir, name);
        if (statSync(p).isDirectory()) {
          walk(p);
        } else if (/\.(ts|tsx)$/.test(name) && !/\.test\.(ts|tsx)$/.test(name)) {
          const rel = relative(ROOT, p);
          if (rel.startsWith(join("src", "bridge"))) continue;
          if (readFileSync(p, "utf8").includes("setConnectorRead")) callers.push(rel);
        }
      }
    };
    walk(join(ROOT, "src"));
    expect(callers).toEqual([join("src", "surfaces", "AgentReadSwitches.tsx")]);
    // In core, the command is named only where it is defined and registered for the app window.
    const rustCallers: string[] = [];
    const walkRs = (dir: string) => {
      for (const name of readdirSync(dir)) {
        const p = join(dir, name);
        if (statSync(p).isDirectory()) walkRs(p);
        else if (name.endsWith(".rs") && readFileSync(p, "utf8").includes("gateway_connector_read_set")) rustCallers.push(relative(ROOT, p));
      }
    };
    walkRs(join(ROOT, "src-tauri", "src"));
    expect(rustCallers.sort()).toEqual(
      [
        join("src-tauri", "src", "commands", "l1.rs"),
        join("src-tauri", "src", "lanes", "l1", "connector_app.rs"),
        join("src-tauri", "src", "lanes", "l1", "connector_reads.rs"),
      ].sort(),
    );
  });
});
