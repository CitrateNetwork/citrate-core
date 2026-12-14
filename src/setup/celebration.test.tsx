// L3-WP04b: a finished card celebrates once. The stamp appears the first time a card's data
// source says done, is announced politely to screen readers, has no animation under reduced
// motion, and never comes back after a relaunch (the celebrated ids persist in device scope).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CardStatus } from "./types";

const KEY = "citrate-core.v60.l3.setup";
const status: { now: CardStatus } = { now: "done" };

/** A fresh app: every module re-imported, as after a relaunch; the card registered again. */
async function boot() {
  const harness = await import("../a11y/axeHarness");
  const { registerSetupCard } = await import("./registry");
  const { SetupRailCard } = await import("./SetupRailCard");
  const { freshState } = await import("../shell/state");
  const React = await import("react");
  const { card } = await import("./testCards");
  registerSetupCard(
    card("node-synced", {
      title: "Sync your node",
      why: "Your node checks blocks from other computers.",
      progress: () => ({ status: status.now, detail: "Detail.", source: "local node RPC", pct: null }),
    }),
  );
  const render = () => React.createElement(SetupRailCard, { s: freshState("p1"), highControl: false, go: () => {} });
  return { harness, render };
}

let cleanup: (() => void) | null = null;
beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  status.now = "done";
});
afterEach(() => {
  cleanup?.();
  cleanup = null;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

function stubReducedMotion(reduce: boolean) {
  vi.stubGlobal(
    "matchMedia",
    vi.fn((q: string) => ({ matches: reduce && q === "(prefers-reduced-motion: reduce)", media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} })),
  );
}

const stamp = () => document.querySelector("[data-setup-stamp]");

describe("setup celebration", () => {
  it("celebrates_once_per_card", async () => {
    const { harness, render } = await boot();
    cleanup = harness.cleanupMounted;
    const first = harness.mount(render());
    expect(stamp()?.textContent).toContain("Sync your node");
    first.unmount();
    harness.mount(render());
    expect(stamp()).toBeNull();
  });

  it("a_card_that_turns_done_while_shown_celebrates", async () => {
    status.now = "todo";
    const { harness, render } = await boot();
    cleanup = harness.cleanupMounted;
    const m = harness.mount(render());
    expect(stamp()).toBeNull();
    status.now = "done";
    m.rerender(render());
    expect(stamp()?.textContent).toContain("Sync your node");
  });

  it("persisted_celebrated_ids", async () => {
    const one = await boot();
    one.harness.mount(one.render());
    expect(stamp()).not.toBeNull();
    expect(JSON.parse(localStorage.getItem(KEY) ?? "{}").celebrated).toEqual(["node-synced"]);
    one.harness.cleanupMounted();

    vi.resetModules();
    const relaunched = await boot();
    cleanup = relaunched.harness.cleanupMounted;
    relaunched.harness.mount(relaunched.render());
    expect(stamp()).toBeNull();
  });

  it("reduced_motion_no_animation", async () => {
    stubReducedMotion(true);
    const { harness, render } = await boot();
    cleanup = harness.cleanupMounted;
    harness.mount(render());
    const el = stamp();
    expect(el).not.toBeNull();
    expect(el?.getAttribute("data-motion")).toBe("none");
    expect(document.querySelector(".cc-stamp, .cc-fade-up")).toBeNull();
  });

  it("animates_when_motion_is_allowed", async () => {
    stubReducedMotion(false);
    const { harness, render } = await boot();
    cleanup = harness.cleanupMounted;
    harness.mount(render());
    expect(stamp()?.getAttribute("data-motion")).toBe("stamp");
    expect(document.querySelector("[data-setup-stamp] .cc-stamp")).not.toBeNull();
  });

  it("closing_a_stamp_in_the_modal_keeps_focus_in_the_dialog", async () => {
    const { harness } = await boot();
    cleanup = harness.cleanupMounted;
    const React = await import("react");
    const { SetupModal } = await import("./SetupModal");
    const { freshState } = await import("../shell/state");
    harness.mount(React.createElement(SetupModal, { s: freshState("p1"), highControl: false, go: () => {}, onClose: () => {} }));
    const ok = document.querySelector<HTMLButtonElement>('button[aria-label="OK, close: Sync your node is done"]');
    ok?.focus();
    React.act(() => ok?.click());
    expect(stamp()).toBeNull();
    expect(document.activeElement?.textContent).toBe("Close");
  });

  it("aria_live_polite_announcement", async () => {
    const { harness, render } = await boot();
    cleanup = harness.cleanupMounted;
    harness.mount(render());
    const live = document.querySelector('[aria-live="polite"]');
    expect(live?.getAttribute("role")).toBe("status");
    expect(live?.textContent).toBe('"Sync your node" is done. Your node checks blocks from other computers.');
  });
});
