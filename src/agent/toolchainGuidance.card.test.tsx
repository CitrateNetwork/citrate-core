// L2-WP19 part 2 (lanes/L2_HIC_SANDBOX_DEPLOY.md WP19): the toolchain card offers the one-step
// install from the signed component store when core offers it, installs each tool once, re-checks
// once (no restart loop), and keeps the install guidance as the fallback.
// RED list: install_offer_shows_size_and_source, toolchain_on_after_install_without_restart_loop.
import { describe, it, expect, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { ToolchainCard, type ToolchainCardOps } from "../shell/ToolchainCard";
import type { ToolchainStatus } from "./contractForge";
import type { InstallOffer } from "./toolchainGuidance";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const SOURCE = "the Citrate component store (each download signed with the component key)";
const OFFER: InstallOffer = {
  state: "offer",
  items: [
    { name: "solc", version: "0.8.36", sizeBytes: 34_001_520 },
    { name: "foundry", version: "1.5.1", sizeBytes: 71_587_260 },
  ],
  totalBytes: 105_588_780,
  source: SOURCE,
};

function status(found: boolean): ToolchainStatus {
  return {
    settings: { enabled: true },
    programs: [{ program: "forge", tool: "forge_test", path: found ? "/c/forge" : null }],
    solc: found ? "/c/solc" : null,
    searchPath: [],
    notices: [],
    appliesOnRestart: true,
    loadError: null,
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
async function click(el: HTMLElement | null) {
  await act(async () => {
    el?.click();
  });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("Feature: install the contract toolchain in one step (L2-WP19)", () => {
  it("install_offer_shows_size_and_source", async () => {
    const ops: ToolchainCardOps = {
      toolchainSettings: vi.fn(async () => status(false)),
      toolchainSetEnabled: vi.fn(async () => status(false)),
      toolchainOffer: vi.fn(async () => OFFER),
      installComponent: vi.fn(async (n: string) => `${n} installed`),
    };
    const el = await render(<ToolchainCard ops={ops} os="macos" />);
    const offer = $(el, "tc-offer");
    expect(offer?.textContent).toContain("105.6 MB");
    expect(offer?.textContent).toContain(SOURCE);
    expect($(el, "tc-offer-install")).not.toBeNull();
    // The terminal guidance is not shown next to the offer.
    expect($(el, "tc-install")).toBeNull();
  });

  it("toolchain_on_after_install_without_restart_loop", async () => {
    let installed = false;
    const ops: ToolchainCardOps = {
      toolchainSettings: vi.fn(async () => status(installed)),
      toolchainSetEnabled: vi.fn(async () => status(installed)),
      toolchainOffer: vi.fn(async () => OFFER),
      installComponent: vi.fn(async (n: string) => {
        if (n === "foundry") installed = true;
        return `${n} installed`;
      }),
      restartHermes: vi.fn(async () => {}),
    };
    const el = await render(<ToolchainCard ops={ops} os="macos" />);
    await click($(el, "tc-offer-install"));
    expect((ops.installComponent as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0])).toEqual(["solc", "foundry"]);
    // One probe at mount and one after the install: no loop, and Hermes is not restarted for you.
    expect(ops.toolchainSettings).toHaveBeenCalledTimes(2);
    expect(ops.restartHermes).not.toHaveBeenCalled();
    expect($(el, "tc-offer")).toBeNull();
    expect($(el, "cf-tc-forge")?.textContent).toContain("found");
  });

  it("an install that fails says so and installs nothing after it", async () => {
    const ops: ToolchainCardOps = {
      toolchainSettings: vi.fn(async () => status(false)),
      toolchainSetEnabled: vi.fn(async () => status(false)),
      toolchainOffer: vi.fn(async () => OFFER),
      installComponent: vi.fn(async (n: string) => {
        throw new Error(`${n}: the component key is not set yet`);
      }),
    };
    const el = await render(<ToolchainCard ops={ops} os="macos" />);
    await click($(el, "tc-offer-install"));
    expect(ops.installComponent).toHaveBeenCalledTimes(1);
    expect($(el, "cf-tc-error")?.textContent).toContain("component key");
  });

  it("without an offer the card keeps the install guidance", async () => {
    const unavailable: ToolchainCardOps = {
      toolchainSettings: vi.fn(async () => status(false)),
      toolchainSetEnabled: vi.fn(async () => status(false)),
      toolchainOffer: vi.fn(async () => ({ state: "unavailable", reasons: ["the component key is not set yet"] }) as InstallOffer),
      installComponent: vi.fn(async () => "x"),
    };
    let el = await render(<ToolchainCard ops={unavailable} os="macos" />);
    expect($(el, "tc-offer")).toBeNull();
    expect($(el, "tc-install")).not.toBeNull();
    act(() => root?.unmount());
    host?.remove();
    el = await render(<ToolchainCard ops={{ toolchainSettings: vi.fn(async () => status(false)), toolchainSetEnabled: vi.fn(async () => status(false)) }} os="macos" />);
    expect($(el, "tc-offer")).toBeNull();
    expect($(el, "tc-install")).not.toBeNull();
  });
});

// L2-WP11c part 1: on Windows the card lists Windows install lines per tool and says Aderyn has no
// Windows build; it never offers the store install there (WP18/19).
describe("Feature: Windows toolchain parity on the card (L2-WP11c)", () => {
  it("windows_card_lists_each_tool_truthfully", async () => {
    const st: ToolchainStatus = {
      ...status(false),
      programs: [
        { program: "forge", tool: "forge_test", path: null },
        { program: "aderyn", tool: "aderyn_scan", path: null },
      ],
    };
    const ops: ToolchainCardOps = {
      toolchainSettings: vi.fn(async () => st),
      toolchainSetEnabled: vi.fn(async () => st),
      toolchainOffer: vi.fn(async () => OFFER),
      installComponent: vi.fn(async () => "x"),
    };
    const el = await render(<ToolchainCard ops={ops} os="windows" />);
    expect($(el, "tc-offer")).toBeNull();
    expect($(el, "tc-install-forge")?.textContent).toContain("Git Bash");
    expect($(el, "tc-install-solc")).not.toBeNull();
    expect($(el, "tc-install-aderyn")).toBeNull();
    expect($(el, "cf-tc-aderyn")?.textContent).toBe("aderyn: no Windows build (its gate item fails)");
    expect($(el, "cf-tc-forge")?.textContent).toBe("forge: not installed (its gate item fails)");
    expect(ops.installComponent).not.toHaveBeenCalled();
  });
});
