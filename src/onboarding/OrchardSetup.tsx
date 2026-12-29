// ORCHARD-068 WP1. Presentation only. The calling surface still owns all actions, text and live counts.
import type { ReactNode } from "react";
import { flag } from "../shell/flags";
import type { SetupId } from "../setup/types";
import "../styles/orchardOnboarding.css";

export const orchardSetup = () => flag("ORCHARD_UI");

export function Grove({ scene }: { scene: 1 | 2 | 3 | 4 | 5 | 6 }) {
  return <img className="oset-scene" alt="" aria-hidden="true" draggable={false} src={`/orchard/scenes/${scene}.svg`} />;
}

/** The sky and trees sit behind the card. An absent image never takes away an action. */
export function OrchardEntry({ children, kind }: { children: ReactNode; kind: "welcome" | "resume" }) {
  return (
    <main className="oset oset-entry" data-register="charter" data-entry={kind}>
      <Grove scene={kind === "welcome" ? 1 : 4} />
      <div className="oset-entry-layout">
        <section className="oset-entry-card">{children}</section>
      </div>
    </main>
  );
}

/** A visual duplicate of the existing, spoken count. Never adds a second progressbar to a measured task. */
export function SetupTrack({ done, total }: { done: number; total: number }) {
  if (!total) return null;
  return (
    <span className="oset-track" aria-hidden="true">
      <span style={{ width: `${(100 * done) / total}%` }} />
    </span>
  );
}

const drawing: Record<SetupId, ReactNode> = {
  "first-run": <><path d="M12 21V11M12 16C5 16 3 13 3 8c6 0 9 3 9 8ZM12 12c0-6 4-9 9-9 0 6-3 9-9 9Z" /></>,
  build: <path d="m12 3 9 5-9 5-9-5 9-5ZM3 12l9 5 9-5M3 16l9 5 9-5" />,
  network: <><circle cx="12" cy="5" r="2.5" /><circle cx="5" cy="18" r="2.5" /><circle cx="19" cy="18" r="2.5" /><path d="m6 15.5 5-8.5m2 0 5 8.5M8 18h8" /></>,
  train: <><path d="M4 19v-5M10 19V9M16 19V5M21 19V3" /></>,
};

export function SetupGlyph({ group }: { group: SetupId }) {
  return (
    <span className="oset-glyph" data-glyph={group} aria-hidden="true">
      <svg viewBox="0 0 24 24" width="19" height="19" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        {drawing[group]}
      </svg>
    </span>
  );
}
