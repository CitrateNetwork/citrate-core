// L3-WP17 (part a): the once-per-card celebration passes axe-core, its check mark is decorative,
// and its close button's accessible name starts with the visible word (WCAG 2.5.3 label in name),
// so a speech-input user can say "OK".
import { afterEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { Celebration } from "./Celebration";
import { card } from "./testCards";
import type { SetupEntry } from "./view";

afterEach(() => cleanupMounted());

const entry: SetupEntry = { def: card("local-model", { title: "Get a local model", why: "Chat can run on this computer." }), p: { status: "done", detail: "Ready.", source: "model status", pct: null }, dismissed: false, snoozed: false, offer: null };

describe("Celebration accessibility (L3-WP17)", () => {
  it("has_no_axe_violations", async () => {
    const m = mount(<Celebration entry={entry} onClose={vi.fn()} />);
    expect(await axeFindings(m.host)).toEqual([]);
    expect(m.host.querySelector('[aria-hidden="true"]')?.textContent?.trim()).toBe("✓");
  });

  it("close_name_starts_with_the_visible_label", () => {
    const m = mount(<Celebration entry={entry} onClose={vi.fn()} />);
    const b = m.host.querySelector("button");
    const visible = b?.textContent?.trim() ?? "";
    const name = b?.getAttribute("aria-label") ?? visible;
    expect(visible).toBe("OK");
    expect(name.startsWith(visible)).toBe(true);
    expect(name).toContain("Get a local model is done");
  });
});
