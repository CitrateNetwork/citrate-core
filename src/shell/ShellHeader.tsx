// =====================================================================
// citrate-core: the shell header (L3-WP11, lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md, design board 02)
//
// Sits above the entitlement banner and PlaceView in App.tsx's Shell. This first part carries the
// setup pill ("Setup 3/9", src/setup/SetupPill.tsx), which opens the checklist modal; a card's
// route action opens through store.go. Data sources (Rule 7): the setup registry and each card's
// own progress source (src/setup/view.ts); high-control mode (./highControl.ts) decides whether
// high-control-only cards count. The account menu (L3-WP10: name, email, the high-control toggle,
// Log out) is always there; the pill shows once a card is registered.
//
// The sync chip (./ShellHeaderSyncChip.tsx) shows the sidebar's node line. The inbox bell
// (src/notify/InboxBell.tsx, L3-WP15b) counts unread and waiting items from the registered inbox
// sources and opens the inbox panel; mounting it starts those sources once. Later parts of L3-WP11
// add their slots here as their sources merge: the places and the gear (L3-WP09). The HIC pill
// (./ShellHeaderHicPill.tsx, part c) shows on the Agent place the level a new session runs at.
// The Full autonomy banner (./FullAutonomyBanner.tsx, 0.6.3 AI-7) shows on every place while it
// is on (core's full_autonomy_status), with Stop.
// =====================================================================
import { useCallback } from "react";
import { bridge } from "../bridge";
import type { AppState } from "./state";
import { useHighControl } from "./highControl";
import { AccountMenu, type AccountMenuStore } from "./AccountMenu";
import { SyncChip } from "./ShellHeaderSyncChip";
import { HicPill } from "./ShellHeaderHicPill";
import { FullAutonomyBanner } from "./FullAutonomyBanner";
import { desktopFullAutonomyIo } from "../agent/modes/fullAutonomy";
import { InboxBell } from "../notify/InboxBell";
import { SetupPill } from "../setup/SetupPill";
import { useSetupView } from "../setup/view";

export interface ShellHeaderProps {
  store: AccountMenuStore & { go(route: string): void };
  s: AppState;
}

export function ShellHeader({ store, s }: ShellHeaderProps) {
  const highControl = useHighControl();
  const view = useSetupView(s, highControl);
  const go = useCallback((route: string) => store.go(route), [store]);
  const readHic = useCallback(() => bridge.hic.levelGet(null), []);
  return (
    <header
      data-testid="shell-header"
      style={{ display: "flex", alignItems: "center", justifyContent: "flex-end", gap: 8, padding: "6px 26px", borderBottom: "1px solid var(--line-1)", flexShrink: 0 }}
    >
      {/* 0.6.3 AI-7: on every place while Full autonomy is on, with Stop. */}
      <FullAutonomyBanner io={desktopFullAutonomyIo} />
      <HicPill route={s.route} read={readHic} go={go} />
      <SyncChip s={s} go={go} />
      <InboxBell go={go} />
      {view.count.total > 0 && <SetupPill s={s} highControl={highControl} go={go} />}
      <AccountMenu store={store} s={s} />
    </header>
  );
}
