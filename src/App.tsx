import { useEffect } from "react";
import { WagmiProvider } from "wagmi";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { wagmiConfig } from "./wagmi";
import { store, useStore } from "./shell/store";
import { wireDeepLinks } from "./shell/deepLink";
import { AppState } from "./shell/state";
import { bridge } from "./bridge";
import { Onboarding } from "./onboarding/Onboarding";
import { AccessPassGate } from "./onboarding/AccessPassGate";
import { SetupBadge } from "./onboarding/SetupBadge";
import { accessPassStatus } from "./onboarding/accessPass";
import { flag } from "./shell/flags";
import "./styles/orchard.css";
import { OrchardGroupDock } from "./components/OrchardGroupMenu";
import { Sidebar, ROUTES, SIDEBAR_WIDTH, SIDEBAR_COLLAPSED_WIDTH } from "./shell/Sidebar";
import { useLayoutShortcut } from "./shell/layoutShortcuts";
import { PlaceView } from "./shell/PlaceView";
import { ShellHeader } from "./shell/ShellHeader";
import { registerFor } from "./shell/places";
import { SignatureCeremony, WalletReviewModal, Toast, DemoPanel } from "./shell/Chrome";
import { GateOrApp, UpdateBanner } from "./shell/UpdateBanner";
import { useAppUpdate } from "./shell/updater";
import { NetworkCompatGate } from "./shell/NetworkCompatGate";
import { memberCleanup } from "./shell/session/sensitiveData";
import { AuthGate } from "./shell/AuthGate";
import { SignedForYou } from "./budgets/SignedForYou";
import { entitlementBanner, BANNER_TONE_TOKENS } from "./shell/entitlementBanner";
import { runBannerAction } from "./shell/actions/l3/membership";
import { reachedStep, setJoinFunnelConsent, stepForStage, funnelConsented, setTelemetryConsent } from "./privacy/joinFunnel";
import { JoinStepsNote } from "./privacy/JoinStepsNote";
// L3-WP05: registers the setup checklist cards (each names its data source in its own file).
import { refreshCardSources } from "./setup/cards";
import { controlLevelSlice } from "./setup/cards/controlLevel";
import { HicStep } from "./setup/firstRun/HicStep";
import { finishHicStep, firstRunSlice, needsHicStep } from "./setup/firstRun/firstRun";

const queryClient = new QueryClient();

const toggleSidebar = () => store.toggleSidebar();

function Shell({ s }: { s: AppState }) {
  const orchard = flag("ORCHARD_UI");
  const reg = orchard ? "charter" : registerFor(s.route);
  // 0.5.4: the sidebar collapses to its icons (⌘B / Ctrl+B, or its toggle); the choice is persisted.
  useLayoutShortcut("sidebar", toggleSidebar);
  const sideW = s.sidebarCollapsed ? SIDEBAR_COLLAPSED_WIDTH : SIDEBAR_WIDTH;
  // L3-WP05: the control-level card reads core's setup answer once the shell is up.
  useEffect(() => refreshCardSources(), []);
  // L3-WP01a: the second first-run step, shown once while core's setup answer is unanswered.
  const controlLevel = controlLevelSlice.use();
  const firstRun = firstRunSlice.use();

  // banner (entitlement): copy + tone are a pure, tested function (entitlementBanner.ts).
  const banner = entitlementBanner(s);
  const bannerShow = banner.show;
  const { bg: bannerBg, bd: bannerBd, fg: bannerFg } = BANNER_TONE_TOKENS[banner.tone];
  const bannerText = banner.text;
  const bannerAction = banner.cta ? banner.action : null;

  if (needsHicStep(controlLevel, firstRun)) return <HicStep onDone={() => finishHicStep(store)} />;

  return (
    <div data-orchard={orchard || undefined} style={{ height: "100%", display: "grid", gridTemplateColumns: sideW + "px 1fr", overflow: "hidden", transition: "grid-template-columns var(--dur-fast) var(--ease-standard)" }}>
      <OrchardGroupDock>
      <Sidebar store={store} s={s} />
      <main style={{ minWidth: 0, minHeight: 0, display: "flex", flexDirection: "column", background: "var(--srf-0)", color: "var(--tx-1)" }} data-register={reg}>
        {/* L3-WP11: the shell header (setup pill), above the entitlement banner. */}
        <ShellHeader store={store} s={s} />
        {bannerShow && (
          <div data-testid="entitlement-banner" data-tone={banner.tone} style={{ display: "flex", alignItems: "center", gap: 12, padding: "9px 26px", background: bannerBg, borderBottom: "1px solid " + bannerBd }}>
            <span style={{ width: 7, height: 7, borderRadius: 999, background: bannerBd, flexShrink: 0 }}></span>
            <span style={{ fontSize: 12.5, color: bannerFg, flex: 1 }}>{bannerText}</span>
            {/* L3-WP19: renew, upgrade (the guarded checkout) or verify identity, per the banner. */}
            {bannerAction && (
              <button
                className={banner.tone === "brand" ? "btn btn-primary btn-sm" : "btn btn-ghost btn-sm"}
                data-testid="entitlement-banner-cta"
                onClick={() => void runBannerAction(store, bannerAction)}
              >
                {banner.ctaLabel}
              </button>
            )}
          </div>
        )}
        {/* Five-place navigation (0.5.2): the place's tabs, then the surface for the tab. */}
        <PlaceView store={store} s={s} />
        {/* SETUP-BADGE-066 (#1979): membership setup as a corner badge on every page, never over
            the chat composer; gone once every step is done, back if one regresses. */}
        <SetupBadge store={store} s={s} />
      </main>
      </OrchardGroupDock>
    </div>
  );
}

function Root() {
  const s = useStore();
  const cleanup = memberCleanup.use();
  // W2.4 + 0.5.4: one updater per app (its checks run here, gated or not).
  const update = useAppUpdate();

  // Download gate: an install whose saved state shows a finished onboarding is recorded as
  // `existing` the first time the check runs, so it is never asked for a code later (a build
  // without a gate does nothing). Best-effort: the Shell never waits on it.
  const onboarded = s.stage === "done";
  useEffect(() => {
    if (onboarded) void accessPassStatus().catch(() => undefined);
  }, [onboarded]);

  // 0.5.2 Join funnel — gated on the live telemetry toggle (Settings › Telemetry, off by default)
  // AND on a consent that covers `joinSteps` (a pre-0.5.2 opt-in first sees JoinStepsNote).
  // Records the bare step id locally; it only leaves the machine inside a reviewed report.
  useEffect(() => {
    setJoinFunnelConsent(() => funnelConsented(store.state.telemetry, store.state.telemetryConsentVersion));
  }, []);
  useEffect(() => {
    reachedStep("open_app");
    const step = stepForStage(s.stage);
    if (step) reachedStep(step);
  }, [s.telemetry, s.telemetryConsentVersion, s.stage]);

  useEffect(() => {
    store.start();
    // In a Tauri build, hydrate app config from the real on-disk store so the
    // Settings surface reflects persisted values across restart (CORE-A1 A1.4).
    // In sim mode this reads back the current AppState and is a no-op.
    if (bridge.mode === "tauri") {
      bridge.config
        .read()
        .then((cfg) => store.setState(cfg as Partial<AppState>))
        .catch(() => {
          /* honest: a failed read leaves defaults; no fabricated values */
        });
      // Deep links (cold-start or while running): invite, pairing and claim links.
      void wireDeepLinks(store);
    }
    const onHash = () => {
      const r = (location.hash || "").replace(/^#\//, "");
      // Five-place navigation: an old route id (or a moved Settings section, `#/settings/ai`) opens
      // its new home; store.go rewrites the hash to the canonical route. Unknown ids are ignored.
      if (r && r !== store.state.route && ROUTES.indexOf(r) >= 0) {
        store.go(r);
      }
    };
    window.addEventListener("hashchange", onHash);
    onHash();
    return () => {
      store.stop();
      window.removeEventListener("hashchange", onHash);
    };
  }, []);

  // Tauri security gate: a signed-out session may only ever see the welcome
  // (s0) or the sign-in step (s1) of onboarding — never the Shell or any
  // post-sign-in stage (s2..s6/done). Anything past sign-in requires a live
  // authority session. In web-dev (sim) there is no real auth, so no gate.
  const needsAuth =
    bridge.mode === "tauri" && !s.signedIn && (cleanup.pending || cleanup.unavailable || (s.stage !== "s0" && s.stage !== "s1"));

  const body = needsAuth ? (
    <AuthGate />
  ) : s.stage !== "done" ? (
    <AccessPassGate store={store} s={s}>
      <Onboarding store={store} s={s} />
    </AccessPassGate>
  ) : (
    <Shell s={s} />
  );

  return (
    <div style={{ fontFamily: "var(--font-sans)", color: "var(--tx-1)", height: "100%", overflow: "hidden", background: "var(--srf-0)" }} data-register="charter">
      {/* 0.5.4 (#678 review P1): below a verified minimum version none of the app is rendered,
          only the update gate, so nothing behind it can be focused, clicked or reached by a
          shortcut. */}
      <GateOrApp update={update}>
        {body}
        <SignatureCeremony store={store} s={s} />
        <WalletReviewModal store={store} s={s} />
        <DemoPanel store={store} s={s} />
        <Toast s={s} />
        {/* 0.5.2 Join — one-time note for a pre-0.5.2 telemetry opt-in (the report gained joinSteps). */}
        <JoinStepsNote
          telemetry={s.telemetry}
          consentVersion={s.telemetryConsentVersion}
          onAcknowledge={() => {
            store.setState(setTelemetryConsent(true));
            store.save();
          }}
          onTurnOff={() => {
            const c = setTelemetryConsent(false); // forgets unsent steps, drops prepared reports
            store.setState(c);
            bridge.config.write({ telemetry: c.telemetry }).catch(() => {
              /* honest no-op: on the Tauri path a failed persist surfaces on next read */
            });
            store.save();
          }}
        />
        {/* HUP-S2.3: the non-modal notice after each sign-in Hermes made inside a budget. */}
        <SignedForYou />
        {/* Blocks on-chain use only when this build targets a retired genesis (reroll). */}
        <NetworkCompatGate />
        {/* W2.4 — non-blocking in-app update affordance (Tauri only; invisible in sim). */}
        <UpdateBanner update={update} />
      </GateOrApp>
    </div>
  );
}

function App() {
  return (
    <WagmiProvider config={wagmiConfig}>
      <QueryClientProvider client={queryClient}>
        <Root />
      </QueryClientProvider>
    </WagmiProvider>
  );
}

export default App;
