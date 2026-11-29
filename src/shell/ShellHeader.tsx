// =====================================================================
// citrate-core: the shell header (L3-WP11, lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md, design board 02)
//
// Sits above the entitlement banner and PlaceView in App.tsx's Shell. This first part carries the
// setup pill ("Setup 3/9", src/setup/SetupPill.tsx), which opens the checklist modal; a card's
// route action opens through store.go. Data sources (Rule 7): the setup registry and each card's
// own progress source (src/setup/view.ts); high-control mode (./highControl.ts) decides whether
// high-control-only cards count. With no card registered the header renders nothing, so it never
// adds an empty bar.
//
// Later parts of L3-WP11 add their slots here as their sources merge: the places and the gear
// (L3-WP09), the inbox bell (L3-WP15), the HIC pill (L2 HicLevelPicker) and the account menu.
// =====================================================================
import { useCallback } from "react";
import type { AppState } from "./state";
import { useHighControl } from "./highControl";
import { SetupPill } from "../setup/SetupPill";
import { useSetupView } from "../setup/view";

export interface ShellHeaderProps {
  store: { go(route: string): void };
  s: AppState;
}

export function ShellHeader({ store, s }: ShellHeaderProps) {
  const highControl = useHighControl();
  const view = useSetupView(s, highControl);
  const go = useCallback((route: string) => store.go(route), [store]);
  if (view.count.total === 0) return null;
  return (
    <header
      data-testid="shell-header"
      style={{ display: "flex", alignItems: "center", justifyContent: "flex-end", gap: 8, padding: "6px 26px", borderBottom: "1px solid var(--line-1)", flexShrink: 0 }}
    >
      <SetupPill s={s} highControl={highControl} go={go} />
    </header>
  );
}
