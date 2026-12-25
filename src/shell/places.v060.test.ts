// L3-WP09 (0.6.0): four places (Agent, Groups, Node, Marketplace) plus the Settings gear, and the
// 0.6.0 route table. The expected homes below are written out by hand from the lane file's target
// table (lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md, L3-WP09), not derived from LEGACY_ROUTES, so a
// wrong redirect fails here.
import { describe, expect, it } from "vitest";
import { CANONICAL_ROUTES, NAV_PLACES, PLACES, ROUTABLE, locate, registerFor, resolveRoute, visibleSubTabs, visibleTabs } from "./places";
import { surfaceFor } from "./PlaceView";
import { Cluster, Commissary, Dashboard, Models, Wallet } from "../surfaces";
import { HermesControls } from "../surfaces/hermes/HermesControls";
import { HermesWork } from "../surfaces/hermes/HermesWork";
import { RoundsRoute } from "../fl/RoundsRoute";
import { SetupPage } from "../setup/SetupPage";
import type { Store } from "./store";
import type { AppState } from "./state";

// Every string the 0.5.9 hash router accepted (ROUTABLE at a826e441, 80 strings), and where it
// opens in 0.6.0. A Settings section patch is checked separately below.
const HOME_0_5_9: Record<string, string> = {
  agent: "agent/work", alf: "groups/alf", backup: "node/storage/backup", cluster: "node/machines",
  commissary: "marketplace/apps", comms: "groups/chat/alerts", community: "groups/community",
  connections: "settings/connections", dashboard: "agent/chat", files: "node/storage/files", groups: "groups/chat",
  "groups/alf": "groups/alf", "groups/chat": "groups/chat", "groups/chat/alerts": "groups/chat/alerts",
  "groups/cluster": "node/machines", "groups/community": "groups/community", "groups/members": "groups/members",
  "groups/rounds": "groups/train", "groups/rounds/adapters": "groups/train/adapters",
  "groups/rounds/datasets": "groups/train/datasets", "groups/rounds/live": "groups/train/live",
  "groups/rounds/matches": "groups/train", "groups/rounds/open": "groups/train/open",
  "groups/rounds/payouts": "groups/train/payouts", hermes: "agent/chat", "hermes/chat": "agent/chat",
  "hermes/controls": "settings/agent", "hermes/controls/budgets": "settings/agent/details",
  "hermes/controls/details": "settings/agent/details", "hermes/controls/escalation": "settings/agent/details",
  "hermes/controls/mcp": "settings/agent/details", "hermes/controls/models": "settings/agent/details",
  "hermes/controls/personas": "settings/agent/details", "hermes/controls/providers": "settings/agent/details",
  "hermes/controls/records": "settings/agent/records", "hermes/controls/terminal": "settings/agent/details",
  "hermes/controls/web": "settings/agent/details", "hermes/journal": "agent/journal", "hermes/learn": "agent/learn",
  "hermes/work": "agent/work", journal: "agent/journal", models: "marketplace/models", node: "node/status",
  "node/advanced": "node/advanced", "node/earnings": "node/rewards", "node/rewards": "node/rewards",
  "node/services": "node/services", "node/status": "node/status", "node/storage": "node/storage/files",
  "node/storage/backup": "node/storage/backup", "node/storage/files": "node/storage/files",
  "node/storage/memory": "node/storage/memory", "node/storage/pins": "node/storage/pins", people: "groups/members",
  pins: "node/storage/pins", settings: "settings", "settings/account": "settings", "settings/ai": "settings/agent/details",
  "settings/api": "settings", "settings/app": "settings", "settings/billing": "settings",
  "settings/budgets": "settings/agent/details", "settings/connections": "settings/connections",
  "settings/escalation": "settings/agent/details", "settings/hermes": "settings/agent", "settings/keys": "settings",
  "settings/mcp": "settings/agent/details", "settings/models": "settings/agent/details", "settings/node": "node/advanced",
  "settings/personas": "settings/agent/details", "settings/privacy": "settings", "settings/terminal": "settings/agent/details",
  "settings/web": "settings/agent/details", "settings/work": "settings/work", storage: "node/storage/memory",
  store: "marketplace/apps", "store/apps": "marketplace/apps", "store/models": "marketplace/models",
  train: "groups/train", wallet: "node/wallet",
};

const INSTRUMENT = new Set([
  "agent/chat", "groups/train", "groups/train/live", "node/status", "node/machines", "node/storage/files",
  "node/storage/memory", "node/storage/pins", "node/storage/backup", "node/wallet", "node/services", "node/rewards",
  "marketplace/models",
]);

const labels = (id: string, alf = false, hc = false) => visibleTabs(PLACES.find((p) => p.id === id)!, alf, hc).map((t) => t.label);

describe("L3-WP09 four places", () => {
  it("four_places_plus_gear", () => {
    expect(NAV_PLACES.map((p) => p.id)).toEqual(["agent", "groups", "node", "marketplace"]);
    expect(NAV_PLACES.map((p) => p.label)).toEqual(["Agent", "Groups", "Node", "Marketplace"]);
    // Settings is the gear beside the nav list, not a place in it.
    expect(PLACES.map((p) => p.id)).toEqual(["agent", "groups", "node", "marketplace", "settings"]);
    expect(PLACES.map((p) => resolveRoute(p.id)?.route)).toEqual(["agent/work", "groups/chat", "node/status", "marketplace/models", "settings"]);
  });

  it("place_label_agent_not_hermes", () => {
    for (const p of PLACES) {
      expect(p.label).not.toMatch(/hermes/i);
      for (const t of p.tabs) {
        expect(t.label, t.route).not.toMatch(/hermes/i);
        for (const st of t.sub ?? []) expect(st.label, st.route).not.toMatch(/hermes/i);
      }
    }
    for (const r of CANONICAL_ROUTES) expect(r).not.toMatch(/^(hermes|store|wallet)(\/|$)|groups\/(rounds|cluster)/);
  });

  it("every_0_5_9_routable_string_resolves", () => {
    expect(Object.keys(HOME_0_5_9)).toHaveLength(80);
    for (const [from, to] of Object.entries(HOME_0_5_9)) {
      expect(resolveRoute(from)?.route, from).toBe(to);
      expect(resolveRoute("#/" + from)?.route, from).toBe(to);
      expect(CANONICAL_ROUTES, from).toContain(to);
      expect(ROUTABLE, from).toContain(from);
    }
    // Moved Settings sections open on their section.
    expect(resolveRoute("#/hermes/controls/mcp")).toEqual({ route: "settings/agent/details", patch: { sSec: "mcp" } });
    expect(resolveRoute("hermes/controls/providers")).toEqual({ route: "settings/agent/details", patch: { sSec: "ai" } });
    expect(resolveRoute("settings/hermes")).toEqual({ route: "settings/agent", patch: { sSec: "hermes" } });
    expect(resolveRoute("settings/node")).toEqual({ route: "node/advanced", patch: { sSec: "node" } });
    for (const r of ROUTABLE) expect(resolveRoute(r), r).not.toBeNull();
  });

  it("no_route_resolves_to_deleted_surface", () => {
    const store = { go() {} } as unknown as Store;
    const s = { sSec: "account" } as AppState;
    for (const r of CANONICAL_ROUTES) {
      const el = surfaceFor(r, store, s) as { type?: unknown } | null;
      expect(el, r).toBeTruthy();
      // Only Agent › Chat is the Dashboard; any other route landing there fell through the switch.
      if (r !== "agent/chat") expect(el?.type, r).not.toBe(Dashboard);
    }
  });

  it("moved_routes_keep_their_surface_and_its_0_5_x_route", () => {
    const store = { go() {} } as unknown as Store;
    const s = { sSec: "account" } as AppState;
    const el = (r: string) => surfaceFor(r, store, s) as { type: unknown; props: { route?: string } };
    const want: [string, unknown, string | undefined][] = [
      ["agent/work", HermesWork, undefined],
      ["agent/setup", SetupPage, undefined],
      ["node/machines", Cluster, undefined],
      ["node/wallet", Wallet, undefined],
      ["marketplace/apps", Commissary, undefined],
      ["marketplace/models", Models, undefined],
      // HermesControls and RoundsRoute key their view on the 0.5.x route; PlaceView maps it back.
      ["settings/agent", HermesControls, "hermes/controls"],
      ["settings/agent/details", HermesControls, "hermes/controls/details"],
      ["settings/agent/records", HermesControls, "hermes/controls/records"],
      ["groups/train", RoundsRoute, "groups/rounds"],
      ["groups/train/live", RoundsRoute, "groups/rounds/live"],
      ["groups/train/payouts", RoundsRoute, "groups/rounds/payouts"],
    ];
    for (const [r, type, route] of want) {
      expect(el(r).type, r).toBe(type);
      expect(el(r).props.route, r).toBe(route);
    }
  });

  it("register_for_every_canonical_route", () => {
    for (const r of CANONICAL_ROUTES) expect(registerFor(r), r).toBe(INSTRUMENT.has(r) ? "instrument" : "charter");
    for (const r of INSTRUMENT) expect(CANONICAL_ROUTES, r).toContain(r);
    // An old id takes its new home's register.
    expect(registerFor("hermes/chat")).toBe("instrument");
    expect(registerFor("store/apps")).toBe("charter");
  });

  it("unknown_falls_back_to_agent_chat", () => {
    for (const r of ["", "nope", "hermes/nope", "#/unknown/leaf", "store/nope"]) {
      expect(resolveRoute(r), r).toBeNull();
      expect(locate(r), r).toEqual({ place: "agent", tab: "agent/chat", sub: null, route: "agent/chat" });
    }
  });

  it("high_control_tabs_hidden_when_off", () => {
    // 0.6.2 (A-02): "Agents" is L1's registered agent/identity tab (order 35, after Setup).
    expect(labels("agent")).toEqual(["Chat", "Work", "Setup", "Agents"]);
    expect(labels("agent", false, true)).toEqual(["Chat", "Work", "Setup", "Agents", "Journal", "Learn"]);
    expect(labels("groups")).toEqual(["Chat", "Members", "Train together", "Grove"]);
    expect(labels("groups", true)).toEqual(["Chat", "Members", "Train together", "Grove", "ALF"]);
    expect(labels("node")).toEqual(["Status", "Machines", "Storage", "Wallet"]);
    expect(labels("node", false, true)).toEqual(["Status", "Machines", "Storage", "Wallet", "Services", "Rewards", "Advanced"]);
    expect(labels("marketplace")).toEqual(["Models", "Apps"]);
    expect(labels("settings")).toEqual(["Settings", "Agent", "Connections", "Work"]);
    const train = PLACES.find((p) => p.id === "groups")!.tabs.find((t) => t.route === "groups/train")!;
    expect(visibleSubTabs(train).map((t) => t.label)).toEqual(["Matches"]);
    expect(visibleSubTabs(train, true).map((t) => t.label)).toEqual(["Matches", "Live round", "Open a round", "Datasets", "Adapters", "Payouts"]);
    // A hidden tab's route still opens from a direct link, in its place.
    expect(locate("node/advanced")).toEqual({ place: "node", tab: "node/advanced", sub: null, route: "node/advanced" });
    expect(locate("hermes/journal").route).toBe("agent/journal");
  });
});
