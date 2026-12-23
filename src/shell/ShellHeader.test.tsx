// L3-WP11: the shell header carries the setup pill. Its count comes from the setup registry (only
// cards whose data source says done count), high-control-only cards are counted only while high
// control is on (useHighControl), a route action opens through store.go, and with no card
// registered the header shows only the account menu (L3-WP10). App.tsx mounts the header above the
// entitlement banner, which keeps its place above PlaceView (lane L3, L3-WP11 step 3).
// 0.6.4 (lane UX-DECLUTTER-064, owner: the header crowds the window): the header row keeps the Full
// autonomy banner, the inbox bell and the account menu; the sync chip and the setup pill open from
// the account menu, and the HIC pill left the header (the chat's "⋯" menu has the one HIC control).
import { act } from "react";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { freshState } from "./state";
import type { CardProgress } from "../setup/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const p = (status: CardProgress["status"], detail: string, source: string): CardProgress => ({ status, detail, source, pct: null });
const s = freshState("p1");
const go = vi.fn();
const identity = { name: "Dana Okafor", initials: "DO", email: "dana@example.org", sub: "s", wallet: "0x1", tier: "pilot", role: "member", org: null, real: true };
const store = { go, identity: () => identity, authLogout: async () => {}, setState: () => {}, save: () => {} };

const button = (name: string) => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.trim() === name);
/** Open the account menu, where the sync chip and the setup pill live since 0.6.4. */
const openAccount = (host: HTMLElement) => act(() => host.querySelector<HTMLButtonElement>('button[aria-label="Account: Dana Okafor"]')?.click());

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  go.mockReset();
});
afterEach(() => {
  cleanupMounted();
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

async function load() {
  const { ShellHeader } = await import("./ShellHeader");
  const { registerSetupCard } = await import("../setup/registry");
  const { card } = await import("../setup/testCards");
  const { setHighControl } = await import("./highControl");
  return { ShellHeader, registerSetupCard, card, setHighControl };
}

describe("ShellHeader", () => {
  async function verifyEmptySetup(orchard: boolean) {
    const flags = await import("./flags");
    const original = flags.flag;
    if (!orchard) vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? false : original(id));
    const { ShellHeader } = await load();
    const m = mount(<ShellHeader store={store} s={{ ...s, route: "groups/chat" }} />);
    const header = m.host.querySelector("header");
    expect(header?.children.length).toBe(orchard ? 3 : 2);
    expect(header?.querySelector(".orchard-location")?.textContent).toBe(orchard ? "Groups" : undefined);
    expect(header?.querySelector('button[aria-label^="Node: "]')).toBeNull();
    openAccount(m.host);
    expect(header?.querySelector('button[aria-label^="Node: "]')).not.toBeNull();
    expect(m.host.textContent).not.toMatch(/Setup \d/);
  }

  it("renders_nothing_without_cards", () => verifyEmptySetup(false));
  it("adds the current place while keeping setup hidden without cards", () => verifyEmptySetup(true));

  it("header_row_keeps_only_the_bell_and_the_account_menu", async () => {
    const { ShellHeader, registerSetupCard, card } = await load();
    registerSetupCard(card("node-synced", { order: 1, progress: () => p("done", "Synced.", "local node RPC") }));
    const m = mount(<ShellHeader store={store} s={{ ...s, route: "agent/chat", node: "synced", height: 12 }} />);
    const header = m.host.querySelector("header")!;
    // Closed menu: no sync chip, no setup pill, no HIC pill anywhere in the header.
    expect(header.querySelector('button[aria-label^="Node: "]')).toBeNull();
    expect(button("Setup 1/1")).toBeUndefined();
    expect(header.querySelector('[data-testid="hic-pill"]')).toBeNull();
    expect(header.querySelector('button[aria-label^="Inbox, "]')).not.toBeNull();
    // Both open from the account menu, under the member's name.
    openAccount(m.host);
    const status = header.querySelector('[data-testid="account-menu-status"]')!;
    expect(status.querySelector('button[aria-label^="Node: "]')?.textContent).toBe("synced · 12");
    expect(status.contains(button("Setup 1/1")!)).toBe(true);
    expect(header.querySelector('[data-testid="hic-pill"]')).toBeNull();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("without_cards_shows_only_the_account_menu", async () => {
    const { ShellHeader } = await load();
    const m = mount(<ShellHeader store={store} s={s} />);
    // L3-WP10: the account menu (and its high-control toggle) is always in the header.
    expect(m.host.querySelector("header")).not.toBeNull();
    expect(m.host.querySelector('button[aria-label="Account: Dana Okafor"]')).not.toBeNull();
    expect([...m.host.querySelectorAll("button")].some((b) => /^Setup /.test(b.textContent ?? ""))).toBe(false);
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("account_menu_shows_the_sync_chip_opening_node_status", async () => {
    const { ShellHeader } = await load();
    const m = mount(<ShellHeader store={store} s={{ ...s, node: "synced", height: 12 }} />);
    openAccount(m.host);
    const chip = m.host.querySelector<HTMLButtonElement>('button[aria-label^="Node: "]');
    expect(chip?.textContent).toBe("synced · 12");
    act(() => chip?.click());
    expect(go).toHaveBeenCalledWith("node/status");
  });

  it("header_has_the_inbox_bell_with_its_counts", async () => {
    // L3-WP15b: the bell counts unread and waiting items from the registered inbox sources and
    // opens the inbox panel; an item's route opens through store.go.
    const { ShellHeader } = await load();
    const { pushItems } = await import("../notify/inboxSlice");
    const m = mount(<ShellHeader store={store} s={s} />);
    const bell = () => m.host.querySelector<HTMLButtonElement>('button[aria-label^="Inbox, "]');
    expect(bell()?.getAttribute("aria-label")).toBe("Inbox, 0 unread, 0 waiting on you");
    act(() =>
      pushItems("node", [{ id: "node:hermes:1", kind: "node", title: "Hermes failed", detail: "It stopped.", at: 1, route: "node/services", sourceId: "node", sticky: false, read: false }]),
    );
    expect(bell()?.getAttribute("aria-label")).toBe("Inbox, 1 unread, 0 waiting on you");
    act(() => bell()?.click());
    expect(bell()?.getAttribute("aria-expanded")).toBe("true");
    expect(m.host.textContent).toContain("Hermes failed");
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("setup_pill_count_matches_registry", async () => {
    const { ShellHeader, registerSetupCard, card } = await load();
    registerSetupCard(card("node-synced", { order: 1, progress: () => p("done", "Synced.", "local node RPC") }));
    registerSetupCard(card("local-model", { order: 2, progress: () => p("running", "Downloading.", "model status") }));
    registerSetupCard(card("fixture-train-together", { order: 3, progress: () => p("unavailable", "Not in this build.", "L8 round predicate") }));
    const m = mount(<ShellHeader store={store} s={s} />);
    const header = m.host.querySelector("header");
    expect(header).not.toBeNull();
    openAccount(m.host);
    expect(button("Setup 1/3")).toBeDefined();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("high_control_only_cards_follow_useHighControl", async () => {
    const { ShellHeader, registerSetupCard, card, setHighControl } = await load();
    registerSetupCard(card("node-synced", { order: 1, progress: () => p("done", "Synced.", "local node RPC") }));
    registerSetupCard(card("validator-tuning", { order: 2, highControlOnly: true, progress: () => p("todo", "Not set.", "node config") }));
    const m = mount(<ShellHeader store={store} s={s} />);
    openAccount(m.host);
    expect(button("Setup 1/1")).toBeDefined();
    act(() => setHighControl(true));
    expect(button("Setup 1/2")).toBeDefined();
  });

  it("a_route_action_opens_through_store_go", async () => {
    const { ShellHeader, registerSetupCard, card } = await load();
    registerSetupCard(
      card("join-group", {
        order: 1,
        title: "Join a group",
        action: { kind: "route", label: "Open groups", route: "groups/chat" },
        progress: () => p("todo", "No group yet.", "comms roster"),
      }),
    );
    const m = mount(<ShellHeader store={store} s={s} />);
    openAccount(m.host);
    act(() => button("Setup 0/1")?.click());
    expect(document.querySelector('[role="dialog"]')).not.toBeNull();
    act(() => button("Open groups")?.click());
    expect(go).toHaveBeenCalledWith("groups/chat");
  });
});

describe("App mounts the header", () => {
  const flat = readFileSync("src/App.tsx", "utf8").replace(/\{\/\*[\s\S]*?\*\/\}/g, " ").replace(/\s+/g, " ");
  const shell = flat.slice(flat.indexOf("function Shell("), flat.indexOf("function Root()"));

  it("header_once_in_shell_above_banner_and_placeview", () => {
    expect(flat.split("<ShellHeader ").length).toBe(2);
    const header = shell.indexOf("<ShellHeader store={store} s={s} />");
    const banner = shell.indexOf('data-testid="entitlement-banner"');
    const view = shell.indexOf("<PlaceView store={store} s={s} />");
    expect(header).toBeGreaterThan(0);
    expect(banner).toBeGreaterThan(header);
    expect(view).toBeGreaterThan(banner);
  });
});
