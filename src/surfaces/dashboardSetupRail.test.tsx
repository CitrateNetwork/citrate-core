// L0-WP01l seam (for L3-WP04 / L3-WP05, lanes/L3 2.2 "L4 mounts <SetupRailCard /> in the rail
// slot"): the Agent chat surface's right rail shows the setup rail card from src/setup/, reading
// high-control mode from useHighControl and opening routes through store.go. With no card
// registered the rail is unchanged, and a collapsed rail hides it with the rest of the column.
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("wagmi", () => ({
  useBlockNumber: () => ({ data: undefined, isPending: true, error: null }),
  useReadContract: () => ({ data: undefined }),
}));
vi.mock("../components/AgentChat", () => ({ AgentChat: () => null }));
vi.mock("../widgets/WidgetsPanel", () => ({ WidgetsPanel: () => <div data-testid="widgets-panel" /> }));
vi.mock("../daemons/DaemonsPanel", () => ({ DaemonsPanel: () => null }));

import { Dashboard } from "./Dashboard";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import { setHighControl } from "../shell/highControl";
import { registerSetupCard } from "../setup/registry";
import { card } from "../setup/testCards";
import type { CardProgress } from "../setup/types";

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const p = (status: CardProgress["status"], detail: string, source: string): CardProgress => ({ status, detail, source, pct: null });

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  store.setState({ ...freshState("p1") });
  setHighControl(false);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

const render = () => act(() => root.render(<Dashboard store={store} s={store.state} />));
const rail = () => host.querySelector('[data-testid="hermes-rail"]');
const railCard = () => rail()?.querySelector('[data-testid="setup-rail-slot"]');

describe("Dashboard rail: setup rail card", () => {
  it("rail_without_cards_is_unchanged", () => {
    render();
    expect(rail()).not.toBeNull();
    expect(railCard()?.textContent ?? "").toBe("");
  });

  it("rail_shows_the_next_card_and_routes_through_store_go", () => {
    registerSetupCard(
      card("rail-join-group", {
        order: 1,
        title: "Join a group",
        action: { kind: "route", label: "Open groups", route: "groups/chat" },
        progress: () => p("todo", "No group yet.", "comms roster"),
      }),
    );
    registerSetupCard(card("rail-tuning", { order: 2, title: "Tune the node", highControlOnly: true, progress: () => p("todo", "Not set.", "node config") }));
    const go = vi.spyOn(store, "go").mockImplementation(() => {});
    render();
    expect(railCard()?.textContent).toContain("Setup 0/1");
    expect(railCard()?.textContent).toContain("Join a group");
    act(() => setHighControl(true));
    expect(railCard()?.textContent).toContain("Setup 0/2");
    const open = [...(railCard()?.querySelectorAll("button") ?? [])].find((b) => b.textContent === "Open groups");
    act(() => open?.click());
    expect(go).toHaveBeenCalledWith("groups/chat");
    go.mockRestore();
  });

  it("a_collapsed_rail_hides_the_card", () => {
    store.setState({ hermesRailCollapsed: true });
    render();
    expect(host.querySelector('[data-testid="setup-rail-slot"]')).toBeNull();
  });
});
