// =====================================================================
// citrate-core: the header setup pill (L3-WP04b). "Setup 3/9": the visible cards whose data
// source says done, out of every visible card (a hidden card still counts). Opens the checklist
// modal. Renders nothing while no card is registered. Mounted by ShellHeader (L3-WP11); L4 may
// also mount it inside the Agent surface (lane file 2.2).
// =====================================================================
import { orchardSetup } from "../onboarding/OrchardSetup";
import { useState } from "react";
import { pillLabel } from "./progress";
import { SetupModal, type SetupSurfaceProps } from "./SetupModal";
import { useSetupView } from "./view";

export function SetupPill({ s, highControl, go }: SetupSurfaceProps) {
  const view = useSetupView(s, highControl);
  const [open, setOpen] = useState(false);
  if (view.count.total === 0) return null;
  const allDone = view.count.done === view.count.total;
  return (
    <>
      <button
        className={orchardSetup() ? "btn btn-ghost btn-sm oset oset-pill" : "btn btn-ghost btn-sm mono"}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(true)}
        style={{ fontSize: 10.5, color: allDone ? "var(--ok)" : "var(--tx-2)", borderRadius: 999 }}
      >
        {pillLabel(view.count)}
      </button>
      {open && <SetupModal s={s} highControl={highControl} go={go} onClose={() => setOpen(false)} />}
    </>
  );
}
