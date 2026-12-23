// =====================================================================
// citrate-core: the control-level step of first run (L3-WP01 part a, design board 01)
//
// The second and last first-run step: the same chooser as the control-level card
// (src/setup/cards/controlLevel.tsx), so core prepares the change, shows its consequences and
// confirms it (L2-WP04 setup answer). HIC-X is not offered here. "Not now" leaves the level at
// HIC-1 (asks each time) and the card stays on the setup list.
// =====================================================================
import { Grove, orchardSetup } from "../../onboarding/OrchardSetup";
import { ControlLevelBody } from "../cards/controlLevel";

export const HIC_SIGNING_LINE = "At every level, signing and key operations wait for you.";

export function HicStep({ onDone }: { onDone: () => void }) {
  const orchard = orchardSetup();
  return (
    <div data-register="charter" data-testid="first-run-hic" className={orchard ? "oset oset-control" : undefined} style={orchard ? undefined : { height: "100vh", overflow: "auto", background: "var(--srf-0)", display: "flex", justifyContent: "center", padding: "56px 24px" }}>
      {orchard && <Grove scene={3} />}
      <main aria-labelledby="first-run-hic-title" style={{ width: "100%", maxWidth: 560, display: "flex", flexDirection: "column", gap: 14 }}>
        <span className={orchard ? "oset-kicker" : "mono"} style={{ fontSize: 10, letterSpacing: ".13em", textTransform: "uppercase", color: "var(--tx-3)" }}>
          Setup · 2 of 2 · Control level
        </span>
        <h1 id="first-run-hic-title" style={{ fontFamily: "var(--font-display)", fontWeight: 400, fontSize: 30, lineHeight: 1.15, margin: 0 }}>
          Choose your control level
        </h1>
        <p style={{ fontSize: 14, lineHeight: 1.55, color: "var(--tx-2)", margin: 0 }}>
          This is how much your agent may do before it asks you. You can change it any time in the setup list.
        </p>
        <p className={orchard ? "oset-signing" : undefined} style={{ fontSize: 13, lineHeight: 1.55, color: "var(--tx-1)", margin: 0 }}>{HIC_SIGNING_LINE}</p>
        <div className="surface" style={{ padding: 18 }}>
          <ControlLevelBody onClose={onDone} />
        </div>
      </main>
    </div>
  );
}
