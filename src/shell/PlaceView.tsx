// Four places (0.6.0, L3-WP09): the tab strip and the surface for the current place.
//
// This is composition only: every tab renders an existing surface (Dashboard, Agent, Groups, Node,
// Settings, …) unchanged. A tab with no content in this build renders <NotAvailableYet>, an honest
// statement of what is missing, never placeholder data (Rule 1). Routes and redirects live in
// places.ts; the map is docs/nav/FIVE_PLACE_ROUTE_MAP.md. High-control-only tabs and sub-tabs leave the
// strips when high-control mode is off; their surfaces still open from a direct link.
import { flag } from "./flags";
import { Grove } from "../surfaces/Community";
import { useState, useSyncExternalStore, type ReactNode } from "react";
import type { Store } from "./store";
import type { AppState } from "./state";
import { ACCOUNT_SETTINGS, PLACES, locate, sectionFor, visibleSubTabs, visibleTabs } from "./places";
import { useHighControl } from "./highControl";
import { SetupPage } from "../setup/SetupPage";
import { agentSessions } from "../agent/sessions/sessionsRuntime";
import { approvalsWaiting } from "../agent/sessions/sessionsModel";
import { Dashboard, Wallet, Node, Storage, Commissary, Settings, Journal, ALF } from "../surfaces";
import { HermesWork } from "../surfaces/hermes/HermesWork";
import { HermesLearn } from "../surfaces/hermes/HermesLearn";
import { HermesControls } from "../surfaces/hermes/HermesControls";
import { agentSlice } from "./slices/agent";
import { RoundsRoute } from "../fl/RoundsRoute";
import { Models, StorageFiles, Groups, Cluster, Connections, Community } from "../surfaces";
import { GroupMembers } from "../surfaces/groups/GroupMembers";
import { GroupChat } from "../surfaces/groups/GroupChat";
import { WorkSettings } from "../fl/WorkSettings";
import { StoragePins, StorageBackup, NodeServices } from "../surfaces";
import { NodeRewards } from "../surfaces/node/NodeRewards";
import { NodeAdvanced } from "../surfaces/node/NodeAdvanced";
import { surfaceForRoute, type SurfaceDecl } from "./routes/registry";
// Every lane's route declarations (src/shell/routes/l0.tsx to l9.tsx), L0-WP08.
import "./routes";

/** 0.6.2 (A-04): approval cards waiting across the open agent sessions. */
const waitingNow = () => approvalsWaiting(agentSessions.get());

function TabStrip({ id, items, active, store, sub, badges }: { id: string; items: { label: string; route: string }[]; active: string | null; store: Store; sub?: boolean; badges?: Record<string, number> }) {
  return (
    <div
      role="tablist"
      data-testid={id}
      style={{ display: "flex", gap: 4, padding: sub ? "6px 26px 0" : "10px 26px 0", borderBottom: sub ? "none" : "1px solid var(--line-1)", flexShrink: 0 }}
    >
      {items.map((t) => {
        const on = t.route === active;
        return (
          <button
            key={t.route}
            role="tab"
            aria-selected={on}
            onClick={() => store.go(t.route)}
            className="mono"
            style={{
              fontSize: sub ? 10.5 : 11,
              letterSpacing: ".06em",
              padding: sub ? "5px 10px" : "7px 12px",
              border: "none",
              borderBottom: sub ? "none" : on ? "2px solid var(--accent)" : "2px solid transparent",
              borderRadius: sub ? "var(--r-1)" : 0,
              background: sub && on ? "var(--srf-2)" : "transparent",
              color: on ? "var(--tx-1)" : "var(--tx-3)",
              cursor: "pointer",
            }}
          >
            {t.label}
            {(badges?.[t.route] ?? 0) > 0 && (
              <span aria-label={badges?.[t.route] + " awaiting your review"} className="mono tabular" style={{ marginLeft: 6, fontSize: 9.5, minWidth: 16, height: 16, padding: "0 4px", borderRadius: 999, background: "var(--citrate-yellow)", color: "var(--on-highlight)", display: "inline-flex", alignItems: "center", justifyContent: "center", fontWeight: 600 }}>
                {badges?.[t.route]}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}

/** The honest state for a tab whose content is not in this build (moved to a leaf module, L0-WP08). */
export { NotAvailableYet } from "./routes/NotAvailableYet";

/** A lane's registered surface (L0-WP08). Its render runs here, in a component of its own, so the
 *  hooks it calls never join PlaceView's; surfaceFor keys it by route, so moving between two
 *  registered routes mounts the new one fresh instead of handing it the other's hooks. */
function RegisteredSurface({ decl, store, s }: { decl: SurfaceDecl; store: Store; s: AppState }) {
  return <>{decl.render(store, s)}</>;
}

/** Exported for the L0-WP02 route characterization (src/shell/seams/routes.characterization.test.tsx). */
export function surfaceFor(route: string, store: Store, s: AppState): ReactNode {
  // L0-WP08: a route a lane registered renders its declared surface. A built-in route can never be
  // registered (src/shell/routes/registry.ts), so the switch below still decides every one of them.
  const registered = surfaceForRoute(route);
  if (registered) return <RegisteredSurface key={route} decl={registered} store={store} s={s} />;
  switch (route) {
    case "agent/chat":
      return <Dashboard store={store} s={s} />;
    case "agent/work":
      return <HermesWork store={store} s={s} />;
    case "agent/setup":
      // The setup checklist (src/setup) as a page; the header pill opens the same cards.
      return <SetupPage store={store} s={s} />;
    case "agent/journal":
      return <Journal store={store} s={s} />;
    case "agent/learn":
      return <HermesLearn store={store} s={s} />;
    case "settings/agent":
    case "settings/agent/details":
    case "settings/agent/records":
      // The old Hermes › Controls, unchanged inside: it keys its depth on the 0.5.x route.
      return <HermesControls route={route.replace("settings/agent", "hermes/controls")} store={store} s={s} />;
    case "groups/chat":
      return <Groups store={store} s={s} />;
    case "groups/chat/alerts":
      // 0.5.4 FL design board 02: alerts point at the screen where you act, never an approve button.
      return <GroupChat store={store} s={s} view="alerts" />;
    case "groups/train":
    case "groups/train/live":
    case "groups/train/open":
    case "groups/train/datasets":
    case "groups/train/adapters":
    case "groups/train/payouts":
      // FL design (0.5.4): Groups › Train together and its sub-tabs (src/fl/RoundsRoute.tsx), which
      // keys its view on the 0.5.x route.
      return <RoundsRoute route={route.replace("groups/train", "groups/rounds")} store={store} s={s} />;
    case "groups/members":
      // 0.5.4 FL design board 03: one group's members, signed role grants, single-use invites.
      return <GroupMembers store={store} s={s} />;
    case "groups/alf":
      return <ALF store={store} s={s} />;
    case "groups/grove":
      return <Grove store={store} s={s} />;
    case "groups/community":
      return <Community store={store} s={s} />;
    case "node/status":
      // K3: Node › Status (surfaces/Node.tsx), one sentence in contract §1 words.
      return <Node store={store} s={s} />;
    case "node/machines":
      // The cluster view, moved from Groups (L7 adds linked machines).
      return <Cluster store={store} s={s} />;
    case "node/wallet":
      return <Wallet store={store} s={s} />;
    case "node/services":
      // K1a-2: the services registry snapshot (Rust `services_snapshot`).
      return <NodeServices store={store} s={s} />;
    case "node/storage/files":
      return <StorageFiles store={store} s={s} />;
    case "node/storage/memory":
      return <Storage store={store} s={s} />;
    case "node/storage/pins":
      return <StoragePins store={store} s={s} />;
    case "node/storage/backup":
      return <StorageBackup store={store} s={s} />;
    case "node/rewards":
      // K3: validator rewards from ValidatorRegistry.rewardsOf(member key); pin and round rewards not live.
      return <NodeRewards store={store} s={s} />;
    case "node/advanced":
      // K3: network identity, withdrawn-branch notice, last crash, full node log, then Node configuration.
      return <NodeAdvanced store={store} s={s} />;
    case "marketplace/apps":
      return <Commissary store={store} s={s} />;
    case "marketplace/models":
      return <Models store={store} s={s} />;
    case "settings":
      // Every account-level section Settings owns opens here, Connections included. A moved section
      // (AI providers, Node configuration, …) falls back to Account.
      return <Settings store={store} s={{ ...s, sSec: sectionFor(ACCOUNT_SETTINGS, s.sSec) }} sections={ACCOUNT_SETTINGS} />;
    case "settings/connections":
      return <Connections store={store} s={s} />;
    case "settings/work":
      // FL design board 11 (src/fl/WorkSettings.tsx).
      return <WorkSettings store={store} s={s} />;
    default:
      return <Dashboard store={store} s={s} />;
  }
}

/** The place's tab strip (and sub-tab strip), then the scrolling surface for the current tab. */
export function PlaceView({ store, s }: { store: Store; s: AppState }) {
  const loc = locate(s.route);
  const orchard = flag("ORCHARD_UI");
  const [hiddenOn, setHiddenOn] = useState<string | null>(null);
  const place = PLACES.find((p) => p.id === loc.place);
  const highControl = useHighControl();
  const tabs = place ? visibleTabs(place, s.alfMember, highControl) : [];
  const tab = tabs.find((t) => t.route === loc.tab);
  const subs = tab ? visibleSubTabs(tab, highControl) : [];
  // Approvals awaiting the member badge Agent › Work (design slice 1), as they badge Agent in the sidebar.
  const pending = agentSlice.use().approvals.length;
  // 0.6.2 (A-04): approvals waiting in agent sessions badge the Chat tab from any Agent tab.
  // A number snapshot: a token streamed in a session does not re-render the place.
  const sessionApprovals = useSyncExternalStore(agentSessions.subscribe, waitingNow, waitingNow);
  // Reopen navigation for a new route or an approval. Never hide the shell or consent controls.
  const showControls = orchard && loc.route !== "settings/home" && loc.route !== "node/dashboard" && (tabs.length > 1 || subs.length > 1);
  const locked = loc.place === "agent" && (pending > 0 || sessionApprovals > 0);
  const folded = showControls && !locked && hiddenOn === loc.route;
  const strips = <>
      {tabs.length > 1 && <TabStrip id="place-tabs" items={tabs} active={loc.tab} store={store} badges={loc.place === "agent" ? { "agent/work": pending, "agent/chat": sessionApprovals } : undefined} />}
      {subs.length > 1 && <TabStrip id="place-subtabs" items={subs} active={loc.sub} store={store} sub />}
    </>;
  return (
    <>
      {showControls ? <div className="orchard-tabs">
        <div id="orchard-place-tabs" hidden={folded}>{strips}</div>
        {!locked && <button type="button" className="orchard-tab-toggle" aria-expanded={!folded} aria-controls="orchard-place-tabs"
          onClick={() => setHiddenOn(folded ? null : loc.route)}>{folded ? "Show tabs" : "Hide tabs"}</button>}
      </div> : !orchard && strips}
      <div data-surface={loc.route} style={{ flex: 1, minHeight: 0, overflow: "auto" }}>
        {surfaceFor(loc.route, store, s)}
      </div>
    </>
  );
}
