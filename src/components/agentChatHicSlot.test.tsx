// L4-WP15 (AR-E6.2) integration: the Dashboard's AgentChat mount passes L2's HIC control as the
// header's hicSlot, and that control reads the level from core through bridge.hic. AgentChat
// itself is stubbed to render only what it is given (its own slot handling has its own tests).
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";

vi.mock("wagmi", () => ({
  useBlockNumber: () => ({ data: undefined, isPending: true, error: null }),
  useReadContract: () => ({ data: undefined }),
}));
vi.mock("./AgentChat", () => ({
  AgentChat: (p: { hicSlot?: ReactNode; identitySlot?: ReactNode }) => (
    <div data-testid="agent-chat-stub">
      {p.hicSlot && <span data-testid="chat-hic-slot">{p.hicSlot}</span>}
      {p.identitySlot && <span data-testid="chat-identity-slot">{p.identitySlot}</span>}
    </div>
  ),
}));
vi.mock("../widgets/WidgetsPanel", () => ({ WidgetsPanel: () => null }));
vi.mock("../daemons/DaemonsPanel", () => ({ DaemonsPanel: () => null }));

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.restoreAllMocks();
});

async function mountDashboard(level: "1" | "2" | null) {
  const { bridge } = await import("../bridge");
  const read = vi.spyOn(bridge.hic, "levelGet").mockImplementation(async (sessionId) => {
    if (level === null) throw new Error("unreadable");
    return { sessionId, level, source: "setup", sandbox: { backend: "seatbelt", network: "denied" }, envelopeId: null, changedAtMs: null, loadError: null };
  });
  const { Dashboard } = await import("../surfaces/Dashboard");
  const { store } = await import("../shell/store");
  const { freshState } = await import("../shell/state");
  store.setState({ ...freshState("p1") });
  const go = vi.spyOn(store, "go").mockImplementation(() => {});
  await act(async () => root.render(<Dashboard store={store} s={store.state} />));
  return { read, go };
}

const control = () => host.querySelector<HTMLButtonElement>('[data-testid="chat-hic-slot"] [data-testid="hic-chat-control"]');

describe("Dashboard AgentChat mount: the L2 HIC slot (L4-WP15)", () => {
  it("dashboard_passes_the_hic_control_into_the_chat_header", async () => {
    const { read } = await mountDashboard("2");
    expect(control()?.textContent).toContain("HIC-2");
    // The level a new session runs at: the session-less read.
    expect(read).toHaveBeenCalledWith(null);
  });

  it("the_slot_opens_agent_settings_through_the_store", async () => {
    const { go } = await mountDashboard("1");
    await act(async () => control()?.click());
    expect(go).toHaveBeenCalledWith("settings/agent");
  });

  it("an_unreadable_level_is_said_in_the_slot_not_invented", async () => {
    await mountDashboard(null);
    expect(control()?.textContent).toMatch(/could not be read/);
    expect(control()?.textContent).not.toMatch(/HIC-\d/);
  });

  // 0.6.2 (A-02): the slot was empty until something filled it; the Dashboard now passes the
  // agent identity chip (docs/adr/ADR-2026-12-14-agent-identity-slot-test-rename.md).
  it("identity_slot_holds_the_agent_chip", async () => {
    await mountDashboard("1");
    const slot = host.querySelector('[data-testid="chat-identity-slot"]');
    expect(slot).not.toBeNull();
    expect(slot?.querySelector('[data-testid="agent-identity-chip"]')).not.toBeNull();
  });
});
