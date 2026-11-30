// =====================================================================
// citrate-core: the high-control toggle (L3-WP10 step 2), in Settings › App and the account menu.
// Data source (Rule 7): the l3.highControl device slice (./highControl.ts), off by default; this
// switch is the member's own choice and the only writer besides tests.
// =====================================================================
import { useId } from "react";
import { setHighControl, useHighControl } from "./highControl";

export function HighControlToggle({ compact = false }: { compact?: boolean }) {
  const on = useHighControl();
  const id = useId();
  return (
    <div data-testid="high-control-toggle" style={{ display: "flex", flexDirection: "column", gap: 4 }}>
      <label htmlFor={id} style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 13 }}>
        <input id={id} type="checkbox" role="switch" checked={on} aria-describedby={`${id}-why`} onChange={(e) => setHighControl(e.target.checked)} />
        High-control mode
      </label>
      <span id={`${id}-why`} style={{ fontSize: compact ? 11 : 11.5, color: "var(--tx-3)", lineHeight: 1.5 }}>
        Shows advanced tabs and setup steps as they are added to this build. Off by default, saved on this computer.
      </span>
    </div>
  );
}
