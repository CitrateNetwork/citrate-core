// 0.6.0 L3-WP00 characterization: the first-run coach and the toast as they are on citrate-core
// a826e441, pinned before L3-WP04/WP07 (checklist cards, coach retirement and honest copy) change
// them. A failure here means the coach or the toast changed: update the expectation only together
// with that reviewed change.
//
// L3-WP07 (AR-E4.6, F-11) retired the coach: its Groups step claimed "you already have a model
// running" whatever the model's state. The two coach pins were removed with it
// (docs/adr/ADR-2026-11-29-l3-coach-retired.md); this suite now pins that no coach overlay mounts.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, it, expect } from "vitest";
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Toast } from "../../../Chrome";
import { freshState, type AppState } from "../../../state";

/** Static markup with React's text-node separators removed. */
const markup = (el: ReactElement) => renderToStaticMarkup(el).replace(/<!-- -->/g, "");

function done(over: Partial<AppState> = {}): AppState {
  return { ...freshState("p1"), stage: "done", queue: [], ...over };
}

describe("L3-WP00 characterization: coach and toast", () => {
  it("no_coach_overlay_mounts", () => {
    // L3-WP07: the coach overlay is retired; the setup cards (src/setup/) carry its steps.
    const app = readFileSync(join(process.cwd(), "src", "App.tsx"), "utf8");
    const chrome = readFileSync(join(process.cwd(), "src", "shell", "Chrome.tsx"), "utf8");
    expect(app).not.toMatch(/<Coach\b/);
    expect(chrome).not.toMatch(/export function Coach\b/);
  });

  it("toast_renders_its_text_only_when_set", () => {
    expect(markup(<Toast s={done({ toast: null })} />)).toBe("");
    const html = markup(<Toast s={done({ toast: "Node started" })} />);
    expect(html).toContain("Node started");
    // Plain text, rendered escaped: a toast never carries markup.
    expect(markup(<Toast s={done({ toast: "<b>x</b>" })} />)).toContain("&lt;b&gt;x&lt;/b&gt;");
  });
});
