// =====================================================================
// citrate-core: the setup rail card (L3-WP04b). The agent's suggestions first ("Your agent
// suggests: ..." with its reason; the card stays todo until its own source says done), then the
// next one or two cards to act on, and a stamp for any card that just finished. "Later" snoozes a
// card for a day. Mounted by L4 in the Agent surface rail (lane file 2.2).
// =====================================================================
import { orchardSetup, SetupTrack } from "../onboarding/OrchardSetup";
import { useId, useState } from "react";
import { Celebration, celebrationLine, useCelebrations } from "./Celebration";
import { pillLabel } from "./progress";
import { CardActionButton, SetupModal, type SetupSurfaceProps } from "./SetupModal";
import { setupActions } from "./setupSlice";
import { useSetupView, type SetupEntry } from "./view";

export const SNOOZE_MS = 24 * 60 * 60 * 1000;

function RailRow({ e, go }: { e: SetupEntry; go: (route: string) => void }) {
  return (
    <div data-setup-card={e.def.id} style={{ padding: "10px 16px", borderBottom: "1px solid var(--line-1)" }}>
      <span style={{ display: "block", fontSize: 12.5 }}>{e.offer ? `Your agent suggests: ${e.def.title}` : e.def.title}</span>
      {e.offer && <span style={{ display: "block", fontSize: 11.5, lineHeight: 1.5 }}>{e.offer.reason}</span>}
      <span style={{ display: "block", fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.5 }}>{e.p.detail}</span>
      <div style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, marginTop: 6 }}>
        {(e.p.status === "todo" || e.p.status === "running") && <CardActionButton action={e.def.action} title={e.def.title} go={go} />}
        <button className="btn btn-ghost btn-sm" aria-label={`Later: ${e.def.title}`} onClick={() => setupActions.snooze(e.def.id, Date.now() + SNOOZE_MS)}>
          Later
        </button>
      </div>
    </div>
  );
}

export function SetupRailCard({ s, highControl, go }: SetupSurfaceProps) {
  const orchard = orchardSetup();
  const view = useSetupView(s, highControl);
  const { fresh, close } = useCelebrations(view.entries);
  const [open, setOpen] = useState(false);
  const titleId = useId();
  if (view.count.total === 0) return null;
  return (
    <section className={orchard ? "surface oset oset-rail" : "surface"} aria-labelledby={titleId} style={{ display: "flex", flexDirection: "column" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 10, padding: "12px 16px", borderBottom: "1px solid var(--line-1)" }}>
        <h2 id={titleId} style={{ fontSize: 13.5, fontWeight: 500, margin: 0, flex: 1 }}>
          {pillLabel(view.count)}
        </h2>
        <button className="btn btn-ghost btn-sm" aria-haspopup="dialog" aria-expanded={open} onClick={() => setOpen(true)}>
          Open checklist
        </button>
      </div>
      {orchard && <SetupTrack {...view.count} />}
      <div role="status" aria-live="polite" className="sr-only">
        {fresh.map(celebrationLine).join(" ")}
      </div>
      {fresh.map((e) => (
        <Celebration key={e.def.id} entry={e} onClose={() => close(e.def.id)} />
      ))}
      {[...view.offered, ...view.next].map((e) => (
        <RailRow key={e.def.id} e={e} go={go} />
      ))}
      {open && <SetupModal s={s} highControl={highControl} go={go} onClose={() => setOpen(false)} />}
    </section>
  );
}
