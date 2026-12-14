// L3-WP04b: the setup pill, the checklist modal and the rail card, with axe-core and the keyboard
// contract: the pill names its count and opens a named modal dialog; focus starts on Close and
// stays inside; Escape closes and focus returns to the pill. Every card shows its status in words,
// what it gives, what it changes, and how we know (its data source).
import { act, createElement } from "react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount, press } from "../a11y/axeHarness";
import { freshState } from "../shell/state";
import { registerSetupCard } from "./registry";
import { SetupModal } from "./SetupModal";
import { SetupPill } from "./SetupPill";
import { SetupRailCard } from "./SetupRailCard";
import { setupSlice } from "./setupSlice";
import { card } from "./testCards";
import type { CardProgress } from "./types";

const p = (status: CardProgress["status"], detail: string, source: string, pct: number | null = null): CardProgress => ({ status, detail, source, pct });
const ran = vi.fn(async () => {});

beforeAll(() => {
  registerSetupCard(card("node-synced", { order: 1, title: "Sync your node", eyebrow: "Node", progress: () => p("running", "Block 120 of 400.", "local node RPC", 0.3) }));
  registerSetupCard(card("local-model", { order: 2, title: "Get a local model", progress: () => p("done", "The model is ready.", "model status") }));
  registerSetupCard(
    card("agent-voice", {
      order: 3,
      title: "Choose your agent's voice",
      action: { kind: "modal", label: "Choose", body: ({ onClose }) => createElement("button", { onClick: onClose }, "Voice picker") },
      progress: () => p("todo", "Not chosen yet.", "hermesPersona"),
    }),
  );
  registerSetupCard(
    card("connect-accounts", {
      setup: "build",
      order: 4,
      title: "Connect GitHub",
      agentOfferable: true,
      teach: { changes: "Stores a GitHub sign-in on this computer.", learnMore: { label: "About connections", route: "settings/connections" } },
      action: { kind: "route", label: "Open connections", route: "settings/connections" },
      progress: () => p("todo", "No account connected.", "L6 connections read"),
    }),
  );
  registerSetupCard(card("first-deploy", { setup: "build", order: 5, title: "Deploy a contract", requires: ["node-synced"], progress: () => p("todo", "No deploy yet.", "deploy records") }));
  registerSetupCard(card("fixture-train-together", { setup: "train", order: 6, title: "Train together", progress: () => p("unavailable", "Rounds are not open in this build.", "L8 round predicate") }));
  registerSetupCard(card("run-check", { setup: "network", order: 7, title: "Check your link", action: { kind: "run", label: "Check now", run: ran }, progress: () => p("todo", "Not checked.", "cluster status") }));
});

const go = vi.fn();
beforeEach(() => {
  go.mockReset();
  ran.mockClear();
  setupSlice.set({ dismissed: [], snoozed: {}, celebrated: ["local-model"], offers: [] });
});
afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
});

const s = freshState("p1");
const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]');
const button = (name: string) => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.trim() === name);
const click = (el: Element | null | undefined) => act(() => (el as HTMLElement).click());

describe("setup pill and modal", () => {
  it("pill_names_the_count_and_opens_the_modal", () => {
    mount(createElement(SetupPill, { s, highControl: false, go }));
    const pill = button("Setup 1/7");
    expect(pill?.getAttribute("aria-haspopup")).toBe("dialog");
    expect(pill?.getAttribute("aria-expanded")).toBe("false");
    pill?.focus();
    click(pill);
    expect(dialog()?.getAttribute("aria-modal")).toBe("true");
    expect(pill?.getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement?.textContent).toBe("Close");
  });

  it("escape_closes_and_focus_returns_to_the_pill", () => {
    mount(createElement(SetupPill, { s, highControl: false, go }));
    const pill = button("Setup 1/7");
    pill?.focus();
    click(pill);
    press("Escape");
    expect(dialog()).toBeNull();
    expect(document.activeElement).toBe(pill);
  });

  it("focus_trapped", () => {
    mount(createElement(SetupModal, { s, highControl: false, go, onClose: () => {} }));
    const d = dialog() as HTMLElement;
    const items = [...d.querySelectorAll<HTMLElement>("button, a[href]")];
    items[items.length - 1].focus();
    press("Tab");
    expect(document.activeElement).toBe(items[0]);
    press("Tab", { shift: true });
    expect(document.activeElement).toBe(items[items.length - 1]);
  });

  it("no_axe_violations_in_the_modal", async () => {
    setupSlice.set({ offers: [{ id: "connect-accounts", reason: "You asked me to open a pull request.", at: 1 }] });
    mount(createElement(SetupModal, { s, highControl: false, go, onClose: () => {} }));
    expect(await axeFindings(document.body)).toEqual([]);
  });

  it("cards_are_grouped_by_setup_and_teach_what_they_change", () => {
    mount(createElement(SetupModal, { s, highControl: false, go, onClose: () => {} }));
    const d = dialog() as HTMLElement;
    expect([...d.querySelectorAll("h3")].map((h) => h.textContent)).toEqual(["First run", "Build", "Network", "Train together"]);
    const text = d.textContent ?? "";
    expect(text).toContain("Stores a GitHub sign-in on this computer.");
    expect(text).toContain("How we know: L6 connections read");
    expect(text).toContain('Finish "Sync your node" first.');
    expect(text).toContain("Rounds are not open in this build.");
    expect(d.querySelector('[role="progressbar"]')?.getAttribute("aria-valuenow")).toBe("30");
    // Only a measured card shows a bar.
    expect(d.querySelectorAll('[role="progressbar"]').length).toBe(1);
  });

  it("route_action_navigates_and_closes", () => {
    const onClose = vi.fn();
    mount(createElement(SetupModal, { s, highControl: false, go, onClose }));
    click(button("Open connections"));
    expect(go).toHaveBeenCalledWith("settings/connections");
    expect(onClose).toHaveBeenCalled();
  });

  it("modal_action_opens_the_card_body_and_run_action_runs", () => {
    mount(createElement(SetupModal, { s, highControl: false, go, onClose: () => {} }));
    click(button("Choose"));
    expect(button("Voice picker")).toBeDefined();
    click(button("Voice picker"));
    expect(button("Voice picker")).toBeUndefined();
    click(button("Check now"));
    expect(ran).toHaveBeenCalledTimes(1);
  });

  it("dialogs_portal_to_the_body_and_escape_closes_only_the_inner_one", () => {
    const m = mount(createElement(SetupModal, { s, highControl: false, go, onClose: () => {} }));
    expect(m.host.contains(dialog())).toBe(false);
    expect(dialog()?.parentElement?.parentElement).toBe(document.body);
    const choose = button("Choose");
    choose?.focus();
    click(choose);
    expect(document.querySelectorAll('[role="dialog"]').length).toBe(2);
    press("Escape");
    expect(document.querySelectorAll('[role="dialog"]').length).toBe(1);
    expect(document.activeElement).toBe(button("Choose"));
  });

  it("a_snoozed_card_can_be_shown_again_and_offers_skip_done_cards", () => {
    setupSlice.set({ snoozed: { "agent-voice": Date.now() + 60_000 }, offers: [{ id: "local-model", reason: "Ready now.", at: 1 }] });
    mount(createElement(SetupModal, { s, highControl: false, go, onClose: () => {} }));
    expect(dialog()?.textContent).not.toContain("Ready now.");
    click(document.querySelector('button[aria-label="Show Choose your agent\'s voice again"]'));
    expect(setupSlice.get().snoozed).toEqual({});
  });

  it("hide_and_show_again", () => {
    mount(createElement(SetupModal, { s, highControl: false, go, onClose: () => {} }));
    click(document.querySelector('button[aria-label="Hide Connect GitHub"]'));
    expect(setupSlice.get().dismissed).toEqual(["connect-accounts"]);
    click(document.querySelector('button[aria-label="Show Connect GitHub again"]'));
    expect(setupSlice.get().dismissed).toEqual([]);
  });
});

describe("setup rail card", () => {
  it("the_agent_offer_shows_with_its_reason_and_the_card_stays_todo", () => {
    setupSlice.set({ offers: [{ id: "connect-accounts", reason: "You asked me to open a pull request.", at: 1 }] });
    mount(createElement(SetupRailCard, { s, highControl: false, go }));
    const text = document.body.textContent ?? "";
    expect(text).toContain("Your agent suggests: Connect GitHub");
    expect(text).toContain("You asked me to open a pull request.");
    expect(text).toContain("No account connected.");
  });

  it("shows_the_next_cards_and_later_snoozes_one", () => {
    mount(createElement(SetupRailCard, { s, highControl: false, go }));
    const titles = () => [...document.querySelectorAll("[data-setup-card]")].map((el) => el.getAttribute("data-setup-card"));
    expect(titles()).toEqual(["node-synced", "agent-voice"]);
    click(document.querySelector('button[aria-label="Later: Sync your node"]'));
    expect(titles()).toEqual(["agent-voice", "connect-accounts"]);
  });

  it("no_axe_violations_in_the_rail_card", async () => {
    setupSlice.set({ offers: [{ id: "connect-accounts", reason: "You asked me to open a pull request.", at: 1 }] });
    mount(createElement(SetupRailCard, { s, highControl: false, go }));
    expect(await axeFindings(document.body)).toEqual([]);
  });
});
