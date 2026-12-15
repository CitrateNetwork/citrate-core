// The follow and scroll helpers every chat surface shares. 0.6.2: chats read newest at the bottom
// again (the newest-at-the-top helper of L4-WP02 is gone with that layout), and follow within
// STICK_THRESHOLD_PX of the bottom through useStickToBottom (chatLayoutFollow.tsx).
import { afterEach, describe, expect, it, vi } from "vitest";
import { followIfPinned, prefersReducedMotion, registerFollower, scrollToEdge, shouldFollow, STICK_THRESHOLD_PX } from "./chatLayout";

afterEach(() => vi.unstubAllGlobals());

describe("chatLayout: newest at the bottom", () => {
  it("shouldFollow_within_80px_of_bottom", () => {
    expect(STICK_THRESHOLD_PX).toBe(80);
    const at = (scrollTop: number) => shouldFollow({ scrollHeight: 2000, scrollTop, clientHeight: 400 }, STICK_THRESHOLD_PX);
    expect(at(1600)).toBe(true);
    expect(at(1521)).toBe(true);
    expect(at(1520)).toBe(false);
    expect(at(0)).toBe(false);
    // Overscroll on macOS can report a position past the bottom: that is still the bottom.
    expect(at(1612)).toBe(true);
    // Content shorter than the pane always follows.
    expect(shouldFollow({ scrollHeight: 200, scrollTop: 0, clientHeight: 400 }, STICK_THRESHOLD_PX)).toBe(true);
  });

  it("followIfPinned_asks_the_registered_surface_and_only_it", () => {
    const el = {};
    const follow = vi.fn();
    expect(followIfPinned(el)).toBe(false);
    const off = registerFollower(el, follow);
    expect(followIfPinned(el)).toBe(true);
    expect(follow).toHaveBeenCalledTimes(1);
    expect(followIfPinned({})).toBe(false);
    expect(followIfPinned(null)).toBe(false);
    // A later registration replaces the first; the first's unregister then leaves it in place.
    const second = vi.fn();
    const off2 = registerFollower(el, second);
    off();
    expect(followIfPinned(el)).toBe(true);
    expect(second).toHaveBeenCalledTimes(1);
    off2();
    expect(followIfPinned(el)).toBe(false);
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
