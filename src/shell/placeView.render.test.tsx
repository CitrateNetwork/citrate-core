// Navigation (0.5.2 five places, 0.6.0 four places, L3-WP09): each place renders its tab strip and
// the existing surface for the tab. Tabs with no content yet render an honest "not available yet"
// state, never invented data. High-control-only tabs leave the strip unless high-control mode is on.
import { describe, expect, it, vi } from "vitest";
import * as flags from "./flags";
import { renderToStaticMarkup } from "react-dom/server";
import { WagmiProvider } from "wagmi";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { wagmiConfig } from "../wagmi";
import { PlaceView } from "./PlaceView";
import { Sidebar } from "./Sidebar";
import { store } from "./store";
import { freshState, type AppState } from "./state";
import { locate } from "./places";
import { setHighControl } from "./highControl";
import { registeredRoutes, surfaceForRoute } from "./routes/registry";
import { agentSessions, resetAgentSessions } from "../agent/sessions/sessionsRuntime";
import { emptySessions, withOpened, withSession } from "../agent/sessions/sessionsModel";

/** Render with high-control mode on (the toggle comes with L3-WP10), then turn it off again. */
function withHighControl<T>(f: () => T): T {
  setHighControl(true);
  try {
    return f();
  } finally {
    setHighControl(false);
  }
}

function at(route: string, patch: Partial<AppState> = {}): AppState {
  const s = freshState("p1");
  return { ...s, stage: "done", route, ...patch };
}

// The app's real providers (Agent › Chat reads the chain through wagmi). A static render runs no
// effects, so nothing is fetched.
const html = (route: string, patch: Partial<AppState> = {}) =>
  renderToStaticMarkup(
    <WagmiProvider config={wagmiConfig}>
      <QueryClientProvider client={new QueryClient()}>
        <PlaceView store={store} s={at(route, patch)} />
      </QueryClientProvider>
    </WagmiProvider>,
  );

/** The labels of the tabs lanes registered in their src/shell/routes/l<N>.tsx (L0-WP08) on the
 *  place this markup shows. This suite pins the built-in strips, so those tabs are left out (the
 *  lane's own tests pin them). A place never shows two tabs with one label (the registry refuses
 *  it), so a label names one tab. */
function laneTabLabels(markup: string): Set<string> {
  const route = markup.match(/data-surface="([^"]*)"/)?.[1];
  const place = route === undefined ? null : locate(route).place;
  const out = new Set<string>();
  for (const r of registeredRoutes()) {
    const tab = surfaceForRoute(r)?.tab;
    if (tab && tab.place === place) out.add(tab.label);
  }
  return out;
}

/** A button's text as the user reads it: renderToStaticMarkup escapes &, <, >, " and '. */
const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', "#x27": "'", "#39": "'" };
const text = (html: string) => html.replace(/&(amp|lt|gt|quot|#x27|#39);/g, (_, e: string) => ENTITIES[e]);

/** The labels of a rendered tab strip's built-in tabs, in order, as the place would show them with
 *  no lane tabs: the place strip appears only for more than one tab (PlaceView), so a place with one
 *  built-in tab, whose strip shows only because a lane added a tab, has no built-in strip. */
function tabs(markup: string, list: "place-tabs" | "place-subtabs"): string[] {
  const m = markup.match(new RegExp(`<div[^>]*data-testid="${list}"[^>]*>(.*?)</div>`));
  if (!m) return [];
  const lane = laneTabLabels(markup);
  const all = [...m[1].matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((x) => text(x[1]));
  const builtIn = all.filter((l) => !lane.has(l));
  return list === "place-tabs" && builtIn.length < all.length && builtIn.length <= 1 ? [] : builtIn;
}

/** The selected tab labels in the place strip and the sub-tab strip (surfaces' own tabs are ignored). */
function selected(markup: string): string[] {
  const out: string[] = [];
  for (const list of ["place-tabs", "place-subtabs"]) {
    const m = markup.match(new RegExp(`<div[^>]*data-testid="${list}"[^>]*>(.*?)</div>`));
    if (m) out.push(...[...m[1].matchAll(/<button[^>]*aria-selected="true"[^>]*>([^<]*)<\/button>/g)].map((x) => text(x[1])));
  }
  return out;
}

describe("Agent", () => {
  it("badges the Chat tab with approvals waiting in agent sessions, from any Agent tab (0.6.2, A-04)", () => {
    expect(html("agent/work")).not.toContain("awaiting your review");
    const a = withOpened(emptySessions(), "goose", "goose");
    agentSessions.set(withSession(a.state, a.id!, (x) => ({ ...x, pendingApprovals: 2 })));
    try {
      expect(html("agent/work")).toContain('aria-label="2 awaiting your review"');
    } finally {
      resetAgentSessions();
    }
  });

  it("shows Chat, Work, Setup with Chat selected on the old dashboard route; Journal and Learn in high-control mode", () => {
    const h = html("dashboard");
    expect(tabs(h, "place-tabs")).toEqual(["Chat", "Work", "Setup"]);
    expect(selected(h)).toEqual(["Chat"]);
    expect(h).toContain('data-surface="agent/chat"');
    expect(tabs(withHighControl(() => html("dashboard")), "place-tabs")).toEqual(["Chat", "Work", "Setup", "Journal", "Learn"]);
  });

  it("Work hosts the Agent surface and Journal the Journal surface", () => {
    expect(html("agent")).toContain('data-surface="agent/work"');
    expect(selected(html("agent"))).toEqual(["Work"]);
    expect(html("journal")).toContain('data-surface="agent/journal"');
    expect(selected(withHighControl(() => html("journal")))).toEqual(["Journal"]);
  });

  it("Setup is the setup checklist page", () => {
    const h = html("agent/setup");
    expect(h).toContain('data-surface="agent/setup"');
    expect(h).toContain('data-testid="setup-page"');
    expect(selected(h)).toEqual(["Setup"]);
  });

  it("Work composes the Agent surface with daemons and the daemon run log, without the chat or the learning panel", () => {
    const h = html("hermes/work");
    expect(h).toContain('data-surface="agent/work"');
    expect(h).toContain("Awaiting your review");
    expect(h).toContain('data-testid="daemons-panel"');
    expect(h).toContain('data-testid="daemon-run-log"');
    expect(h).toContain('data-testid="approval-records-link"');
    // Chat lives on Agent › Chat, learning on Agent › Learn, MCP servers on Settings › Agent › Details.
    expect(h).not.toContain('data-testid="agent-chat"');
    expect(h).not.toContain('data-testid="learned-panel"');
    expect(h).not.toContain('data-testid="hermes-mcp-card"');
    // Ruling 5: daemons never show "0 SALT" (the desktop wording is covered in panels.test.tsx).
    expect(h).not.toMatch(/\d\s*SALT/);
  });

  it("Work carries the approvals badge in the tab strip when approvals wait", async () => {
    const { agentSlice } = await import("./slices/agent");
    const before = agentSlice.get().approvals;
    agentSlice.set({ approvals: [{ id: "a1", kind: "code", summary: "Write a file" }] });
    try {
      const h = html("agent/chat");
      expect(h).toMatch(/data-testid="place-tabs"[\s\S]*?Work[\s\S]*?aria-label="1 awaiting your review"/);
    } finally {
      agentSlice.set({ approvals: before });
    }
  });

  it("Learn holds learned skills and Teach Hermes, knowledge import and the training opt-in", () => {
    const h = html("hermes/learn");
    expect(h).toContain('data-surface="agent/learn"');
    expect(h).not.toContain('data-not-available="agent/learn"');
    expect(h).toContain('data-testid="learned-panel"');
    expect(h).toContain('data-testid="learn-knowledge-import"');
    expect(h).toContain('data-testid="fl-trajectories"');
    expect(h).toContain("Group rounds not live yet");
  });

  it("Settings › Agent (the old Controls) has three depths as sub-tabs, Switches selected on hermes/controls", () => {
    const h = html("hermes/controls");
    expect(h).toContain('data-surface="settings/agent"');
    expect(tabs(h, "place-subtabs")).toEqual(["1 · Switches", "2 · Details", "3 · Records"]);
    expect(selected(h)).toEqual(["Agent", "1 · Switches"]);
    expect(h.match(/data-testid="hermes-controls"/g)?.length).toBe(1);
    // Depth one is only the switches: no Settings section is mounted under it.
    expect(h).not.toContain("Provider keys");
  });

  it("settings/hermes still opens the switches", () => {
    const h = html("settings/hermes", { sSec: "hermes" });
    expect(selected(h)).toEqual(["Agent", "1 · Switches"]);
    expect(h).toContain('data-testid="hermes-controls"');
  });

  it("Details hosts the Settings sections for Hermes, and nothing account-level", () => {
    const h = html("hermes/controls/details", { sSec: "escalation" });
    expect(selected(h)).toEqual(["Agent", "2 · Details"]);
    expect(h).not.toContain('data-testid="hermes-controls"');
    for (const label of ["Providers &amp; keys", "Escalation &amp; spend caps", "MCP servers", "Web search &amp; decisions", "Terminal &amp; folders", "Budgets", "Personas &amp; voice"]) expect(h).toContain(label);
    for (const label of ["Account &amp; RBAC", "Memberships &amp; billing", "Node configuration", "Hermes controls"]) expect(h).not.toContain(label);
  });

  it("Details › MCP servers shows Hermes's connected tools and the member's own servers", () => {
    const h = html("hermes/controls/details", { sSec: "mcp" });
    expect(h).toContain('data-testid="hermes-mcp-card"');
  });

  it("Details opens on its first section when the stored one is not a Details section", () => {
    const h = html("hermes/controls/details", { sSec: "account" });
    // D-11: Models (the governed vendor connections) is the first Details section.
    expect(h).toContain('data-testid="models-settings"');
  });

  it("Records hosts the third depth", () => {
    const h = html("hermes/controls/records");
    expect(selected(h)).toEqual(["Agent", "3 · Records"]);
    expect(h).toContain('data-testid="controls-records"');
  });
});

describe("Groups", () => {
  it("keeps the mint and game reachable from the Grove tab", () => {
    const h = html("groups/grove");
    expect(selected(h)).toEqual(["Grove"]);
    expect(h).toContain("Review home mint");
    expect(h).toContain("Open The Grove");
    expect(h).not.toContain("pending backend · illustrative");
  });
  it("shows Chat, Members, Train together, with Groups and Alerts under Chat", () => {
    const h = html("groups");
    expect(tabs(h, "place-tabs")).toEqual(["Chat", "Members", "Train together", "Grove"]);
    expect(tabs(h, "place-subtabs")).toEqual(["Groups", "Alerts"]);
    expect(selected(h)).toEqual(["Chat", "Groups"]);
  });

  it("the old Training, Members, Cluster and Alerts routes open their tabs", () => {
    // The round sub-tabs show only in high-control mode; Matches is the tab itself.
    expect(selected(html("train"))).toEqual(["Train together"]);
    expect(tabs(html("train"), "place-subtabs")).toEqual([]);
    expect(selected(withHighControl(() => html("train")))).toEqual(["Train together", "Matches"]);
    expect(tabs(withHighControl(() => html("groups/rounds/live")), "place-subtabs")).toEqual(["Matches", "Live round", "Open a round", "Datasets", "Adapters", "Payouts"]);
    expect(html("groups/rounds/live")).toContain('data-surface="groups/train/live"');
    expect(selected(html("people"))).toEqual(["Members"]);
    // The cluster view moved to Node › Machines.
    expect(selected(html("cluster"))).toEqual(["Machines"]);
    expect(html("groups/cluster")).toContain('data-surface="node/machines"');
    expect(selected(html("comms"))).toEqual(["Chat", "Alerts"]);
    expect(html("comms")).toContain('data-surface="groups/chat/alerts"');
  });

  it("ALF is a tab only for ALF members", () => {
    expect(tabs(html("groups", { alfMember: true }), "place-tabs")).toContain("ALF");
    expect(tabs(html("groups", { alfMember: false }), "place-tabs")).not.toContain("ALF");
  });
});

describe("Wallet", () => {
  it("is the Wallet surface, now a Node tab", () => {
    const h = html("wallet");
    expect(h).toContain('data-surface="node/wallet"');
    expect(selected(h)).toEqual(["Wallet"]);
  });
});

describe("Node", () => {
  it("separates the network dashboard from Agent and waits for a fresh status", () => {
    const dash = html("node/dashboard", { node: "validating", nodeStatusAt: null });
    expect(dash).toContain('aria-label="Network dashboard"');
    expect(dash).toContain("Waiting for local height");
    expect(dash).not.toContain("validator active");
    expect(tabs(dash, "place-tabs")).toEqual([]);
    expect(html("agent/chat")).not.toContain("Registered validators");
  });
  it("shows Status, Machines, Storage, Wallet with Status selected on the old node route; Services, Rewards, Advanced in high-control mode", () => {
    const h = html("node");
    expect(tabs(h, "place-tabs")).toEqual(["Status", "Machines", "Storage", "Wallet"]);
    expect(tabs(withHighControl(() => html("node")), "place-tabs")).toEqual(["Status", "Machines", "Storage", "Wallet", "Services", "Rewards", "Advanced"]);
    expect(selected(h)).toEqual(["Status"]);
    expect(h).toContain('data-surface="node/status"');
  });

  it("Services renders the services registry snapshot (K1a-2); Rewards renders the K3 Rewards tab", () => {
    const services = html("node/services");
    expect(services).not.toContain("data-not-available");
    expect(services).toContain('data-testid="node-services"');
    const rewards = html("node/rewards");
    expect(rewards).not.toContain("data-not-available");
    expect(rewards).toContain('data-node-tab="rewards"');
  });

  it("the earlier node/earnings route opens Rewards", () => {
    const h = html("node/earnings");
    // Rewards is high-control only: the direct link still opens it, outside the strip.
    expect(selected(h)).toEqual([]);
    expect(selected(withHighControl(() => html("node/earnings")))).toEqual(["Rewards"]);
    expect(h).toContain('data-node-tab="rewards"');
    expect(h).not.toContain(">Earnings<");
  });

  it("K3: Status and Advanced render the Node page tabs, with one Services implementation", () => {
    expect(html("node/status")).toContain('data-node-tab="status"');
    expect(html("node/advanced")).toContain('data-node-tab="advanced"');
    // The registry-backed Services tab (K1a-2) is the only one: the Node page has no second list.
    expect(html("node/status")).not.toContain('data-testid="node-services"');
  });

  it("Storage holds Files, Memory, Pins and Backup (K4); the old files, storage, pins and backup routes open them", () => {
    const f = html("files");
    expect(tabs(f, "place-subtabs")).toEqual(["Files", "Memory", "Pins", "Backup"]);
    expect(selected(f)).toEqual(["Storage", "Files"]);
    expect(selected(html("storage"))).toEqual(["Storage", "Memory"]);
    // K4 shipped real Pins and Backup surfaces: no "not available" card any more.
    expect(html("node/storage/pins")).not.toContain("data-not-available");
    expect(selected(html("pins"))).toEqual(["Storage", "Pins"]);
    expect(html("node/storage/backup")).not.toContain("data-not-available");
    expect(selected(html("backup"))).toEqual(["Storage", "Backup"]);
  });

  it("Advanced hosts Node configuration from Settings, and only that", () => {
    const h = html("node/advanced", { sSec: "account" });
    expect(h).toContain("Node configuration");
    expect(h).not.toContain("Account &amp; RBAC");
  });
});

describe("Marketplace", () => {
  it("shows Models and Apps; the old commissary and models routes open them", () => {
    const h = html("commissary");
    expect(tabs(h, "place-tabs")).toEqual(["Models", "Apps"]);
    expect(selected(h)).toEqual(["Apps"]);
    expect(selected(html("models"))).toEqual(["Models"]);
  });
});

describe("Settings", () => {
  it("keeps only the account-level sections, even if a moved section was last open", () => {
    const h = html("settings", { sSec: "ai" });
    for (const label of ["Account &amp; RBAC", "Connections", "API endpoints &amp; keys", "Keys &amp; security", "Memberships &amp; billing", "Privacy &amp; recovery", "App"]) expect(h).toContain(label);
    for (const label of ["Hermes controls", "Providers &amp; keys", "Escalation &amp; spend caps", "MCP servers", "Web search &amp; decisions", "Terminal &amp; folders", "Personas &amp; voice", "Node configuration"]) expect(h).not.toContain(">" + label + "<");
  });
});

describe("Sidebar", () => {
  const side = (route: string, patch: Partial<AppState> = {}) => renderToStaticMarkup(<Sidebar store={store} s={at(route, patch)} />);
  const items = (markup: string) => [...markup.matchAll(/<a[^>]*href="#\/([^"]*)"[^>]*>.*?<span[^>]*>([^<]*)<\/span>/g)].map((m) => [m[1], m[2]]);

  it("opens with Dashboard, My home, Groups first, then the three shortcuts before Settings", () => {
    expect(items(side("dashboard"))).toEqual([
      ["node/dashboard", "Dashboard"],
      ["settings/home", "My home"],
      ["groups/chat", "Groups"],
      ["agent/chat", "Agent"],
      ["node/status", "Node"],
      ["marketplace/models", "Marketplace"],
      ["groups/grove", "The Grove"],
      ["groups/train", "Train together"],
      ["node/machines", "Machines"],
      ["settings/connections", "Connections"],
      ["settings", "Settings"],
    ]);
  });

  it("names the brand once and keeps node status readable when collapsed", () => {
    const root = document.createElement("div");
    root.innerHTML = side("groups/chat");
    expect(root.querySelector(".orchard-logo img")?.getAttribute("alt")).toBe("");
    expect(root.querySelector(".orchard-logo")?.textContent).toBe("Citrate Core");
    root.innerHTML = side("groups/chat", { sidebarCollapsed: true, node: "off" });
    expect(root.querySelector(".orchard-logo img")?.getAttribute("alt")).toBe("Citrate Core");
    expect(root.querySelector('[title="node off"] .sr-only')?.textContent).toBe("node off");
  });

  it("lists the four places then the Settings gear, and nothing else", ({ onTestFinished }) => {
    const original = flags.flag;
    const spy = vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? false : original(id));
    onTestFinished(() => { spy.mockRestore(); });
    expect(items(side("dashboard"))).toEqual([
      ["agent/chat", "Agent"],
      ["groups/chat", "Groups"],
      ["node/status", "Node"],
      ["marketplace/models", "Marketplace"],
      ["settings", "Settings"],
    ]);
  });

  it("does not list ALF as a sixth place for members (it is a Groups tab)", () => {
    expect(items(side("dashboard", { alfMember: true })).map((x) => x[1])).not.toContain("ALF");
  });

  it("highlights the place that holds an old route", () => {
    const h = side("files");
    expect(h).toMatch(/<a[^>]*href="#\/node\/status"[^>]*aria-current="page"/);
    expect(side("settings/ai")).toMatch(/<a[^>]*href="#\/settings"[^>]*aria-current="page"/);
    expect(side("hermes/work")).toMatch(/<a[^>]*href="#\/agent\/chat"[^>]*aria-current="page"/);
  });
});

describe("Groups › Chat holds the invite screen (#355 on the place routes)", () => {
  // handleDeepLink's go("groups") lands on the canonical leaf; the Join screen must render there.
  const leaf = locate("groups").route;

  it("the groups route resolves to the Groups › Chat leaf", () => {
    expect(leaf).toBe("groups/chat");
    expect(html(leaf)).toContain('data-surface="groups/chat"');
  });

  it("an invite link (deep link or paste) shows the Join screen", () => {
    const h = html(leaf, { inviteLink: "citrate://invite?g=grp_1&t=tok&k=02ab&e=1" });
    expect(h).toContain('data-testid="invite-join"');
    expect(html(leaf)).not.toContain('data-testid="invite-join"');
    // 0.5.4 FL design: the paste field is the "Join with an invite" sheet on Groups › Chat.
    expect(html(leaf)).toContain("Join with an invite");
  });
});
