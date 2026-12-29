// Four places (0.6.0, L3-WP09): Agent, Groups, Node, Marketplace, plus Settings behind the gear.
// Each place has tabs; a tab may have sub-tabs. Every leaf is a canonical route ("agent/work",
// "node/storage/files", …) that the hash router accepts. Tabs marked highControlOnly show only in
// high-control mode (src/shell/highControl.ts); their routes still open from a direct link.
//
// Compatibility rule: nothing is deleted. Every route id the app used before (dashboard, agent,
// files, train, every 0.5.x "hermes/…", "store/…" and "groups/rounds…" leaf, …) and every
// Settings section that moved keeps working as a deep link and opens its new home. `resolveRoute`
// is the single place that rule lives; `store.go` and the hash handler both go through it. The
// full table is docs/nav/FIVE_PLACE_ROUTE_MAP.md (renamed FOUR_PLACE_ROUTE_MAP.md in L3-WP09b).
//
// This module is pure (no store, no bridge, no React) so the router, the sidebar and the tests
// all read the same table.

export type PlaceId = "agent" | "groups" | "node" | "marketplace" | "settings";

export interface SubTab {
  label: string;
  route: string;
  /** Shown only in high-control mode; the route still opens from a direct link. */
  highControlOnly?: boolean;
}

export interface PlaceTab {
  label: string;
  /** The tab's default leaf route (its first sub-tab, when it has sub-tabs). */
  route: string;
  sub?: SubTab[];
  /** Shown only to ALF members (the claim gates it, as the old ALF nav item was). */
  alfOnly?: boolean;
  /** Shown only in high-control mode; the route still opens from a direct link. */
  highControlOnly?: boolean;
}

export interface Place {
  id: PlaceId;
  label: string;
  /** Two SVG path strings for the 24×24 sidebar glyph. */
  icon: [string, string];
  tabs: PlaceTab[];
}

/** Settings sections that live in Settings › Agent (the old Hermes › Controls): the Controls panel (`hermes`) and the Details sections. */
export const CONTROLS_SETTINGS = ["hermes", "models", "ai", "escalation", "mcp", "web", "terminal", "budgets", "personas"] as const;
/** Settings › Agent › 2 · Details: the Settings sections for the agent, in the design's order (slice 1).
 *  Terminal & folders and Personas & voice came out of Settings › App. */
export const CONTROLS_DETAIL_SETTINGS = ["models", "ai", "escalation", "mcp", "web", "terminal", "budgets", "personas"] as const;
/** The Settings section that moved to Node › Advanced. */
export const NODE_SETTINGS = ["node"] as const;
/** Account-level Settings sections, the only ones Settings keeps. */
export const ACCOUNT_SETTINGS = ["account", "connections", "api", "keys", "billing", "privacy", "app"] as const;

const ROUND_SUBS: SubTab[] = [
  { label: "Matches", route: "groups/train" },
  { label: "Live round", route: "groups/train/live", highControlOnly: true },
  { label: "Open a round", route: "groups/train/open", highControlOnly: true },
  { label: "Datasets", route: "groups/train/datasets", highControlOnly: true },
  { label: "Adapters", route: "groups/train/adapters", highControlOnly: true },
  { label: "Payouts", route: "groups/train/payouts", highControlOnly: true },
];

export const PLACES: Place[] = [
  {
    id: "agent",
    // F-8: the place is "Agent"; the agent's own name comes from L1.
    label: "Agent",
    icon: ["M3 11 L12 3 L21 11 V20 H14 V14 H10 V20 H3 Z", "M0 0"],
    tabs: [
      { label: "Chat", route: "agent/chat" },
      { label: "Work", route: "agent/work" },
      { label: "Setup", route: "agent/setup" },
      { label: "Journal", route: "agent/journal", highControlOnly: true },
      { label: "Learn", route: "agent/learn", highControlOnly: true },
    ],
  },
  {
    id: "groups",
    label: "Groups",
    icon: ["M8 11 A3 3 0 1 0 8 5 A3 3 0 0 0 8 11 Z M2 20 A6 6 0 0 1 14 20", "M16 11 A3 3 0 0 0 16 5 M18 20 A6 6 0 0 0 15 15"],
    tabs: [
      {
        label: "Chat",
        route: "groups/chat",
        // Alerts moves to the inbox with L3-WP15; until then it stays here.
        sub: [
          { label: "Groups", route: "groups/chat" },
          { label: "Alerts", route: "groups/chat/alerts" },
        ],
      },
      { label: "Members", route: "groups/members" },
      // FL design (0.5.4) hub; the round detail sub-tabs are high-control only (0.6.0).
      { label: "Train together", route: "groups/train", sub: ROUND_SUBS },
      { label: "Grove", route: "groups/grove" },
      { label: "ALF", route: "groups/alf", alfOnly: true },
    ],
  },
  {
    id: "node",
    label: "Node",
    icon: ["M4 5 H20 V11 H4 Z M4 13 H20 V19 H4 Z", "M7 8 H7.01 M7 16 H7.01"],
    tabs: [
      { label: "Status", route: "node/status" },
      // The cluster view moved here from Groups; L7 fills in machines.
      { label: "Machines", route: "node/machines" },
      {
        label: "Storage",
        route: "node/storage/files",
        sub: [
          { label: "Files", route: "node/storage/files" },
          { label: "Memory", route: "node/storage/memory" },
          { label: "Pins", route: "node/storage/pins" },
          { label: "Backup", route: "node/storage/backup" },
        ],
      },
      { label: "Wallet", route: "node/wallet" },
      { label: "Services", route: "node/services", highControlOnly: true },
      { label: "Rewards", route: "node/rewards", highControlOnly: true },
      { label: "Advanced", route: "node/advanced", highControlOnly: true },
    ],
  },
  {
    id: "marketplace",
    label: "Marketplace",
    icon: ["M21 8 L12 3 L3 8 V16 L12 21 L21 16 Z", "M3 8 L12 13 L21 8 M12 13 V21"],
    // MCP servers and Agents are L6 / L1 routes, registered through src/shell/routes (lane table 3.2).
    tabs: [
      { label: "Models", route: "marketplace/models" },
      { label: "Apps", route: "marketplace/apps" },
    ],
  },
  {
    id: "settings",
    label: "Settings",
    // A gear: Settings is not a place in the nav list.
    icon: ["M12 15 A3 3 0 1 0 12 9 A3 3 0 0 0 12 15 Z", "M12 2 V5 M12 19 V22 M2 12 H5 M19 12 H22 M4.9 4.9 L7 7 M17 17 L19.1 19.1 M4.9 19.1 L7 17 M17 7 L19.1 4.9"],
    tabs: [
      { label: "Settings", route: "settings" },
      {
        label: "Agent",
        route: "settings/agent",
        // The old Hermes › Controls at its three depths (design slice 1), unchanged inside.
        sub: [
          { label: "1 · Switches", route: "settings/agent" },
          { label: "2 · Details", route: "settings/agent/details" },
          { label: "3 · Records", route: "settings/agent/records" },
        ],
      },
      { label: "Connections", route: "settings/connections" },
      // FL design board 11: terms, consent, the HIC-2 envelope and the payout address.
      { label: "Work", route: "settings/work" },
    ],
  },
];

/** The places the nav lists, in order; Settings is the gear beside them. */
export const NAV_PLACES: readonly Place[] = PLACES.filter((p) => p.id !== "settings");

/** Routable leaves that are deliberately not in any tab strip (Rule 1: not wired enough to list). */
export const HIDDEN_ROUTES: Record<string, PlaceId> = {
  "groups/community": "groups",
};

export interface Redirect {
  route: string;
  /** State that comes with the redirect (which Settings section the new home opens on). */
  patch?: { sSec?: string };
}

/** Every pre-0.6.0 route id, and every Settings section as `settings/<id>`, mapped to its new home. */
export const LEGACY_ROUTES: Record<string, Redirect> = {
  dashboard: { route: "agent/chat" },
  // The pre-0.5.2 Agent surface is Work; a bare "agent" keeps opening it.
  agent: { route: "agent/work" },
  journal: { route: "agent/journal" },
  groups: { route: "groups/chat" },
  comms: { route: "groups/chat/alerts" },
  people: { route: "groups/members" },
  cluster: { route: "node/machines" },
  train: { route: "groups/train" },
  "groups/rounds/matches": { route: "groups/train" },
  community: { route: "groups/community" },
  alf: { route: "groups/alf" },
  wallet: { route: "node/wallet" },
  node: { route: "node/status" },
  files: { route: "node/storage/files" },
  storage: { route: "node/storage/memory" },
  // K4 (#368) routed these as Files hub tabs before the five places reached main.
  pins: { route: "node/storage/pins" },
  backup: { route: "node/storage/backup" },
  commissary: { route: "marketplace/apps" },
  models: { route: "marketplace/models" },
  settings: { route: "settings" },
  connections: { route: "settings/connections" },
  // Earlier name of Node › Rewards (UI truth contract §1: the tab is "Rewards").
  "node/earnings": { route: "node/rewards" },
  // 0.5.2 to 0.5.9 canonical leaves (five places) that 0.6.0 renamed or moved.
  hermes: { route: "agent/chat" },
  "hermes/chat": { route: "agent/chat" },
  "hermes/journal": { route: "agent/journal" },
  "hermes/work": { route: "agent/work" },
  "hermes/learn": { route: "agent/learn" },
  "hermes/controls": { route: "settings/agent" },
  "hermes/controls/details": { route: "settings/agent/details" },
  "hermes/controls/records": { route: "settings/agent/records" },
  "groups/rounds": { route: "groups/train" },
  "groups/rounds/live": { route: "groups/train/live" },
  "groups/rounds/open": { route: "groups/train/open" },
  "groups/rounds/datasets": { route: "groups/train/datasets" },
  "groups/rounds/adapters": { route: "groups/train/adapters" },
  "groups/rounds/payouts": { route: "groups/train/payouts" },
  "groups/cluster": { route: "node/machines" },
  store: { route: "marketplace/apps" },
  "store/apps": { route: "marketplace/apps" },
  "store/models": { route: "marketplace/models" },
  // Settings sections that moved to Settings › Agent. `hermes` is the Controls panel itself
  // (1 · Switches); the rest open 2 · Details on their section.
  "settings/hermes": { route: "settings/agent", patch: { sSec: "hermes" } },
  "settings/models": { route: "settings/agent/details", patch: { sSec: "models" } },
  "settings/ai": { route: "settings/agent/details", patch: { sSec: "ai" } },
  "settings/escalation": { route: "settings/agent/details", patch: { sSec: "escalation" } },
  "settings/mcp": { route: "settings/agent/details", patch: { sSec: "mcp" } },
  "settings/web": { route: "settings/agent/details", patch: { sSec: "web" } },
  "settings/terminal": { route: "settings/agent/details", patch: { sSec: "terminal" } },
  "settings/budgets": { route: "settings/agent/details", patch: { sSec: "budgets" } },
  "settings/personas": { route: "settings/agent/details", patch: { sSec: "personas" } },
  // The design's depth-two ids (design/SLICE1_NOTES.md) open Details on their section.
  "hermes/controls/models": { route: "settings/agent/details", patch: { sSec: "models" } },
  "hermes/controls/providers": { route: "settings/agent/details", patch: { sSec: "ai" } },
  "hermes/controls/escalation": { route: "settings/agent/details", patch: { sSec: "escalation" } },
  "hermes/controls/mcp": { route: "settings/agent/details", patch: { sSec: "mcp" } },
  "hermes/controls/web": { route: "settings/agent/details", patch: { sSec: "web" } },
  "hermes/controls/terminal": { route: "settings/agent/details", patch: { sSec: "terminal" } },
  "hermes/controls/budgets": { route: "settings/agent/details", patch: { sSec: "budgets" } },
  "hermes/controls/personas": { route: "settings/agent/details", patch: { sSec: "personas" } },
  // Node configuration moved to Node › Advanced.
  "settings/node": { route: "node/advanced", patch: { sSec: "node" } },
  // Account-level sections stay in Settings.
  "settings/account": { route: "settings", patch: { sSec: "account" } },
  "settings/connections": { route: "settings/connections" },
  "settings/api": { route: "settings", patch: { sSec: "api" } },
  "settings/keys": { route: "settings", patch: { sSec: "keys" } },
  "settings/billing": { route: "settings", patch: { sSec: "billing" } },
  "settings/privacy": { route: "settings", patch: { sSec: "privacy" } },
  "settings/app": { route: "settings", patch: { sSec: "app" } },
};

/** Every canonical leaf route: each tab, each sub-tab, and the hidden leaves. */
export const CANONICAL_ROUTES: string[] = (() => {
  const out: string[] = [];
  const add = (r: string) => {
    if (!out.includes(r)) out.push(r);
  };
  for (const p of PLACES) {
    for (const t of p.tabs) {
      add(t.route);
      for (const st of t.sub ?? []) add(st.route);
    }
  }
  for (const r of Object.keys(HIDDEN_ROUTES)) add(r);
  return out;
})();

/** A bare place id ("node", "marketplace") or a tab with sub-tabs ("node/storage") opens its first leaf. */
const PREFIX_ROUTES: Record<string, string> = (() => {
  const out: Record<string, string> = {};
  for (const p of PLACES) {
    out[p.id] = p.tabs[0].route;
    for (const t of p.tabs) {
      if (!t.sub) continue;
      const prefix = t.sub[0].route.split("/").slice(0, -1).join("/");
      if (prefix && !(prefix in out)) out[prefix] = t.route;
    }
  }
  return out;
})();

/**
 * Where a route opens. A canonical leaf opens itself; an old route id or a moved Settings section
 * opens its new home; a bare place id opens its first tab. Unknown input returns null (the caller
 * decides; the hash router ignores it, as it ignored unknown ids before).
 */
export function resolveRoute(input: string): Redirect | null {
  const r = (input || "").replace(/^#?\/?/, "").replace(/\/+$/, "");
  if (!r) return null;
  if (CANONICAL_ROUTES.includes(r)) return { route: r };
  if (r in LEGACY_ROUTES) return LEGACY_ROUTES[r];
  if (r in PREFIX_ROUTES) return { route: PREFIX_ROUTES[r] };
  return null;
}

/** Every string the hash router accepts. */
export const ROUTABLE: string[] = [...CANONICAL_ROUTES, ...Object.keys(LEGACY_ROUTES), ...Object.keys(PREFIX_ROUTES)];

/**
 * The built-in tables as this module declares them, before any lane registration (L0-WP08). The
 * SEAM-ROUTES characterization records these, so a route a lane registers never changes a fixture.
 */
export const BUILTIN_CANONICAL_ROUTES: readonly string[] = Object.freeze([...CANONICAL_ROUTES]);
export const BUILTIN_ROUTABLE: readonly string[] = Object.freeze([...ROUTABLE]);

/** Every route a built-in sub-tab strip holds, and each of their parents below a place
 *  ("node/storage", "node/storage/files", "groups/train", …). */
const SUB_STRIP_ROUTES: ReadonlySet<string> = (() => {
  const out = new Set<string>();
  for (const p of PLACES) {
    for (const t of p.tabs) {
      if (!t.sub) continue;
      for (const r of [t.route, ...t.sub.map((st) => st.route)]) {
        const segs = r.split("/");
        for (let i = 2; i <= segs.length; i++) out.add(segs.slice(0, i).join("/"));
      }
    }
  }
  return out;
})();

/** The built-in sub-tab strip route a route sits under ("node/storage" for "node/storage/x"), or
 *  null. A registered route there would show as a top-level tab, outside that strip, so the
 *  registry refuses it. */
export function subStripOf(route: string): string | null {
  const segs = route.split("/");
  for (let i = segs.length - 1; i >= 2; i--) {
    const prefix = segs.slice(0, i).join("/");
    if (SUB_STRIP_ROUTES.has(prefix)) return prefix;
  }
  return null;
}

/** A tab's place in its strip: built-in tabs are 10, 20, 30, … in PLACES order. */
const TAB_ORDER = new Map<PlaceTab, number>();
for (const p of PLACES) p.tabs.forEach((t, i) => TAB_ORDER.set(t, (i + 1) * 10));

/**
 * L0-WP08: add a route a lane registered. Only src/shell/routes/registry.ts calls this, after it
 * refused anything built-in, taken or malformed. With a tab, the tab joins its place's strip after
 * every tab of lower or equal order; without one, the route is a hidden leaf of its place. Either
 * way it becomes canonical and routable, and its register (charter unless the lane says
 * instrument) is recorded for registerFor. The arrays and records here change in place, so every
 * importer (the sidebar, the hash router, App.tsx's register) sees the route.
 */
export function extendPlaces(route: string, place: PlaceId, tab?: { label: string; order: number }, register: Register = "charter"): void {
  const p = PLACES.find((x) => x.id === place);
  if (!p) throw new Error(`no place "${place}"`);
  REGISTER_BY_ROUTE[route] = register;
  if (tab) {
    const t: PlaceTab = { label: tab.label, route };
    const at = p.tabs.findIndex((x) => (TAB_ORDER.get(x) ?? 0) > tab.order);
    TAB_ORDER.set(t, tab.order);
    p.tabs.splice(at < 0 ? p.tabs.length : at, 0, t);
  } else {
    HIDDEN_ROUTES[route] = place;
  }
  CANONICAL_ROUTES.push(route);
  ROUTABLE.push(route);
}

export interface Location {
  place: PlaceId;
  /** The active tab's default route (null for a hidden leaf). */
  tab: string | null;
  /** The active sub-tab route, when the tab has sub-tabs. */
  sub: string | null;
  /** The canonical leaf being shown. */
  route: string;
}

/** Locate any route (canonical, old or unknown) in the four places and Settings. Unknown falls back to Agent › Chat. */
export function locate(input: string): Location {
  const leaf = resolveRoute(input)?.route ?? "agent/chat";
  for (const p of PLACES) {
    for (const t of p.tabs) {
      if (t.route === leaf) return { place: p.id, tab: t.route, sub: t.sub ? leaf : null, route: leaf };
      for (const st of t.sub ?? []) {
        if (st.route === leaf) return { place: p.id, tab: t.route, sub: st.route, route: leaf };
      }
    }
  }
  const hidden = HIDDEN_ROUTES[leaf];
  if (hidden) return { place: hidden, tab: null, sub: null, route: leaf };
  return { place: "agent", tab: "agent/chat", sub: null, route: "agent/chat" };
}

/** The tabs a member sees on a place: ALF only for members, high-control tabs only in high-control mode. */
export function visibleTabs(place: Place, alfMember: boolean, highControl = false): PlaceTab[] {
  return place.tabs.filter((t) => (!t.alfOnly || alfMember) && (!t.highControlOnly || highControl));
}

/** The sub-tabs a member sees on a tab (high-control ones only in high-control mode). */
export function visibleSubTabs(tab: PlaceTab, highControl = false): SubTab[] {
  return (tab.sub ?? []).filter((st) => !st.highControlOnly || highControl);
}

/** The Settings section a place shows: the requested one when it belongs there, else the first. */
export function sectionFor(allowed: readonly string[], requested: string): string {
  return allowed.includes(requested) ? requested : allowed[0];
}

// Instrument = dark live telemetry; Charter = light civic/document (from the design's REG map).
export type Register = "instrument" | "charter";
export const REGISTERS: readonly Register[] = Object.freeze(["instrument", "charter"]);
const REGISTER_BY_ROUTE: Record<string, Register> = {
  "agent/chat": "instrument",
  "agent/work": "charter",
  "agent/setup": "charter",
  "agent/journal": "charter",
  "agent/learn": "charter",
  "groups/chat": "charter",
  "groups/chat/alerts": "charter",
  "groups/members": "charter",
  "groups/train": "instrument",
  "groups/train/live": "instrument",
  "groups/train/open": "charter",
  "groups/train/datasets": "charter",
  "groups/train/adapters": "charter",
  "groups/train/payouts": "charter",
  "groups/alf": "charter",
  "groups/community": "charter",
  "groups/grove": "charter",
  "node/status": "instrument",
  "node/machines": "instrument",
  "node/storage/files": "instrument",
  "node/storage/memory": "instrument",
  "node/storage/pins": "instrument",
  "node/storage/backup": "instrument",
  "node/wallet": "instrument",
  "node/services": "instrument",
  "node/rewards": "instrument",
  "node/advanced": "charter",
  "marketplace/models": "instrument",
  "marketplace/apps": "charter",
  settings: "charter",
  "settings/agent": "charter",
  "settings/agent/details": "charter",
  "settings/agent/records": "charter",
  "settings/connections": "charter",
  "settings/work": "charter",
};

export function registerFor(route: string): Register {
  return REGISTER_BY_ROUTE[locate(route).route] ?? "charter";
}
