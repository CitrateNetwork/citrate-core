// 0.6.0 L3-WP00 characterization: the navigation table (places.ts), pinned at citrate-core a826e441
// and updated by L3-WP09 (four places: Agent, Groups, Node, Marketplace, plus Settings); L3-WP12
// (delete Train, People, Comms) changes it next. A failure here means the route table
// changed: update the expectation only together with that reviewed change, and keep every old
// route resolving (places.ts compatibility rule).
import { describe, it, expect } from "vitest";
import { CANONICAL_ROUTES, HIDDEN_ROUTES, LEGACY_ROUTES, PLACES, ROUTABLE, locate, resolveRoute } from "../../../places";

/** The canonical leaves after L3-WP09 (0.6.0, four places), in table order. At a826e441 there were
 *  33 (six places: hermes, groups, wallet, node, store, settings); WP09 renames and moves them and
 *  adds agent/setup, node/machines and settings/agent's three depths: 34. */
const CANONICAL_TODAY = [
  "agent/chat",
  "agent/work",
  "agent/setup",
  "agent/journal",
  "agent/learn",
  "groups/chat",
  "groups/chat/alerts",
  "groups/members",
  "groups/train",
  "groups/grove",
  "groups/train/live",
  "groups/train/open",
  "groups/train/datasets",
  "groups/train/adapters",
  "groups/train/payouts",
  "groups/alf",
  "node/status",
  "node/machines",
  "node/storage/files",
  "node/storage/memory",
  "node/storage/pins",
  "node/storage/backup",
  "node/wallet",
  "node/services",
  "node/rewards",
  "node/advanced",
  "marketplace/models",
  "marketplace/apps",
  "settings",
  "settings/agent",
  "settings/agent/details",
  "settings/agent/records",
  "settings/connections",
  "settings/work",
  "groups/community",
];

describe("L3-WP00 characterization: places and routes", () => {
  it("four_places_plus_settings_in_order", () => {
    expect(PLACES.map((p) => p.id)).toEqual(["agent", "groups", "node", "marketplace", "settings"]);
    expect(PLACES.map((p) => p.label)).toEqual(["Agent", "Groups", "Node", "Marketplace", "Settings"]);
    // Each place opens on its first tab, except a bare "agent": the pre-0.5.2 Agent route id, which
    // keeps opening Work (LEGACY_ROUTES wins over the place prefix).
    expect(PLACES.map((p) => resolveRoute(p.id)?.route)).toEqual(["agent/work", "groups/chat", "node/status", "marketplace/models", "settings"]);
  });

  it("canonical_route_count", () => {
    expect(CANONICAL_ROUTES.length).toBe(35);
    expect(CANONICAL_ROUTES).toEqual(CANONICAL_TODAY);
    expect(HIDDEN_ROUTES).toEqual({ "groups/community": "groups" });
    // Every canonical leaf opens itself.
    for (const r of CANONICAL_ROUTES) expect(resolveRoute(r), r).toEqual({ route: r });
  });

  it("every_legacy_route_resolves", () => {
    // 47 at a826e441, plus the 18 0.5.x leaves and bare ids WP09 renamed or moved (hermes and its
    // 7 leaves, the 6 groups/rounds leaves, groups/cluster, store and its 2 leaves).
    expect(Object.keys(LEGACY_ROUTES).length).toBe(65);
    for (const [from, to] of Object.entries(LEGACY_ROUTES)) {
      // The redirect lands on a canonical leaf, with the Settings section it names.
      expect(CANONICAL_ROUTES, from).toContain(to.route);
      expect(resolveRoute(from), from).toEqual(to);
      expect(resolveRoute("#/" + from), from).toEqual(to);
      expect(locate(from).route, from).toBe(to.route);
    }
    // The three surfaces 0.6.0 deletes still resolve.
    expect(resolveRoute("train")).toEqual({ route: "groups/train" });
    expect(resolveRoute("people")).toEqual({ route: "groups/members" });
    expect(resolveRoute("comms")).toEqual({ route: "groups/chat/alerts" });
    for (const r of ROUTABLE) expect(resolveRoute(r), r).not.toBeNull();
  });

  it("unknown_route_falls_back_to_agent_chat", () => {
    for (const r of ["", "nope", "hermes/nope", "#/unknown/leaf"]) {
      expect(resolveRoute(r), r).toBeNull();
      expect(locate(r), r).toEqual({ place: "agent", tab: "agent/chat", sub: null, route: "agent/chat" });
    }
  });
});
