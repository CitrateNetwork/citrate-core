// L4-WP02: the follow and scroll helpers for a newest-at-the-top thread (groups) and, later, the
// agent chat's "Jump to latest" (L4-WP14 calls these; it does not add its own).
import { afterEach, describe, expect, it, vi } from "vitest";
import { prefersReducedMotion, scrollToEdge, shouldFollowTop } from "./chatLayout";

afterEach(() => vi.unstubAllGlobals());

describe("chatLayout: newest at the top", () => {
  it("shouldFollowTop_within_40px_of_top", () => {
    expect(shouldFollowTop({ scrollTop: 0 })).toBe(true);
    expect(shouldFollowTop({ scrollTop: 39 })).toBe(true);
    expect(shouldFollowTop({ scrollTop: 40 })).toBe(false);
    expect(shouldFollowTop({ scrollTop: 900 })).toBe(false);
    // Overscroll on macOS can report a negative top: that is still the top.
    expect(shouldFollowTop({ scrollTop: -12 })).toBe(true);
  });

  it("scrollToEdge_smooth_unless_reduced_and_falls_back_to_scrollTop", () => {
    const calls: ScrollToOptions[] = [];
    const el = { scrollTop: 300, scrollHeight: 2000, scrollTo: (o: ScrollToOptions) => calls.push(o) };
    scrollToEdge(el, "top", { reduced: false });
    scrollToEdge(el, "bottom", { reduced: true });
    expect(calls).toEqual([
      { top: 0, behavior: "smooth" },
      { top: 2000, behavior: "auto" },
    ]);
    // No scrollTo (older engines, jsdom): the position is set directly.
    const plain = { scrollTop: 300, scrollHeight: 2000 };
    scrollToEdge(plain, "top", { reduced: false });
    expect(plain.scrollTop).toBe(0);
    scrollToEdge(plain, "bottom", { reduced: false });
    expect(plain.scrollTop).toBe(2000);
  });

  it("prefersReducedMotion_reads_the_media_query_and_is_false_without_one", () => {
    expect(prefersReducedMotion()).toBe(false);
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(prefers-reduced-motion: reduce)" }));
    expect(prefersReducedMotion()).toBe(true);
    vi.stubGlobal("matchMedia", () => {
      throw new Error("no media queries here");
    });
    expect(prefersReducedMotion()).toBe(false);
  });
});
