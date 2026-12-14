// L2-WP14 (lanes/L2_HIC_SANDBOX_DEPLOY.md): the forge panel's deploy gate runs on the conversation
// the member has open; nothing is pasted. RED list: forge_panel_has_no_session_id_input,
// forge_panel_uses_current_session. (The panel's other behavior is in
// src/shell/contractForgePanel.render.test.tsx.)
import { describe, it, expect, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { ContractForgePanel, type ContractForgeOps } from "../shell/ContractForgePanel";
import type { TemplateCatalog, ToolchainGateResult, ToolchainStatus } from "./contractForge";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const budget = { test_limit: 10000, workers: 2, call_sequence_length: 50, timeout_secs: 1200, coverage_plateau_calls: 2500, min_coverage_pct: 60 };
const CATALOG: TemplateCatalog = { tier: "T0", medusaBudget: budget, templates: [] };
const STATUS: ToolchainStatus = {
  settings: { enabled: true },
  programs: [],
  solc: "/u/solc",
  searchPath: [],
  notices: [],
  appliesOnRestart: true,
  loadError: null,
};
const GATE = {
  artifact: "Token.sol/LemonDrops.json",
  sourcesSha256: "5ea1",
  medusa: { tier: "T0", requiredCalls: 10000, minCoveragePct: 60, runTestLimit: 10000, linesHit: 3, linesTotal: 3, coveragePct: 100, problems: [] },
  record: { initcodeHash: "0x" + "ab".repeat(32), bindingHash: "0x" + "cd".repeat(32), verdict: "NOT_READY", evaluatedAtMs: 1, items: [] },
} as unknown as ToolchainGateResult;

function ops(): ContractForgeOps {
  return {
    templateList: vi.fn(async () => CATALOG),
    templateRender: vi.fn(async () => {
      throw new Error("not used");
    }),
    toolchainSettings: vi.fn(async () => STATUS),
    toolchainSetEnabled: vi.fn(async () => STATUS),
    gateFromToolchain: vi.fn(async () => GATE),
  };
}

let root: Root | null = null;
let host: HTMLDivElement | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = null;
  host = null;
});
async function render(el: React.ReactElement) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(el);
  });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
  return host;
}
const $ = (el: HTMLElement, id: string) => el.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
function type(input: HTMLElement | null, value: string) {
  const el = input as HTMLInputElement;
  const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")?.set;
  setter?.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}
async function click(el: HTMLElement | null) {
  await act(async () => {
    el?.click();
  });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("Feature: the gate uses the current session (L2-WP14)", () => {
  it("forge_panel_has_no_session_id_input", async () => {
    const el = await render(<ContractForgePanel ops={ops()} currentSessionId="s1-ab" />);
    expect($(el, "cf-session")).toBeNull();
    expect($(el, "cf-current-session")?.textContent).toContain("s1-ab");
  });

  it("forge_panel_uses_current_session", async () => {
    const o = ops();
    const el = await render(<ContractForgePanel ops={o} currentSessionId="s1-ab" />);
    await act(async () => {
      type($(el, "cf-project"), "/work/dapps/lemon");
      type($(el, "cf-artifact"), "Token.sol/LemonDrops.json");
    });
    await click($(el, "cf-gate"));
    expect(o.gateFromToolchain).toHaveBeenCalledWith({ sessionId: "s1-ab", project: "/work/dapps/lemon", artifact: "Token.sol/LemonDrops.json", forkInCore: {} });
  });

  it("with no conversation open the gate says so and cannot run", async () => {
    const o = ops();
    const el = await render(<ContractForgePanel ops={o} currentSessionId={null} />);
    expect($(el, "cf-session")).toBeNull();
    expect($(el, "cf-current-session")?.textContent).toMatch(/Open a Hermes conversation/);
    await act(async () => {
      type($(el, "cf-project"), "/work/dapps/lemon");
      type($(el, "cf-artifact"), "Token.sol/LemonDrops.json");
    });
    expect(($(el, "cf-gate") as HTMLButtonElement).disabled).toBe(true);
    expect(o.gateFromToolchain).not.toHaveBeenCalled();
  });

  it("a mount that does not pass the session yet keeps the field", async () => {
    const el = await render(<ContractForgePanel ops={ops()} />);
    expect($(el, "cf-session")).not.toBeNull();
    expect($(el, "cf-current-session")).toBeNull();
  });
});
