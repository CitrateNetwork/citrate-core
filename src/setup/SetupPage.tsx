// =====================================================================
// citrate-core: Agent › Setup (L3-WP09), the setup checklist as a page. The same cards as the
// header pill's modal (SetupGroups), each with its status, detail and data source (Rule 7: the
// card's own `progress` source, shown under "How we know"). Celebrations stay in the modal.
// =====================================================================
import { useCallback } from "react";
import type { AppState } from "../shell/state";
import { useHighControl } from "../shell/highControl";
import { SetupGroups } from "./SetupModal";
import { useSetupView } from "./view";

const noop = () => {};

export function SetupPage({ store, s }: { store: { go(route: string): void }; s: AppState }) {
  const highControl = useHighControl();
  const view = useSetupView(s, highControl);
  const go = useCallback((route: string) => store.go(route), [store]);
  return (
    <div data-testid="setup-page" style={{ padding: "20px 26px 24px", maxWidth: 720, boxSizing: "border-box" }}>
      <h2 style={{ fontFamily: "var(--font-display)", fontWeight: 420, fontSize: 24, margin: 0 }}>
        {view.count.total === 0 ? "Setup" : `Setup, ${view.count.done} of ${view.count.total} done`}
      </h2>
      {view.count.total === 0 ? (
        <p style={{ fontSize: 13, color: "var(--tx-2)" }}>No setup steps are registered in this build.</p>
      ) : (
        <SetupGroups view={view} go={go} after={noop} />
      )}
    </div>
  );
}
