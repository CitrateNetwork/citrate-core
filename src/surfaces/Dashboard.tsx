import { useCallback, useEffect, useState, type ReactNode } from "react";
import { useBlockNumber, useReadContract } from "wagmi";
import { CONSENSUS_SET_UNAVAILABLE, PRODUCER_SAMPLE_BLOCKS, producerShortfall, producerWindowLabel, readStakeSalt, STAKE_NOT_READ, validatorDash } from "../shell/chainTruth";
import book from "../../src-tauri/addresses/40204.json";
import { AgentChat } from "../components/AgentChat";
import { AgentIdentityChip } from "../agent/AgentIdentityChip";
import { AgentSessionsHost } from "../agent/sessions/AgentSessionsHost";
import { HicChatControl } from "../agent/hicChatControl";
import { bridge } from "../bridge";
import { BRIDGE_MODE } from "../bridge/mode";
import { dashboardReadings } from "./dashboardReadings";
import { flag } from "../shell/flags";
import { Store } from "../shell/store";
import { AppState, nodeLabel } from "../shell/state";
import { citrate } from "../chain";
import { TUTORIALS } from "../data/seed";
import { federationUrl } from "../data/links";
import { WidgetsPanel } from "../widgets/WidgetsPanel";
import { DaemonsPanel } from "../daemons/DaemonsPanel";
import { appWidgetSources } from "../widgets/appSources";
import { rpcHost } from "../network/profile";
import { shortcutLabel, useLayoutShortcut } from "../shell/layoutShortcuts";
import { ChevronGlyph } from "../shell/Sidebar";
import { useHighControl } from "../shell/highControl";
import { SetupRailCard } from "../setup/SetupRailCard";
import { nodeGrantNetwork, tok1bStakedSalt } from "../wallet/nodeGrant";
import { useNodeGrant } from "../wallet/NodeGrantRow";
import { UNKNOWN_GLYPH } from "../fl/primitives";

// Native details keeps each panel mounted while folded, including the widget
// iframe and any task being edited. The original build keeps the same tree.
function FoldSection({ label, children }: { label: string; children: ReactNode }) {
  return flag("ORCHARD_UI") ? <details className="orchard-section"><summary>{label}</summary>{children}</details> : <>{children}</>;
}

/** 0.5.4: the right column's width, open and collapsed to its toggle strip. */
export const RAIL_WIDTH = 316;
export const RAIL_COLLAPSED_WIDTH = 36;

/** The public RPC host this build reads (network profile, K6). */
const PUBLIC_RPC = rpcHost() ?? "public RPC not set";

const RANK: Record<string, number> = { free: 0, pilot: 1, enterprise: 2 };
const fmtI = (n: number) => Math.round(n).toLocaleString("en-US");
const short = (h: string) => (h ? h.slice(0, 6) + "…" + h.slice(-4) : "—");
const rel = (ts: number) => {
  const m = (Date.now() - ts) / 60000;
  if (m < 1) return "now";
  if (m < 60) return (m | 0) + "m";
  const h = m / 60;
  if (h < 24) return (h | 0) + "h";
  return ((h / 24) | 0) + "d";
};

// #66 — whole-network "Network validators" count. There's no all-p2p-node census on 40204
// (per DGX), but the active consensus validator set IS on-chain and reads identically from
// every node: ValidatorRegistry.activeCount() over the RPC already in the CSP. Honest source,
// no new infra/CSP. The address comes from the GENERATED book (a reroll moves it; a
// hard-coded copy here went stale once already). activeCount() selector 0x4331ed1f.
// The registry follows the active network's book: ValidatorRegistryV2 when present, else
// ValidatorRegistry (display only). V2 has no activeCount(), so on a V2 book the count is not read
// and stays "—".
const BOOK_ADDRS = book.addresses as Record<string, string | undefined>;
const VALIDATOR_REGISTRY = (BOOK_ADDRS.ValidatorRegistryV2 ?? BOOK_ADDRS.ValidatorRegistry ?? "") as `0x${string}`;
const REGISTRY_HAS_ACTIVE_COUNT = !BOOK_ADDRS.ValidatorRegistryV2 && Boolean(BOOK_ADDRS.ValidatorRegistry);
const ACTIVE_COUNT_ABI = [
  { type: "function", name: "activeCount", stateMutability: "view", inputs: [], outputs: [{ type: "uint256" }] },
] as const;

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

type DashboardProps = { store: Store; s: AppState };

// This subscription lives with the dashboard, never in the Orchard chat transcript.
// One clock lets stale samples expire even when the node stops responding.
export function NetworkDashboard({ store, s, embedded = false }: DashboardProps & { embedded?: boolean }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => tick(n => n + 1), 5_000);
    return () => clearInterval(timer);
  }, []);
  const readings = dashboardReadings(s, Date.now());
  const { data: liveHeight, isPending: heightPending, error: heightError } = useBlockNumber({ watch: true, chainId: citrate.id });
  // #66 — registered validators (contract v1.1 §2): activeCount() includes registrations still
  // pending activation, so it is labelled "registered", never "active". Honest "—" until it reads.
  const { data: validatorCount, error: countError } = useReadContract({
    address: VALIDATOR_REGISTRY,
    abi: ACTIVE_COUNT_ABI,
    functionName: "activeCount",
    chainId: citrate.id,
    query: { refetchInterval: 60_000, enabled: REGISTRY_HAS_ACTIVE_COUNT },
  });

  // The producer sample and the eligible count (both cached 5 min in the store): shown next to the
  // registered count so the gap between registered, eligible and producing is visible (§2, §4).
  useEffect(() => {
    void store.refreshProducers();
  }, [store]);
  const shortfall = s.producers ? producerShortfall(s.producers) : null;
  const producingSub = s.producers && shortfall
    ? "producing: — · " + shortfall
    : s.producers
      ? s.producers.proposers.length + " producing · " + producerWindowLabel(s.producers)
      : s.producersError ? "producing: — · sample unavailable" : "producing: — · not sampled yet";

  // C1-V V7: the ONE "staked" figure is ValidatorRegistry.stakeOf(pubkey) (UI truth contract §2),
  // folded as `bondedStake` from grantStatus. The membership grant sitting in a locked bond is not
  // staked until the bond is activated.
  const staked = s.bondedStake;
  // Unknown is not zero (rule 2): null until a stakeOf read returns this session.
  const stakeRead = readStakeSalt(s);
  // RC52: after a genesis switch the stake waits for its first read on the new chain (the grant
  // read folds `bondedStake`).
  const stakeUnread = s.netUnread.includes("grant");
  // #348 review: the bond-locked word needs MemberBond.activated() = false; otherwise the one
  // validator state gives the word or "— · <reason>".
  const bondLockedNotStaked = s.hasGrant && !(staked > 0) && s.bondActivated === false;
  const validatorStateText = validatorDash(staked, s.validatorActivation, s.hasGrant, s.bondActivated, s.bondUnlocked);
  // UI-RECONCILE-066: on a NodeGrantPool network (TOK1B) the staked figure is
  // NodeGrantPool.stakeOf(tokenId) of the member account, the same read as the Wallet's.
  const nodeGrantRows = nodeGrantNetwork();
  const nodeGrant = useNodeGrant(nodeGrantRows ? s.pqAddr : "");
  const tok1bStake = nodeGrantRows ? tok1bStakedSalt(nodeGrant) : null;

  // Label the public fallback separately. A local height needs a fresh supervisor sample.
  let heightValue: string;
  let heightSub: string;
  if (s.node === "off") {
    if (heightPending) {
      heightValue = "…";
      heightSub = PUBLIC_RPC;
    } else if (heightError || liveHeight == null || liveHeight === 0n) {
      heightValue = "—";
      heightSub = "rpc unreachable";
    } else {
      heightValue = fmtI(Number(liveHeight));
      heightSub = PUBLIC_RPC + " · live";
    }
  } else if (readings.local !== null) {
    heightValue = fmtI(s.height);
    heightSub = "local node";
  } else {
    // C1-V V10: no reading before the first poll (and eth_blockNumber's 0x0 is not a height).
    heightValue = "—";
    heightSub = readings.stale ? "last reading expired" : "local node · not read yet";
  }

  const unknownStatus = (!["off", "paused", "error"].includes(s.node) && readings.local === null) ||
    (["synced", "validating"].includes(s.node) && !readings.healthy);
  const vitals = [
    { label: "Height", value: heightValue, sub: heightSub, color: "var(--tx-1)", tip: "eth_blockNumber", vsize: "21px" },
    { label: "Peers", value: readings.peers === null ? "—" : String(readings.peers), sub: s.node === "off" ? "node off" : readings.peers === null ? "not read" : "direct P2P", color: "var(--tx-1)", tip: s.node === "off" ? "Unknown — your node is off" : "Direct P2P peers your node is dialed into (bootnodes + sequencer + discovered members) — not the whole network's node count (net_peerCount)", vsize: "21px" },
    // The pinned node separates checkpoint voting from enforcement. These vitals read neither.
    {
      label: "Finality",
      value: "—",
      sub: "no live reading",
      color: "var(--tx-3)",
      tip: "This build supports checkpoint voting with enforcement off. A finalized height of 0 refers to the genesis block. Sync and block production do not wait for finality.",
      vsize: "21px",
    },
    {
      label: "Registered validators",
      value: !countError && validatorCount != null ? String(validatorCount) : "—",
      sub: (s.validatorCounts ? s.validatorCounts.eligible + " eligible (live registry)" : "eligible: —") + " · " + producingSub,
      color: "var(--tx-1)",
      tip:
        "Registered: ValidatorRegistry.activeCount(), which includes registrations still pending activation. " +
        "Eligible (live registry): activeSet() members with validatorInfo(pubkey).actEpoch <= currentEpoch(); consensus uses the governing epoch snapshot, so it can differ for up to an epoch. " +
        "Producing: distinct proposerPubkey over the last " + PRODUCER_SAMPLE_BLOCKS + " blocks on " + PUBLIC_RPC + ". " +
        CONSENSUS_SET_UNAVAILABLE + ".",
      vsize: "21px",
    },
    { label: "Node", value: unknownStatus ? "—" : nodeLabel(s.node), sub: "supervisor", color: unknownStatus ? "var(--tx-3)" : nodeColors[s.node], tip: "node-agent /status", vsize: "16px" },
    nodeGrantRows
      ? {
          label: "Staked",
          value: tok1bStake == null ? UNKNOWN_GLYPH : fmtI(tok1bStake),
          sub: tok1bStake == null ? "not read yet · NodeGrantPool.stakeOf" : "SALT · NodeGrantPool.stakeOf",
          color: "var(--tx-1)",
          tip: "NodeGrantPool.stakeOf(member token): the node bond's stake (granted plus your own) while the bond is active.",
          vsize: "21px",
        }
      : {
          label: "Staked",
          value: stakeRead == null ? UNKNOWN_GLYPH : stakeRead > 0 ? fmtI(stakeRead) : bondLockedNotStaked ? fmtI(stakeRead) : UNKNOWN_GLYPH,
          sub: stakeRead == null ? (stakeUnread ? "not read yet on this network" : STAKE_NOT_READ) : stakeRead > 0 ? "SALT · stakeOf" : validatorStateText,
          color: "var(--tx-1)",
          tip: "ValidatorRegistry.stakeOf(pubkey): the only staked figure. A grant in a locked bond is not validator stake.",
          vsize: "21px",
        },
    // C1-V V8: the "Today" tile is gone. No contract or RPC gives a per-day reward figure
    // (UI truth contract §1 Rewards), so there is nothing to show; rewards live on Node > Earning.
  ];

  const tiles = (
      <div className="network-vitals" style={{ display: "grid", gridTemplateColumns: embedded ? `repeat(${vitals.length},1fr)` : undefined, gap: 1, background: "var(--line-1)", border: "1px solid var(--line-1)", borderRadius: "var(--r-2)", overflow: "hidden" }}>
        {vitals.map((v) => (
          <div key={v.label} style={{ background: "var(--srf-1)", padding: embedded ? "12px 14px" : 18, display: "flex", flexDirection: "column", gap: embedded ? 4 : 8, minWidth: 0 }} title={v.tip}>
            <span className="mono" style={{ fontSize: 9.5, letterSpacing: ".13em", textTransform: "uppercase", color: "var(--tx-3)", whiteSpace: "nowrap" }}>
              {v.label}
            </span>
            <span className="tabular" style={{ fontFamily: "var(--font-display)", fontWeight: 420, fontSize: v.vsize, lineHeight: 1.3, color: v.color, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
              {v.value}
            </span>
            <span className="mono" style={{ fontSize: 10, color: "var(--tx-3)", whiteSpace: "nowrap" }}>
              {v.sub}
            </span>
          </div>
        ))}
      </div>
  );
  if (embedded) return <FoldSection label="Node and network activity">{tiles}</FoldSection>;
  return <section className="orchard-dashboard" aria-label="Network dashboard">
    <div className="orchard-intro">
      <div><small>Node and network</small><h1>Dashboard</h1></div>
      <button type="button" className="btn" onClick={() => store.go("node/status")}>Open node status ↗</button>
    </div>
    <div className="orchard-sync" data-live={readings.healthy}>
      <span className="orchard-sync-dot" aria-hidden="true" />
      <div><small>Sync status</small><strong>{readings.sync}</strong></div>
    </div>
    {tiles}
    <nav aria-label="Node tools">
      <button className="btn" onClick={() => store.go("node/machines")}>Machines</button>
      <button className="btn" onClick={() => store.go("node/storage/files")}>Files</button>
      <button className="btn" onClick={() => store.go("node/wallet")}>Wallet</button>
      <button className="btn" onClick={() => store.go("node/services")}>Services</button>
    </nav>
  </section>;
}

export function Dashboard({ store, s }: DashboardProps) {
  // L3 setup checklist in the rail (L0-WP01l seam): high-control mode and routes through store.go.
  const highControl = useHighControl();
  const goRoute = useCallback((route: string) => store.go(route), [store]);
  const effTier = s.entitlement === "lapsed" ? "free" : s.tier;
  const actRows = s.activity.map((a, i) => ({
    kind: a.kind,
    hashShort: short(a.hash),
    time: rel(a.ts),
    amount: a.amount,
    amtColor: a.amount && a.amount.indexOf("−") === 0 ? "var(--tx-1)" : "var(--accent-text)",
    rowClass: i === 0 && s.justSigned ? "cc-row-stroke" : "",
  }));
  const recentTx = actRows.slice(0, 4);
  const txEmpty = actRows.length === 0;
  const txMore = actRows.length > 4;

  const tutorials = TUTORIALS.map((t) => {
    const locked = RANK[t.minTier] > RANK[effTier];
    return {
      title: t.title,
      sub: t.minutes + " min · " + t.path,
      opacity: locked ? 0.55 : 1,
      cta: locked ? "members" : "open ↗",
      ctaColor: locked ? "var(--tx-3)" : "var(--accent-text)",
      locked,
      minutes: t.minutes,
      url: federationUrl(t.path),
    };
    // Sort: unlocked first, then shortest first (audit: tutorials need ordering).
  }).sort((a, b) => (a.locked === b.locked ? a.minutes - b.minutes : a.locked ? 1 : -1));

  // The agent chat (transcript + model picker + voice + auto-scroll) now lives in the shared
  // <AgentChat> component, mounted here and on the Agent surface (#62).
  // L4-WP15: L2's HIC control fills the chat header's hicSlot (it replaces the composer's
  // authority badge). It reads the level a new session runs at from core; `go` opens Agent settings.
  const readHic = useCallback(() => bridge.hic.levelGet(null), []);
  const hicSlot = <HicChatControl read={readHic} go={goRoute} />;
  // 0.6.2 (A-02, G-14): the header's identity chip names the agent that answers new chats (Hermes
  // when chat falls back) and opens the harness picker.
  const listRuntimes = useCallback(() => bridge.acp.runtimesList(), []);
  const identitySlot = <AgentIdentityChip viewer={s.signedIn ? s.authSub : null} list={listRuntimes} go={goRoute} acpChat={flag("ACP_CHAT")} desktop={BRIDGE_MODE === "tauri"} />;

  // 0.5.4: the right column (widgets, daemons, transactions, tutorials) collapses to a strip, so the
  // chat takes the width. Toggle, ⌥⌘B / Ctrl+Alt+B; the choice is persisted (hermesRailCollapsed).
  const railCollapsed = s.hermesRailCollapsed;
  const toggleRail = useCallback(() => store.toggleHermesRail(), [store]);
  useLayoutShortcut("rail", toggleRail);
  const railTip = (railCollapsed ? "Show widgets and tutorials" : "Hide widgets and tutorials") + " (" + shortcutLabel("rail") + ")";
  const railToggle = (
    <button
      type="button"
      data-testid="rail-toggle"
      aria-expanded={!railCollapsed}
      aria-controls="hermes-rail"
      aria-label={railCollapsed ? "Show widgets and tutorials" : "Hide widgets and tutorials"}
      title={railTip}
      onClick={toggleRail}
      style={{ width: 28, height: 28, borderRadius: "var(--r-1)", border: "1px solid var(--line-1)", background: "var(--srf-1)", color: "var(--tx-2)", display: "inline-flex", alignItems: "center", justifyContent: "center", cursor: "pointer", flexShrink: 0, padding: 0 }}
    >
      <ChevronGlyph dir={railCollapsed ? "left" : "right"} />
    </button>
  );

  return (
    <div style={{ padding: "20px 26px 24px", display: "flex", flexDirection: "column", gap: 16, minHeight: "100%", boxSizing: "border-box" }}>
      {flag("ORCHARD_UI") && <div className="orchard-intro">
        <div><small>Agent workspace</small><h1>What are we working on?</h1></div>
        <button type="button" className="btn" onClick={() => goRoute("agent/identity")}>Switch agent <span aria-hidden="true">↗</span></button>
      </div>}
      {!flag("ORCHARD_UI") && <NetworkDashboard store={store} s={s} embedded />}

      {/* SETUP-BADGE-066 (#1979): the membership setup is the shell's corner badge (App.tsx,
          onboarding/SetupBadge.tsx), so the chat opens unobstructed. */}

      {/* rc.5 FIX 4: items align to the start, so the chat sizes itself to the window instead of
          stretching to the right rail's height (which pushed the composer below the fold). */}
      <div style={{ display: "grid", gridTemplateColumns: railCollapsed ? "minmax(0,1fr) " + RAIL_COLLAPSED_WIDTH + "px" : "minmax(0,1fr) 316px", gap: 16, alignItems: "start" }}>
        {/* chat pane — shared component, also mounted on the Agent surface (#62) */}
        <AgentSessionsHost store={store} s={s}>
          <AgentChat store={store} s={s} identitySlot={identitySlot} hicSlot={hicSlot} />
        </AgentSessionsHost>

        {/* right rail (collapsible, 0.5.4) */}
        {railCollapsed ? (
          <div data-testid="hermes-rail-strip" style={{ display: "flex", justifyContent: "center" }}>
            {railToggle}
          </div>
        ) : (
        <div id="hermes-rail" data-testid="hermes-rail" style={{ display: "flex", flexDirection: "column", gap: 16, minHeight: 0, overflow: "auto" }}>
          <div style={{ display: "flex", justifyContent: "flex-end", marginBottom: -8 }}>{railToggle}</div>
          {flag("ORCHARD_UI") && <div className="orchard-rail-cover" aria-hidden="true">
            <img src="/orchard/scenes/1.svg" alt="" />
          </div>}
          {/* L3 setup checklist: the agent's suggestions and the next cards (src/setup/SetupRailCard). */}
          <div data-testid="setup-rail-slot" style={{ display: "contents" }}>
            <SetupRailCard s={s} highControl={highControl} go={goRoute} />
          </div>
          {/* HUP-S10.3 — widgets (sandboxed tiles) and daemons (scheduled tasks inside a budget) */}
          <FoldSection label="Widgets"><WidgetsPanel sources={appWidgetSources} /></FoldSection>
          <FoldSection label="Scheduled tasks"><DaemonsPanel /></FoldSection>
          <FoldSection label="Recent transactions">
          <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
            <div style={{ display: "flex", alignItems: "center", padding: "12px 16px", borderBottom: "1px solid var(--line-1)" }}>
              <span style={{ fontSize: 13.5, fontWeight: 500 }}>Recent transactions</span>
              <span className="mono" style={{ marginLeft: "auto", fontSize: 9.5, letterSpacing: ".1em", textTransform: "uppercase", color: "var(--tx-3)" }}>
                local node
              </span>
            </div>
            {txEmpty && (
              <p style={{ fontSize: 12.5, lineHeight: 1.55, color: "var(--tx-3)", margin: 0, padding: 16 }}>
                No transactions yet. When you send, stake, or claim, each signed action appears here — witnessed, linking to CitrateScan.
              </p>
            )}
            {recentTx.map((tx, i) => (
              <div key={i} className={tx.rowClass} style={{ display: "flex", alignItems: "center", gap: 10, padding: "10px 16px", borderBottom: "1px solid var(--line-1)" }}>
                <span style={{ flex: 1, minWidth: 0 }}>
                  <span style={{ display: "block", fontSize: 12.5, fontWeight: 500, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{tx.kind}</span>
                  <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)" }}>
                    {tx.hashShort} · {tx.time}
                  </span>
                </span>
                <span className="mono tabular" style={{ fontSize: 12, color: tx.amtColor, whiteSpace: "nowrap" }}>
                  {tx.amount}
                </span>
              </div>
            ))}
            {txMore && (
              <a
                href="#/wallet"
                onClick={(e) => {
                  e.preventDefault();
                  store.setState({ wTab: "activity" });
                  store.go("wallet");
                }}
                style={{ fontSize: 11.5, padding: "9px 16px", color: "var(--accent-text)", textDecoration: "none" }}
              >
                All activity →
              </a>
            )}
          </div>
          </FoldSection>
          <FoldSection label="Tutorials">
          <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
            <div style={{ padding: "12px 16px", borderBottom: "1px solid var(--line-1)", fontSize: 13.5, fontWeight: 500 }}>Tutorials</div>
            {tutorials.map((tu, i) => (
              <div key={i} style={{ display: "flex", alignItems: "center", gap: 10, padding: "10px 16px", borderBottom: "1px solid var(--line-1)", opacity: tu.opacity }}>
                <span style={{ flex: 1, minWidth: 0 }}>
                  <span style={{ display: "block", fontSize: 12.5, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{tu.title}</span>
                  <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)" }}>
                    {tu.sub}
                  </span>
                </span>
                {tu.locked ? (
                  <span className="mono" style={{ fontSize: 10, color: tu.ctaColor, whiteSpace: "nowrap" }}>
                    {tu.cta}
                  </span>
                ) : (
                  <button
                    className="mono"
                    onClick={() => void store.openExternal(tu.url)}
                    style={{ fontSize: 10, color: tu.ctaColor, whiteSpace: "nowrap", background: "none", border: "none", cursor: "pointer", padding: 0 }}
                  >
                    {tu.cta}
                  </button>
                )}
              </div>
            ))}
          </div>
          </FoldSection>
        </div>
        )}
      </div>
    </div>
  );
}
