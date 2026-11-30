// L3-WP17 (part a): Agent > Setup (SetupPage) passes axe-core with no cards registered and with a
// card in every status, names the page with a heading, and keeps each card's action a named button.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { freshState } from "../shell/state";
import type { CardProgress } from "./types";

const p = (status: CardProgress["status"], detail: string, source: string, pct: number | null = null): CardProgress => ({ status, detail, source, pct });
const go = vi.fn();

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  go.mockReset();
});
afterEach(() => cleanupMounted());

async function load() {
  const { SetupPage } = await import("./SetupPage");
  const { registerSetupCard } = await import("./registry");
  const { card } = await import("./testCards");
  return { SetupPage, registerSetupCard, card };
}

describe("SetupPage accessibility (L3-WP17)", () => {
  it("empty_page_has_a_heading_and_no_axe_violations", async () => {
    const { SetupPage } = await load();
    const m = mount(<SetupPage store={{ go }} s={freshState("p1")} />);
    expect(m.host.querySelector("h2")?.textContent).toBe("Setup");
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("every_status_has_no_axe_violations", async () => {
    const { SetupPage, registerSetupCard, card } = await load();
    registerSetupCard(card("node-synced", { order: 1, progress: () => p("running", "Block 120 of 400.", "local node RPC", 0.3) }));
    registerSetupCard(card("local-model", { order: 2, progress: () => p("done", "Ready.", "model status") }));
    registerSetupCard(card("agent-voice", { order: 3, progress: () => p("todo", "Not chosen yet.", "hermesPersona") }));
    registerSetupCard(card("join-group", { order: 4, requires: ["agent-voice"], progress: () => p("todo", "No group.", "comms roster") }));
    registerSetupCard(card("train-together", { setup: "train", order: 5, progress: () => p("unavailable", "Not in this build.", "L8 round predicate") }));
    const m = mount(<SetupPage store={{ go }} s={freshState("p1")} />);
    expect(m.host.querySelector("h2")?.textContent).toBe("Setup, 1 of 5 done");
    expect(await axeFindings(m.host)).toEqual([]);
    for (const b of m.host.querySelectorAll("button")) {
      const name = (b.getAttribute("aria-label") ?? b.textContent ?? "").trim();
      expect(name.length, b.outerHTML.slice(0, 80)).toBeGreaterThan(0);
    }
  });
});
