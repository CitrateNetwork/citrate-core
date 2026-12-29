import { flag } from "./flags";
import { OrchardGroupSlot } from "../components/OrchardGroupMenu";
import { OrchardPicture } from "../components/OrchardPicture";
import { pictureKey } from "./orchardPreferences";
import mark from "../assets/brand/citrate_mark_black.svg";
import marqueeWhite from "../assets/brand/citrate_marquee_white.svg";
import { Store } from "./store";
import { AppState, nodeLabel } from "./state";
import { OnChainSbtEmblem } from "../identity/SbtEmblem";
import { agentSlice } from "./slices/agent";
import { NAV_PLACES, PLACES, ROUTABLE, locate } from "./places";
import { SYNC_SOURCE, syncLine } from "./syncProgress";
import { shortcutLabel } from "./layoutShortcuts";
import { LogoutButton } from "./session/LogoutButton";

const fmtI = (n: number) => Math.round(n).toLocaleString("en-US");

// Four places (0.6.0, L3-WP09): Agent, Groups, Node, Marketplace, then the Settings gear at the
// foot. No surface was removed: every old route id still opens, inside the place that now holds it
// (src/shell/places.ts; docs/nav/FIVE_PLACE_ROUTE_MAP.md). ALF is a Groups tab for members, not a
// sidebar item. The gear moves into the shell header with L3-WP11.

/** Every deep-linkable route (the hash router's allowlist): canonical routes plus every old id. */
export const ROUTES: string[] = ROUTABLE;

/** The sidebar place a route highlights (an old id lights up the place that now holds it). */
export const navParent = (route: string): string => locate(route).place;

const orchardPlaces = [...NAV_PLACES].sort((a, b) => Number(b.id === "groups") - Number(a.id === "groups"));

const shortcuts = [
  { route: "groups/grove", label: "The Grove", icon: "M12 21V10M12 14C5 14 3 10 3 5c6 0 9 3 9 9M12 11c0-6 3-9 9-9 0 6-3 9-9 9" },
  { route: "groups/train", label: "Train together", icon: "M12 4v7M5 16v-5h14v5M2 16h6v5H2zM16 16h6v5h-6zM9 2h6v5H9z" },
  { route: "node/machines", label: "Machines", icon: "M3 4h18v12H3zM8 20h8M12 16v4M8 12h1M12 12h1" },
  { route: "settings/connections", label: "Connections", icon: "M10 14a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-2 2M14 10a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l2-2" },
];

const nodeColors: Record<string, string> = {
  off: "var(--tx-3)",
  prov: "#ffbd10",
  syncing: "#ffbd10",
  synced: "#8ecc09",
  paused: "#ffbd10",
  validating: "#8ecc09",
  stalled: "#e8843c",
  error: "#dd7259",
};

/** 0.5.4: the sidebar's width, open and collapsed to its icons (App.tsx sizes the grid column). */
export const SIDEBAR_WIDTH = 226;
export const SIDEBAR_COLLAPSED_WIDTH = 60;

/** The chevron glyph for a collapse toggle (points the way the column will move). */
export function ChevronGlyph({ dir }: { dir: "left" | "right" }) {
  return (
    <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden focusable="false">
      <path d={dir === "left" ? "M15 6 L9 12 L15 18" : "M9 6 L15 12 L9 18"}></path>
    </svg>
  );
}

export function Sidebar({ store, s }: { store: Store; s: AppState }) {
  const P = store.identity();
  const orchard = flag("ORCHARD_UI");
  const atDashboard = orchard && s.route === "node/dashboard";
  const atHome = orchard && s.route === "settings/home";
  const shortcut = orchard ? shortcuts.find(item => item.route === locate(s.route).tab) : undefined;
  const portrait = pictureKey(s.signedIn ? s.authSub : null, ["account"]);
  const collapsed = s.sidebarCollapsed;
  const toggleTip = (collapsed ? "Expand the sidebar" : "Collapse the sidebar") + " (" + shortcutLabel("sidebar") + ")";
  // The Agent item carries a live count of approvals awaiting the human, so a pending
  // action is never something the owner has to go hunting for (AGENT-US-4).
  const agentPending = agentSlice.use().approvals.length;
  const here = navParent(s.route);
  const effTier = s.entitlement === "lapsed" ? "free" : s.tier;
  const tierText = effTier === "free" ? "public tier" : effTier === "enterprise" ? "enterprise · " + (s.org || "") : "pilot member";
  const tierColor = s.entitlement === "active" ? "rgba(205,231,214,.6)" : s.entitlement === "lapsed" ? "#dd7259" : "#ffbd10";
  const sideDotColor = s.node === "off" ? "rgba(205,231,214,.35)" : nodeColors[s.node];
  const sideDotAnim = s.node === "validating" || s.node === "syncing" ? "ccPulse 2.4s var(--ease-standard) infinite" : "none";
  const sideNodeText = s.node === "off" ? "node off" : s.node === "syncing" ? syncLine(s.syncProgress) : nodeLabel(s.node) + " · " + (s.height > 0 ? fmtI(s.height) : "—"); // 0 = not read (C1-V V10)

  return (
    <aside
      id="app-sidebar"
      data-testid="app-sidebar"
      data-collapsed={collapsed ? "true" : "false"}
      style={{ background: "var(--deep-evergreen)", color: "#cde7d6", display: "flex", flexDirection: "column", padding: collapsed ? "18px 8px 12px" : "18px 12px 12px", minHeight: 0, minWidth: 0, overflow: "hidden" }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 10, padding: collapsed ? "2px 0 20px" : "2px 8px 20px", flexDirection: collapsed ? "column" : "row" }}>
        {orchard && <span className="orchard-logo"><img src={mark} alt={collapsed ? "Citrate Core" : ""} width={26} />{!collapsed && <span>Citrate <b>Core</b></span>}</span>}
        {!orchard && !collapsed && <img src={marqueeWhite} alt="Citrate" style={{ height: 24 }} />}
        {!orchard && !collapsed && (
          <span className="mono" style={{ marginLeft: "auto", fontSize: 9, letterSpacing: ".1em", color: "rgba(205,231,214,.45)" }}>
            CORE
          </span>
        )}
        {/* 0.5.4: collapse to icons (remembered; ⌘B / Ctrl+B). */}
        <button
          type="button"
          data-testid="sidebar-toggle"
          aria-expanded={!collapsed}
          aria-controls="app-sidebar-nav"
          aria-label={collapsed ? "Expand the sidebar" : "Collapse the sidebar"}
          title={toggleTip}
          onClick={() => store.toggleSidebar()}
          style={{ width: 26, height: 26, borderRadius: "var(--r-1)", border: "1px solid rgba(205,231,214,.18)", background: "transparent", color: "rgba(205,231,214,.75)", display: "inline-flex", alignItems: "center", justifyContent: "center", cursor: "pointer", flexShrink: 0, padding: 0 }}
        >
          <ChevronGlyph dir={collapsed ? "right" : "left"} />
        </button>
      </div>
      <nav id="app-sidebar-nav" aria-label="Places" style={{ flex: 1, minHeight: 0, overflow: "auto", display: "flex", flexDirection: "column", gap: 10 }}>
        {orchard && <a className="orchard-home-link" aria-current={atDashboard ? "page" : undefined} href="#/node/dashboard"
          title="Dashboard" aria-label="Dashboard" onClick={(e) => { e.preventDefault(); store.go("node/dashboard"); }}>
          <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinejoin="round" aria-hidden="true">
            <path d="M3 3h7v10H3zM14 3h7v6h-7zM3 17h7v4H3zM14 13h7v8h-7z" />
          </svg>
          {!collapsed && <span>Dashboard</span>}
        </a>}
        {orchard && <a className="orchard-home-link" aria-current={atHome ? "page" : undefined} href="#/settings/home"
          title="My home" aria-label="My home" onClick={(e) => { e.preventDefault(); store.go("settings/home"); }}>
          <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" aria-hidden="true">
            <path d="m3 10 9-7 9 7v10H3zM9.5 20v-6h5v6" />
          </svg>
          {!collapsed && <span>My home</span>}
        </a>}
        {[orchard ? orchardPlaces : NAV_PLACES, PLACES.filter((p) => p.id === "settings")].map((group, gi) => (
          <ul key={gi} style={{ listStyle: "none", padding: 0, margin: gi ? "auto 0 0" : 0, display: "flex", flexDirection: "column", gap: 2 }}>
            {group.map((place) => {
              const id = place.id;
              const [iconA, iconB] = place.icon;
              const href = place.tabs[0].route;
              const active = !atHome && !atDashboard && !shortcut && here === id;
              // Group alerts surface as a dot on Groups; approvals awaiting the human badge Agent.
              const dot = id === "groups" && s.stage === "done";
              const badge = id === "agent" && agentPending > 0 ? agentPending : 0;
              return (
                <li key={id}>
                  <a
                    href={"#/" + href}
                    aria-current={active ? "page" : undefined}
                    aria-label={collapsed ? place.label + (badge > 0 ? " (" + badge + " awaiting your review)" : "") : undefined}
                    title={collapsed ? place.label : undefined}
                    onClick={(e) => {
                      e.preventDefault();
                      store.go(href);
                    }}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 12,
                      padding: collapsed ? "9px 0" : "9px 12px",
                      justifyContent: collapsed ? "center" : undefined,
                      position: "relative",
                      borderRadius: "var(--r-1)",
                      fontSize: 13,
                      fontWeight: active ? 500 : 400,
                      color: active ? "#0e0f0c" : "#cde7d6",
                      background: active ? "var(--citrate-green)" : "transparent",
                      transition: "background var(--dur-fast) var(--ease-standard)",
                      textDecoration: "none",
                    }}
                  >
                    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" style={{ flexShrink: 0 }}>
                      <path d={iconA}></path>
                      <path d={iconB}></path>
                    </svg>
                    {!collapsed && <span style={{ flex: 1 }}>{place.label}</span>}
                    {collapsed && (badge > 0 || dot) && (
                      <span aria-hidden style={{ position: "absolute", top: 5, right: 9, width: 7, height: 7, borderRadius: 999, background: "var(--citrate-yellow)" }}></span>
                    )}
                    {!collapsed && badge > 0 && (
                      <span aria-label={badge + " awaiting your review"} className="mono tabular" style={{ fontSize: 9.5, minWidth: 16, height: 16, padding: "0 4px", borderRadius: 999, background: "var(--citrate-yellow)", color: "var(--on-highlight)", display: "inline-flex", alignItems: "center", justifyContent: "center", fontWeight: 600 }}>
                        {badge}
                      </span>
                    )}
                    {!collapsed && dot && badge === 0 && <span style={{ width: 6, height: 6, borderRadius: 999, background: "var(--citrate-yellow)" }}></span>}
                  </a>
                  {orchard && id === "groups" && <OrchardGroupSlot collapsed={collapsed} />}
                </li>
              );
            })}
            {orchard && gi === 0 && <li className="orchard-shortcuts">
              {shortcuts.map(item => <a key={item.route} href={"#/" + item.route} title={item.label}
                aria-label={item.label} aria-current={shortcut === item ? "page" : undefined}
                onClick={e => { e.preventDefault(); store.go(item.route); }}>
                <svg aria-hidden="true" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" strokeLinecap="round">
                  <path d={item.icon} />
                </svg>
                {!collapsed && <span>{item.label}</span>}
              </a>)}
            </li>}
          </ul>
        ))}
      </nav>
      {orchard && !collapsed && <div className="orchard-vista" aria-hidden="true" />}
      <div style={{ borderTop: "1px solid rgba(205,231,214,.12)", padding: collapsed ? "12px 0 4px" : "12px 8px 4px", display: "flex", flexDirection: "column", gap: 10, alignItems: collapsed ? "center" : undefined }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8 }} title={collapsed ? sideNodeText : undefined}>
          <span style={{ width: 7, height: 7, borderRadius: 999, background: sideDotColor, animation: sideDotAnim, flexShrink: 0 }}></span>
          {orchard && collapsed && <span className="sr-only">{sideNodeText}</span>}
          {!collapsed && <span className="mono tabular" title={s.node === "syncing" ? SYNC_SOURCE : undefined} style={{ fontSize: 10.5, letterSpacing: ".06em", color: "rgba(205,231,214,.75)" }}>
            {sideNodeText}
          </span>}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          {s.hasSbt && s.walletAddr ? (
            // Members with a minted SBT show their AUTHORITATIVE on-chain emblem
            // (CitrateMemberSBT tokenURI, resolved from keccak256(sub)); the local
            // deterministic emblem (seeded from the wallet address) is the honest
            // offline fallback. Non-members keep initials.
            <OnChainSbtEmblem sub={P.sub} seed={s.walletAddr} size={28} title="Your membership identity emblem" />
          ) : (
            <OrchardPicture scope={portrait} size={28}><span style={{ width: 28, height: 28, borderRadius: 999, background: "var(--citrate-green)", color: "var(--on-accent)", display: "inline-flex", alignItems: "center", justifyContent: "center", fontWeight: 600, fontSize: 11, flexShrink: 0 }}>
              {P.initials}
            </span></OrchardPicture>
          )}
          {!collapsed && <span style={{ flex: 1, minWidth: 0 }}>
            <span style={{ display: "block", fontSize: 12.5, fontWeight: 500, color: "#f4f1ea", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{P.name}</span>
            <span className="mono" style={{ display: "block", fontSize: 9, letterSpacing: ".1em", textTransform: "uppercase", color: tierColor }}>
              {tierText}
            </span>
          </span>}
          {/* Build version — dim + unobtrusive, tucked beside the profile so it never crowds. */}
          {!collapsed && <span className="mono tabular" title="App version" style={{ fontSize: 9, letterSpacing: ".04em", color: "rgba(205,231,214,.4)", flexShrink: 0, alignSelf: "flex-end" }}>
            v{typeof __APP_VERSION__ === "string" ? __APP_VERSION__ : "0.0.0"}
          </span>}
        </div>
        {/* L3-WP02: logout one click away in the app (moves into the account menu with L3-WP11). */}
        <LogoutButton store={store} s={s} placement="app" compact={collapsed} onDark={!orchard} />
      </div>
    </aside>
  );
}
