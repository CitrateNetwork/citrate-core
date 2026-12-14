// 0.6.2: the shared chat follow (useStickToBottom + JumpToLatest), one behaviour for every chat
// surface. Newest at the bottom; pinned within 80 px of it; a reader who scrolled up is never
// moved and gets "Jump to latest" with a count; their own message always returns to the bottom;
// older history added above keeps their place; late growth and a resized window re-pin a pinned
// view; reduced motion makes every scroll instant.
//
// jsdom has no layout, so each test gives the transcript a height per item and a settable
// scrollTop, and reads what the hook writes.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { addedAbove, arrivedBelow, arrivedSince, FOLLOW_SMOOTH_PANES, JUMP_SMOOTH_PANES, JumpToLatest, newMessagesLabel, useStickToBottom } from "./chatLayoutFollow";
import { followIfPinned, shouldFollow, STICK_THRESHOLD_PX } from "./chatLayout";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ITEM_PX = 100;
const PANE_PX = 400;

interface Props {
  conversation: string;
  ids: string[];
  own?: string[];
  /** Give the hook a composer to focus after a jump. */
  composer?: boolean;
}

function Harness({ conversation, ids, own = [], composer = false }: Props) {
  const stick = useStickToBottom({
    conversation,
    ids,
    isOwn: (id) => own.includes(id),
    focusAfterJump: composer ? () => document.getElementById("composer") : undefined,
  });
  return (
    <div>
      <div data-testid="log" role="log" aria-live="polite" ref={stick.ref}>
        {ids.map((id) => (
          <p key={id}>{id}</p>
        ))}
      </div>
      <JumpToLatest show={!stick.pinned} unseen={stick.unseen} onJump={stick.jump} />
      <button type="button" data-testid="pin" onClick={stick.pin}>
        pin
      </button>
      {composer && <textarea id="composer" />}
    </div>
  );
}

let host: HTMLDivElement;
let root: Root;
let observers: { cb: () => void; targets: Set<Element> }[];

beforeEach(() => {
  observers = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private rec: { cb: () => void; targets: Set<Element> };
      constructor(cb: () => void) {
        this.rec = { cb, targets: new Set() };
        observers.push(this.rec);
      }
      observe(t: Element) {
        this.rec.targets.add(t);
      }
      unobserve(t: Element) {
        this.rec.targets.delete(t);
      }
      disconnect() {
        this.rec.targets.clear();
      }
    },
  );
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const letters = (n: number, from = 0) => Array.from({ length: n }, (_, i) => "m" + (from + i + 1));
const render = (p: Props) => act(() => root.render(<Harness {...p} />));
const log = () => host.querySelector('[data-testid="log"]') as HTMLElement;
const jumpBtn = () => host.querySelector('[data-testid="chat-jump-latest"]') as HTMLButtonElement | null;

/** A height of ITEM_PX per item (plus `extra`), a PANE_PX pane, a settable scrollTop and scrollTo. */
function layout() {
  const el = log();
  let top = 0;
  let extra = 0;
  const height = () => el.querySelectorAll("p").length * ITEM_PX + extra;
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: height });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => PANE_PX });
  Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
  const scrollTo = vi.fn((o: ScrollToOptions) => {
    top = o.top ?? top;
  });
  (el as unknown as { scrollTo: typeof scrollTo }).scrollTo = scrollTo;
  /** The member scrolls to `px` themselves (a wheel, then the scroll event it causes). */
  const readAt = (px: number) =>
    act(() => {
      el.dispatchEvent(new WheelEvent("wheel", { bubbles: true }));
      top = px;
      el.dispatchEvent(new Event("scroll"));
    });
  return { el, scrollTo, readAt, top: () => top, height, grow: (px: number) => { extra += px; } };
}

/** Ten items in a 400 px pane, laid out and settled at the bottom. */
function open(p: Props = { conversation: "c1", ids: letters(10) }) {
  render(p);
  const l = layout();
  render(p);
  return l;
}

describe("useStickToBottom: pinned to the newest message", () => {
  it("opens_at_the_bottom_with_no_jump_control", () => {
    const l = open();
    expect(l.top()).toBe(1000);
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: "auto" });
    expect(jumpBtn()).toBeNull();
    // The reader's place is kept by the hook, so the engine's own scroll anchoring is off.
    expect(l.el.style.overflowAnchor).toBe("none");
  });

  it("pinned_follows_a_new_message", () => {
    const l = open();
    render({ conversation: "c1", ids: letters(11) });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1100, behavior: "smooth" });
    expect(l.top()).toBe(1100);
    expect(jumpBtn()).toBeNull();
  });

  it("stays_pinned_within_80px_of_the_bottom_and_not_beyond", () => {
    expect(STICK_THRESHOLD_PX).toBe(80);
    const l = open();
    // 79 px from the bottom: still following.
    l.readAt(1000 - PANE_PX - 79);
    expect(jumpBtn()).toBeNull();
    render({ conversation: "c1", ids: letters(11) });
    expect(l.top()).toBe(1100);
    // 80 px from the bottom: reading.
    l.readAt(1100 - PANE_PX - 80);
    expect(jumpBtn()).not.toBeNull();
    expect(shouldFollow({ scrollHeight: 1100, scrollTop: 1100 - PANE_PX - 80, clientHeight: PANE_PX }, STICK_THRESHOLD_PX)).toBe(false);
  });

  it("pinned_follows_growth_of_the_same_items_instantly", () => {
    const l = open();
    l.scrollTo.mockClear();
    // A streamed chunk: the same ids, a taller transcript.
    l.grow(250);
    render({ conversation: "c1", ids: letters(10) });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1250, behavior: "auto" });
    expect(l.top()).toBe(1250);
  });
});

describe("useStickToBottom: a reader who scrolled up is never moved", () => {
  it("scrolled_up_no_yank_and_a_counter", () => {
    const l = open();
    l.readAt(200);
    l.scrollTo.mockClear();
    render({ conversation: "c1", ids: letters(11) });
    expect(l.top()).toBe(200);
    expect(l.scrollTo).not.toHaveBeenCalled();
    const b = jumpBtn()!;
    expect(b.textContent).toBe("1 new message");
    expect(b.getAttribute("aria-label")).toBe("Jump to latest, 1 new message");
    expect(b.classList.contains("chat-jump-unseen")).toBe(true);
    render({ conversation: "c1", ids: letters(13) });
    expect(l.top()).toBe(200);
    expect(l.scrollTo).not.toHaveBeenCalled();
    expect(jumpBtn()!.textContent).toBe("3 new messages");
    expect(jumpBtn()!.getAttribute("aria-label")).toBe("Jump to latest, 3 new messages");
    expect(jumpBtn()!.dataset.unseen).toBe("3");
    // Growth of what is on screen (a streamed chunk) does not move them either.
    l.grow(300);
    render({ conversation: "c1", ids: letters(13) });
    expect(l.top()).toBe(200);
    expect(l.scrollTo).not.toHaveBeenCalled();
  });

  it("scrolled_up_with_nothing_new_offers_the_jump_without_a_count", () => {
    const l = open();
    l.readAt(200);
    const b = jumpBtn()!;
    expect(b.textContent).toBe("Jump to latest");
    expect(b.getAttribute("aria-label")).toBe("Jump to latest message");
    expect(b.classList.contains("chat-jump-unseen")).toBe(false);
    // The arrow is decoration: the button carries the name.
    expect(b.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
  });

  it("reading_back_down_to_the_bottom_clears_the_count_and_follows_again", () => {
    const l = open();
    l.readAt(200);
    render({ conversation: "c1", ids: letters(12) });
    expect(jumpBtn()!.dataset.unseen).toBe("2");
    l.readAt(1200 - PANE_PX);
    expect(jumpBtn()).toBeNull();
    render({ conversation: "c1", ids: letters(13) });
    expect(l.top()).toBe(1300);
    // Scrolling up again starts a fresh count.
    l.readAt(100);
    expect(jumpBtn()!.textContent).toBe("Jump to latest");
  });

  it("jump_goes_to_the_bottom_smoothly_and_follows_again", () => {
    const l = open();
    l.readAt(200);
    render({ conversation: "c1", ids: letters(12) });
    act(() => jumpBtn()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1200, behavior: "smooth" });
    expect(jumpBtn()).toBeNull();
    // Following again: the next streamed chunk lands at the bottom.
    l.grow(100);
    render({ conversation: "c1", ids: letters(12) });
    expect(l.top()).toBe(1300);
  });

  it("the_smooth_scrolls_own_events_do_not_unpin_but_a_step_back_up_does", () => {
    const l = open();
    l.readAt(200);
    // A real smooth scroll returns at once and moves over the next frames.
    l.scrollTo.mockImplementation(() => {});
    act(() => jumpBtn()!.click());
    expect(jumpBtn()).toBeNull();
    const frame = (px: number) =>
      act(() => {
        l.el.scrollTop = px;
        l.el.dispatchEvent(new Event("scroll"));
      });
    // On its way down, still 100 px or more from the bottom: pinned.
    frame(350);
    frame(500);
    expect(jumpBtn()).toBeNull();
    // The member drags the scrollbar back up (no wheel event): they are reading again.
    frame(450);
    expect(jumpBtn()).not.toBeNull();
  });

  it("a_far_jump_is_instant_and_a_near_one_glides", () => {
    expect(JUMP_SMOOTH_PANES).toBe(3);
    expect(FOLLOW_SMOOTH_PANES).toBe(1);
    const l = open({ conversation: "c1", ids: letters(40) });
    // 4000 px of transcript in a 400 px pane. From the top the bottom is nine panes away.
    l.readAt(0);
    act(() => jumpBtn()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 4000, behavior: "auto" });
    // Three panes away or less glides.
    l.readAt(4000 - PANE_PX - 3 * PANE_PX);
    act(() => jumpBtn()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 4000, behavior: "smooth" });
  });

  it("a_wheel_during_the_jump_lets_the_member_read_again", () => {
    const l = open();
    l.readAt(200);
    act(() => jumpBtn()!.click());
    expect(jumpBtn()).toBeNull();
    l.readAt(300);
    expect(jumpBtn()).not.toBeNull();
    render({ conversation: "c1", ids: letters(11) });
    expect(l.top()).toBe(300);
  });
});

describe("useStickToBottom: own send, older history, another conversation", () => {
  it("own_send_always_returns_to_the_bottom", () => {
    const l = open();
    l.readAt(200);
    render({ conversation: "c1", ids: letters(11) });
    expect(jumpBtn()!.dataset.unseen).toBe("1");
    render({ conversation: "c1", ids: [...letters(11), "mine"], own: ["mine"] });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1200, behavior: "smooth" });
    expect(l.top()).toBe(1200);
    expect(jumpBtn()).toBeNull();
  });

  it("own_send_from_far_up_lands_at_once_and_never_shows_the_control", () => {
    const l = open({ conversation: "c1", ids: letters(40) });
    // Reading at the top of 4000 px: the bottom is nine panes away.
    l.readAt(0);
    expect(jumpBtn()).not.toBeNull();
    l.scrollTo.mockClear();
    render({ conversation: "c1", ids: [...letters(40), "mine"], own: ["mine"] });
    // Instant, not a glide that outlasts the window in which its scroll events are the hook's.
    expect(l.scrollTo).toHaveBeenCalledTimes(1);
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 4100, behavior: "auto" });
    expect(l.top()).toBe(4100);
    expect(jumpBtn()).toBeNull();
    // The scroll event of that move finds the view at the bottom: nothing to show.
    act(() => l.el.dispatchEvent(new Event("scroll")));
    expect(jumpBtn()).toBeNull();
    // Still following: the next message from someone else is followed, with no control.
    render({ conversation: "c1", ids: [...letters(40), "mine", "theirs"], own: ["mine"] });
    expect(l.top()).toBe(4200);
    expect(jumpBtn()).toBeNull();
  });

  it("own_send_from_within_three_panes_still_glides", () => {
    const l = open({ conversation: "c1", ids: letters(40) });
    // Exactly three panes from the new bottom (4100 px with the message that is about to land).
    l.readAt(4100 - PANE_PX - 3 * PANE_PX);
    render({ conversation: "c1", ids: [...letters(40), "mine"], own: ["mine"] });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 4100, behavior: "smooth" });
    expect(jumpBtn()).toBeNull();
  });

  it("an_out_of_order_arrival_from_another_member_is_counted", () => {
    const l = open({ conversation: "c1", ids: ["a", "b", "c", "d", "e", "f", "g", "h", "j", "k"] });
    l.readAt(200);
    expect(jumpBtn()!.dataset.unseen).toBe("0");
    l.scrollTo.mockClear();
    // "i" arrives late and is placed by its time, above the last two items.
    render({ conversation: "c1", ids: ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"] });
    expect(jumpBtn()!.textContent).toBe("1 new message");
    expect(l.top()).toBe(200);
    expect(l.scrollTo).not.toHaveBeenCalled();
    // One more out of order together with one at the end: both count.
    render({ conversation: "c1", ids: ["a", "b", "c", "d", "e", "f", "g", "h", "i", "i2", "j", "k", "l"] });
    expect(jumpBtn()!.textContent).toBe("3 new messages");
    // The member's own message that lands out of order is not an arrival to count.
    render({ conversation: "c1", ids: ["a", "b", "c", "d", "e", "f", "g", "h", "i", "i2", "mine", "j", "k", "l"], own: ["mine"] });
    expect(jumpBtn()!.textContent).toBe("3 new messages");
    // Older history added above is not an arrival either.
    render({ conversation: "c1", ids: ["x1", "x2", "a", "b", "c", "d", "e", "f", "g", "h", "i", "i2", "mine", "j", "k", "l"], own: ["mine"] });
    expect(jumpBtn()!.textContent).toBe("3 new messages");
    // Jumping clears the count.
    act(() => jumpBtn()!.click());
    expect(jumpBtn()).toBeNull();
  });

  it("pin_follows_again_before_the_message_lands", () => {
    const l = open();
    l.readAt(200);
    expect(jumpBtn()).not.toBeNull();
    act(() => (host.querySelector('[data-testid="pin"]') as HTMLButtonElement).click());
    expect(jumpBtn()).toBeNull();
    render({ conversation: "c1", ids: letters(11) });
    expect(l.top()).toBe(1100);
  });

  it("prepended_history_keeps_the_readers_place", () => {
    const l = open({ conversation: "c1", ids: letters(10, 50) });
    l.readAt(300);
    l.scrollTo.mockClear();
    // Five older items load above: the message that was at 300 px is now at 800 px.
    render({ conversation: "c1", ids: [...letters(5, 45), ...letters(10, 50)] });
    expect(l.top()).toBe(300 + 5 * ITEM_PX);
    expect(l.scrollTo).not.toHaveBeenCalled();
    // Older history is not news.
    expect(jumpBtn()!.textContent).toBe("Jump to latest");
  });

  it("prepended_history_leaves_a_pinned_view_at_the_bottom", () => {
    const l = open({ conversation: "c1", ids: letters(10, 50) });
    render({ conversation: "c1", ids: [...letters(5, 45), ...letters(10, 50)] });
    expect(l.top()).toBe(1500);
    expect(jumpBtn()).toBeNull();
  });

  it("another_conversation_opens_at_its_bottom_with_no_count", () => {
    const l = open();
    l.readAt(200);
    render({ conversation: "c1", ids: letters(12) });
    expect(jumpBtn()!.dataset.unseen).toBe("2");
    render({ conversation: "c2", ids: ["x1", "x2", "x3", "x4", "x5", "x6"] });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 600, behavior: "auto" });
    expect(jumpBtn()).toBeNull();
    // The same key with every item replaced (a restored thread) is a new conversation too.
    l.readAt(0);
    expect(jumpBtn()).not.toBeNull();
    render({ conversation: "c2", ids: ["y1", "y2", "y3", "y4", "y5", "y6", "y7"] });
    expect(l.top()).toBe(700);
    expect(jumpBtn()).toBeNull();
  });

  it("a_history_that_loads_into_an_empty_conversation_lands_at_the_bottom_instantly", () => {
    const l = open({ conversation: "c1", ids: [] });
    l.scrollTo.mockClear();
    render({ conversation: "c1", ids: letters(30) });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 3000, behavior: "auto" });
    expect(jumpBtn()).toBeNull();
  });
});

describe("useStickToBottom: reduced motion", () => {
  it("reduced_motion_scrolls_instantly", () => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(prefers-reduced-motion: reduce)" }));
    const l = open();
    render({ conversation: "c1", ids: letters(11) });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1100, behavior: "auto" });
    l.readAt(200);
    act(() => jumpBtn()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1100, behavior: "auto" });
    l.readAt(200);
    render({ conversation: "c1", ids: [...letters(11), "mine"], own: ["mine"] });
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1200, behavior: "auto" });
    for (const call of l.scrollTo.mock.calls) expect(call[0].behavior).toBe("auto");
  });
});

describe("useStickToBottom: late growth and a resized window", () => {
  const resized = () => act(() => observers.forEach((o) => o.targets.size > 0 && o.cb()));

  it("watches_the_pane_and_every_item", () => {
    const l = open();
    const targets = observers.flatMap((o) => [...o.targets]);
    expect(targets).toContain(l.el);
    for (const p of l.el.querySelectorAll("p")) expect(targets).toContain(p);
    render({ conversation: "c1", ids: letters(11) });
    const after = observers.flatMap((o) => [...o.targets]);
    expect(after).toContain(l.el.querySelectorAll("p")[10]);
  });

  it("a_late_image_or_code_block_repins_a_pinned_view", () => {
    const l = open();
    l.grow(320);
    resized();
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 1320, behavior: "auto" });
    expect(l.top()).toBe(1320);
    // An image that finishes loading (load does not bubble; the hook captures it).
    const img = document.createElement("img");
    l.el.querySelector("p")!.appendChild(img);
    l.grow(80);
    act(() => {
      img.dispatchEvent(new Event("load"));
    });
    expect(l.top()).toBe(1400);
  });

  it("a_window_resize_repins_a_pinned_view", () => {
    const l = open();
    l.grow(40);
    act(() => {
      window.dispatchEvent(new Event("resize"));
    });
    expect(l.top()).toBe(1040);
  });

  it("late_growth_and_a_resize_never_move_a_reader_who_scrolled_up", () => {
    const l = open();
    l.readAt(200);
    l.scrollTo.mockClear();
    l.grow(320);
    resized();
    act(() => {
      window.dispatchEvent(new Event("resize"));
      l.el.dispatchEvent(new Event("load"));
    });
    expect(l.top()).toBe(200);
    expect(l.scrollTo).not.toHaveBeenCalled();
  });

  it("the_store_follow_moves_only_a_pinned_view", () => {
    const l = open();
    l.grow(100);
    expect(followIfPinned(l.el)).toBe(true);
    expect(l.top()).toBe(1100);
    l.readAt(200);
    l.grow(100);
    expect(followIfPinned(l.el)).toBe(true);
    expect(l.top()).toBe(200);
    // An element no surface registered is the caller's to scroll.
    expect(followIfPinned(document.createElement("div"))).toBe(false);
    expect(followIfPinned(null)).toBe(false);
    // Unmounted: the registration is gone.
    act(() => root.render(<span />));
    expect(followIfPinned(l.el)).toBe(false);
  });
});

describe("JumpToLatest: reachable and named", () => {
  it("is_a_button_in_the_tab_order_outside_the_live_log", () => {
    const l = open();
    l.readAt(200);
    const b = jumpBtn()!;
    expect(b.tagName).toBe("BUTTON");
    expect(b.getAttribute("type")).toBe("button");
    expect(b.getAttribute("tabindex")).toBeNull();
    expect(b.disabled).toBe(false);
    // Appearing is not read out as conversation: it is not inside the polite log.
    expect(l.el.contains(b)).toBe(false);
    expect(l.el.getAttribute("aria-live")).toBe("polite");
    b.focus();
    expect(document.activeElement).toBe(b);
  });

  it("moves_keyboard_focus_to_the_composer_the_surface_names", () => {
    const p = { conversation: "c1", ids: letters(10), composer: true };
    const l = open(p);
    l.readAt(200);
    const b = jumpBtn()!;
    b.focus();
    act(() => b.click());
    expect(jumpBtn()).toBeNull();
    expect(document.activeElement).toBe(document.getElementById("composer"));
    // A jump that did not come from the control (a send) leaves focus where it is.
    expect(l.el.hasAttribute("tabindex")).toBe(false);
  });

  it("keeps_keyboard_focus_in_the_transcript_after_the_jump", () => {
    const l = open();
    l.readAt(200);
    const b = jumpBtn()!;
    b.focus();
    act(() => b.click());
    expect(jumpBtn()).toBeNull();
    expect(document.activeElement).toBe(l.el);
    expect(l.el.getAttribute("tabindex")).toBe("-1");
  });

  it("has_a_visible_focus_ring", () => {
    const l = open();
    l.readAt(200);
    // The control carries the shared button class, whose keyboard focus ring is a token.
    expect(jumpBtn()!.classList.contains("btn")).toBe(true);
    const tokens = readFileSync(join(__dirname, "..", "styles", "tokens.css"), "utf8");
    expect(tokens).toMatch(/\.btn:focus-visible \{[^}]*box-shadow: var\(--focus-ring\)/);
    const sheet = readFileSync(join(__dirname, "chatBubbles.css"), "utf8");
    const rule = sheet.match(/\.chat-jump-latest \{[^}]*\}/)?.[0] ?? "";
    expect(rule).not.toBe("");
    expect(rule).not.toMatch(/outline: none|box-shadow: none/);
  });

  it("copy_has_no_em_dash_and_counts_in_words", () => {
    expect(newMessagesLabel(1)).toBe("1 new message");
    expect(newMessagesLabel(4)).toBe("4 new messages");
    expect(newMessagesLabel(99)).toBe("99 new messages");
    expect(newMessagesLabel(250)).toBe("99+ new messages");
    const l = open();
    l.readAt(200);
    render({ conversation: "c1", ids: letters(12) });
    const b = jumpBtn()!;
    expect((b.textContent ?? "") + (b.getAttribute("aria-label") ?? "")).not.toMatch(/[–—]/);
  });
});

describe("useStickToBottom: the first message in view keeps its place", () => {
  /** Give every item a real box: ITEM_PX tall, stacked from the top of the scrolled content, with
   *  `above` extra px of content over the first item (a card that grew). */
  function boxes(l: ReturnType<typeof layout>) {
    let above = 0;
    const rect = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this === l.el) return rect(0, PANE_PX);
      if (this.parentElement !== l.el) return rect(0, 0);
      const i = Array.prototype.indexOf.call(l.el.children, this);
      return rect(above + i * ITEM_PX - l.top(), ITEM_PX);
    });
    return {
      growAbove: (px: number) => {
        above += px;
        l.grow(px);
      },
    };
  }

  it("an_out_of_order_message_above_does_not_move_the_reader", () => {
    const l = open({ conversation: "c1", ids: ["a", "c", "d", "e", "f", "g", "h", "i", "j", "k"] });
    boxes(l);
    // Reading with "e" (the fourth item, at 300 px) 50 px above the top of the pane.
    l.readAt(350);
    l.scrollTo.mockClear();
    // "b" arrives late and is placed by its time, above the reader.
    render({ conversation: "c1", ids: ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"] });
    expect(l.top()).toBe(450);
    expect(l.scrollTo).not.toHaveBeenCalled();
    // The oldest items are pruned from the window: the reader's item is still where it was.
    render({ conversation: "c1", ids: ["c", "d", "e", "f", "g", "h", "i", "j", "k"] });
    expect(l.top()).toBe(250);
  });

  it("growth_above_a_reader_is_corrected_on_resize", () => {
    const l = open();
    const b = boxes(l);
    l.readAt(350);
    l.scrollTo.mockClear();
    // A card above the reader finishes loading 120 px taller.
    b.growAbove(120);
    act(() => observers.forEach((o) => o.targets.size > 0 && o.cb()));
    expect(l.top()).toBe(470);
    expect(l.scrollTo).not.toHaveBeenCalled();
    // Growth below them (a message arriving) moves nothing.
    render({ conversation: "c1", ids: letters(11) });
    expect(l.top()).toBe(470);
  });

  it("the_members_own_scroll_since_the_last_event_is_never_undone", () => {
    const l = open();
    boxes(l);
    l.readAt(350);
    // They scroll on, and a streamed chunk re-renders before that scroll's event is handled.
    l.el.scrollTop = 250;
    render({ conversation: "c1", ids: letters(10) });
    expect(l.top()).toBe(250);
    // The anchor was read again at the new place: later growth above is still corrected from it.
    render({ conversation: "c1", ids: ["x1", ...letters(10)] });
    expect(l.top()).toBe(350);
  });

  it("a_control_marked_to_skip_is_never_the_anchor", () => {
    const l = open();
    boxes(l);
    l.el.firstElementChild!.setAttribute("data-chat-anchor-skip", "");
    // At the very top the first child is in view, but it is a control: the anchor is the next item.
    l.readAt(0);
    render({ conversation: "c1", ids: ["x1", "x2", ...letters(10)] });
    // Two items were added above. Anchored on the control itself the view would not have been
    // corrected; anchored on the item under it, the reader is moved down by their 200 px.
    expect(l.top()).toBe(200);
  });
});

describe("arrivedBelow and addedAbove", () => {
  it("name_what_arrived_at_each_end", () => {
    expect(arrivedBelow(["a", "b"], ["a", "b", "c", "d"])).toEqual(["c", "d"]);
    expect(arrivedBelow(["a", "b"], ["a", "b"])).toEqual([]);
    expect(arrivedBelow([], ["a"])).toEqual(["a"]);
    // The oldest item left the window while one arrived.
    expect(arrivedBelow(["a", "b", "c"], ["b", "c", "d"])).toEqual(["d"]);
    expect(addedAbove(["c", "d"], ["a", "b", "c", "d"])).toBe(2);
    expect(addedAbove(["c", "d"], ["c", "d", "e"])).toBe(0);
    // An item placed in the middle is neither.
    expect(arrivedBelow(["a", "c"], ["a", "b", "c"])).toEqual([]);
    expect(addedAbove(["a", "c"], ["a", "b", "c"])).toBe(0);
  });

  it("arrivedSince_names_every_arrival_but_not_older_history", () => {
    // At the end, as arrivedBelow.
    expect(arrivedSince(["a", "b"], ["a", "b", "c", "d"])).toEqual(["c", "d"]);
    expect(arrivedSince(["a", "b"], ["a", "b"])).toEqual([]);
    expect(arrivedSince([], ["a", "b"])).toEqual(["a", "b"]);
    // Out of order: placed above the last item.
    expect(arrivedSince(["a", "c"], ["a", "b", "c"])).toEqual(["b"]);
    expect(arrivedSince(["a", "c"], ["a", "b", "c", "d"])).toEqual(["b", "d"]);
    // Older history added above is not an arrival, with or without one below.
    expect(arrivedSince(["c", "d"], ["a", "b", "c", "d"])).toEqual([]);
    expect(arrivedSince(["c", "d"], ["a", "b", "c", "d", "e"])).toEqual(["e"]);
    // The oldest item left the window while one arrived.
    expect(arrivedSince(["a", "b", "c"], ["b", "c", "d"])).toEqual(["d"]);
    // Nothing of the old list is left: another conversation, not arrivals.
    expect(arrivedSince(["a", "b"], ["x", "y"])).toEqual([]);
    expect(arrivedSince(["a"], [])).toEqual([]);
  });
});
