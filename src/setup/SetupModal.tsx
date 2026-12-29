// =====================================================================
// citrate-core: the setup checklist modal (L3-WP04b, design board 03)
//
// Every visible card, grouped by setup. Each card shows its status in words, the detail its
// data source gave, what it gives you (`why`), what it changes on your computer or account
// (`teach.changes`), and how we know (its source, Rule 7). A bar shows only when progress is
// measured. Built on ModalDialog: named dialog, focus starts on Close and stays inside, Escape
// closes, focus returns to the opener. Both dialogs portal to document.body, so an ancestor with
// a transform (the cc-fade-up panel, a header or rail) never becomes their containing block.
// =====================================================================
import { orchardSetup, SetupGlyph, SetupTrack } from "../onboarding/OrchardSetup";
import { useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ModalDialog } from "../shell/ModalDialog";
import type { AppState } from "../shell/state";
import { Celebration, celebrationLine, useCelebrations } from "./Celebration";
import { setupActions } from "./setupSlice";
import type { CardAction, CardStatus } from "./types";
import { useSetupView, type SetupEntry, type SetupView } from "./view";

export interface SetupSurfaceProps {
  s: AppState;
  highControl: boolean;
  /** Opens an app route (store.go at the mount point). */
  go: (route: string) => void;
}

export const STATUS_WORD: Readonly<Record<CardStatus, { word: string; fg: string }>> = {
  todo: { word: "to do", fg: "var(--tx-2)" },
  running: { word: "in progress", fg: "var(--warn)" },
  done: { word: "done", fg: "var(--ok)" },
  blocked: { word: "waiting", fg: "var(--tx-3)" },
  unavailable: { word: "not available", fg: "var(--tx-3)" },
};

/** A card's action: a route (then `after`, e.g. close the modal), a run, or a body in a modal. */
export function CardActionButton({ action, title, go, after }: { action: CardAction; title: string; go: (route: string) => void; after?: () => void }) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const onClick = () => {
    if (action.kind === "route") {
      go(action.route);
      after?.();
    } else if (action.kind === "modal") setOpen(true);
    else {
      setBusy(true);
      setError(null);
      action
        .run()
        .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)))
        .finally(() => setBusy(false));
    }
  };
  const Body = action.kind === "modal" ? action.body : null;
  return (
    <>
      <button className="btn btn-sm" onClick={onClick} disabled={busy}>
        {action.label}
      </button>
      {error && (
        <span role="alert" style={{ fontSize: 11.5, color: "var(--danger)" }}>
          That did not work: {error}
        </span>
      )}
      {open &&
        Body &&
        createPortal(
          <ModalDialog label={title} onEscape={() => setOpen(false)} focusKey={title} register="charter" zIndex={1210} panelStyle={{ background: "var(--bg-1)", borderRadius: 12, padding: 20, maxWidth: 560, width: "100%", maxHeight: "86vh", overflow: "auto" }}>
            <Body onClose={() => setOpen(false)} />
          </ModalDialog>,
          document.body,
        )}
    </>
  );
}

function CardRow({ e, go, onClose }: { e: SetupEntry; go: (route: string) => void; onClose: () => void }) {
  const { def, p } = e;
  const tone = STATUS_WORD[p.status];
  const actionable = p.status === "todo" || p.status === "running";
  return (
    <li data-setup-card={def.id} data-setup-state={orchardSetup() ? p.status : undefined} style={{ listStyle: "none", padding: "12px 0", borderTop: "1px solid var(--line-1)", opacity: e.dismissed ? 0.6 : 1 }}>
      <div style={{ display: "flex", alignItems: "baseline", gap: 8 }}>
        <span className="mono" style={{ fontSize: 9.5, letterSpacing: ".1em", textTransform: "uppercase", color: "var(--tx-3)" }}>{def.eyebrow}</span>
        <span style={{ fontSize: 13.5, fontWeight: 500, flex: 1, minWidth: 0 }}>{def.title}</span>
        <span className="mono" style={{ fontSize: 10.5, color: tone.fg }}>{tone.word}</span>
      </div>
      <p style={{ margin: "4px 0 0", fontSize: 12.5 }}>{p.detail}</p>
      {p.pct !== null && (
        <div role="progressbar" aria-label={`${def.title} progress`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(p.pct * 100)} style={{ height: 4, background: "var(--line-1)", borderRadius: 2, margin: "6px 0" }}>
          <div style={{ width: `${Math.round(p.pct * 100)}%`, height: "100%", background: "var(--ok)", borderRadius: 2 }} />
        </div>
      )}
      {e.offer && actionable && !e.dismissed && !e.snoozed && <p style={{ margin: "4px 0 0", fontSize: 12 }}>Your agent suggests: {e.offer.reason}</p>}
      <p style={{ margin: "4px 0 0", fontSize: 12, color: "var(--tx-2)" }}>{def.why}</p>
      <p style={{ margin: "2px 0 0", fontSize: 12, color: "var(--tx-2)" }}>What this changes: {def.teach.changes}</p>
      <p className="mono" style={{ margin: "2px 0 0", fontSize: 10.5, color: "var(--tx-3)" }}>How we know: {p.source}</p>
      <div style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, marginTop: 8 }}>
        {actionable && !e.dismissed && <CardActionButton action={def.action} title={def.title} go={go} after={onClose} />}
        {def.teach.learnMore && <CardActionButton action={{ kind: "route", ...def.teach.learnMore }} title={def.title} go={go} after={onClose} />}
        {p.status !== "done" &&
          (e.dismissed || e.snoozed ? (
            <button className="btn btn-ghost btn-sm" aria-label={`Show ${def.title} again`} onClick={() => setupActions.restore(def.id)}>
              Show again
            </button>
          ) : (
            <button className="btn btn-ghost btn-sm" aria-label={`Hide ${def.title}`} onClick={() => setupActions.dismiss(def.id)}>
              Hide
            </button>
          ))}
      </div>
    </li>
  );
}

/** Every visible card, grouped by setup. `after` runs once a route action has opened its route. */
export function SetupGroups({ view, go, after }: { view: SetupView; go: (route: string) => void; after: () => void }) {
  const uid = useId();
  return (
    <>
      {view.groups.map((g) => (
        <section className={orchardSetup() ? "oset oset-group" : undefined} key={g.setup} aria-labelledby={`${uid}-${g.setup}`} style={{ marginTop: 16 }}>
          <h3 id={`${uid}-${g.setup}`} style={{ fontSize: 12, margin: "0 0 4px", color: "var(--tx-2)" }}>
            {orchardSetup() && <SetupGlyph group={g.setup} />}{g.label}
          </h3>
          <ul style={{ margin: 0, padding: 0 }}>
            {g.entries.map((e) => (
              <CardRow key={e.def.id} e={e} go={go} onClose={after} />
            ))}
          </ul>
        </section>
      ))}
    </>
  );
}

export function SetupModal({ s, highControl, go, onClose }: SetupSurfaceProps & { onClose: () => void }) {
  const orchard = orchardSetup();
  const view = useSetupView(s, highControl);
  const { fresh, close } = useCelebrations(view.entries);
  const uid = useId();
  const closeButton = useRef<HTMLButtonElement | null>(null);
  // Closing a stamp removes the focused button: keep focus inside the dialog.
  const closeStamp = (id: string) => {
    close(id);
    closeButton.current?.focus();
  };
  return createPortal(
    <ModalDialog labelledBy={`${uid}-title`} onEscape={onClose} focusKey="setup-modal" register="charter" zIndex={1200} panelStyle={{ background: orchard ? "var(--srf-0)" : "var(--bg-1)", borderRadius: orchard ? 24 : 12, padding: 20, maxWidth: orchard ? 700 : 640, width: "100%", maxHeight: "86vh", overflow: "auto" }}>
      <div className={orchard ? "oset oset-dialog-heading" : undefined} style={{ display: "flex", alignItems: "center", gap: 10 }}>
        <h2 id={`${uid}-title`} style={{ fontSize: 16, margin: 0, flex: 1 }}>
          Setup, {view.count.done} of {view.count.total} done
        </h2>
        <button ref={closeButton} className="btn btn-ghost btn-sm" data-autofocus onClick={onClose}>
          Close
        </button>
      </div>
      {orchard && <SetupTrack {...view.count} />}
      <div role="status" aria-live="polite" className="sr-only">
        {fresh.map(celebrationLine).join(" ")}
      </div>
      {fresh.map((e) => (
        <Celebration key={e.def.id} entry={e} onClose={() => closeStamp(e.def.id)} />
      ))}
      <SetupGroups view={view} go={go} after={onClose} />
    </ModalDialog>,
    document.body,
  );
}
