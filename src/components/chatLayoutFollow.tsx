// =====================================================================
// citrate-core — chat follow (0.6.2): one behaviour for every chat surface.
//
// Newest at the bottom, composer under it. `useStickToBottom` keeps a transcript pinned to its
// newest message while the member is within STICK_THRESHOLD_PX of the bottom, and never moves a
// member who scrolled up to read: they get `JumpToLatest` (with a count of what arrived) instead.
//
//   pinned            a new message, a streamed chunk, a late image or code block, or a resized
//                     window leaves the view at the bottom
//   scrolled up       the view stays where it is (the first message in view is kept at the same
//                     place across arrivals, older history, late growth and pruning); arrivals
//                     from others are counted, in or out of order
//   own message       always returns to the bottom (instant from more than three panes away)
//   reduced motion    every scroll is instant (prefers-reduced-motion: reduce)
//
// Spec: the 0.6.2 design review, section 5 (chat scroll behaviour).
//
// Used by Groups › Chat (group and direct conversations and their reply folds), the Hermes and
// ACP agent chat (AgentChat) and the Journal's capture and chat rail.
//
// Data source (Rule 7): none of its own. It reads the scroll element's geometry and the ordered
// ids the surface already renders.
// =====================================================================
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { prefersReducedMotion, registerFollower, scrollToEdge, shouldFollow, STICK_THRESHOLD_PX } from "./chatLayout";
import "./chatBubbles.css";

/** How long a smooth scroll this hook started may run before its scroll events count as the member's. */
export const SMOOTH_SETTLE_MS = 1000;

/** A new message under a pinned reader glides only this many pane heights; further is instant. */
export const FOLLOW_SMOOTH_PANES = 1;
/** "Jump to latest" glides only this many pane heights; further is instant. */
export const JUMP_SMOOTH_PANES = 3;
/** The count on the control stops here ("99+"). */
export const UNSEEN_CAP = 99;

/** Keys that mean the member is moving through the transcript themselves. */
const READING_KEYS = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "]);

export interface StickToBottomOptions {
  /** Which conversation is on screen. A change opens the new one at its newest message. */
  conversation: string | null;
  /** The ids of the items on screen, oldest first. Each id names one item for as long as it shows. */
  ids: readonly string[];
  /** True for an item this member sent: their own message always returns to the bottom. */
  isOwn?: (id: string) => boolean;
  /** Where keyboard focus goes after "Jump to latest" (the control unmounts): the composer.
   *  Without one, or when it returns null, focus goes to the transcript itself. */
  focusAfterJump?: () => HTMLElement | null;
}

export interface StickToBottom {
  /** Give this to the scrolling element (`ref={stick.ref}`). Stable across renders. */
  ref: (el: HTMLElement | null) => void;
  /** The view is following the newest message. */
  pinned: boolean;
  /** Messages from others that arrived below while the member was reading older ones. */
  unseen: number;
  /** Go to the newest message (smooth, or instant under reduced motion) and follow again. */
  jump: () => void;
  /** Follow again without scrolling yet: the next change lands at the bottom (a send in flight). */
  pin: () => void;
}

interface Seen {
  conversation: string | null;
  ids: readonly string[];
  key: string;
  height: number;
}

/** The first item in view while the member reads, and how far its top is below the pane's top. */
interface Anchor {
  node: Element;
  offset: number;
  /** The pane's scrollTop when this was read: a different value later means the member moved. */
  top: number;
}

/** The first child of `el` whose bottom edge is below the pane's top edge (children are in
 *  vertical order, so a binary search finds it). Null where there is no layout to read. */
function firstInView(el: HTMLElement): Anchor | null {
  const kids = el.children;
  const top = el.getBoundingClientRect().top;
  let lo = 0;
  let hi = kids.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (kids[mid].getBoundingClientRect().bottom > top) {
      found = mid;
      hi = mid - 1;
    } else lo = mid + 1;
  }
  // A control at the top of the list (a "load older" button) is not what the member is reading.
  while (found >= 0 && found < kids.length && kids[found].hasAttribute("data-chat-anchor-skip")) found++;
  if (found < 0 || found >= kids.length) return null;
  const r = kids[found].getBoundingClientRect();
  return r.height > 0 ? { node: kids[found], offset: r.top - top, top: el.scrollTop } : null;
}

/** The trailing ids of `now` that `before` did not have (what arrived at the bottom). */
export function arrivedBelow(before: readonly string[], now: readonly string[]): string[] {
  const had = new Set(before);
  let i = now.length;
  while (i > 0 && !had.has(now[i - 1])) i--;
  return now.slice(i);
}

/**
 * The ids of `now` that `before` did not have, leaving out the leading block (older history added
 * above): what arrived since, wherever its time placed it. A message that lands out of order
 * (above the last item) is in here; `arrivedBelow` names only the ones at the very end.
 */
export function arrivedSince(before: readonly string[], now: readonly string[]): string[] {
  const had = new Set(before);
  let i = 0;
  while (i < now.length && !had.has(now[i])) i++;
  // Nothing of the old list is left: there is no "since" to speak of (the caller opens afresh).
  if (i === now.length && before.length > 0) return [];
  const out: string[] = [];
  for (let k = before.length === 0 ? 0 : i; k < now.length; k++) if (!had.has(now[k])) out.push(now[k]);
  return out;
}

/** How many leading ids of `now` `before` did not have (older history added above). */
export function addedAbove(before: readonly string[], now: readonly string[]): number {
  const had = new Set(before);
  let i = 0;
  while (i < now.length && !had.has(now[i])) i++;
  return i;
}

export function useStickToBottom(o: StickToBottomOptions): StickToBottom {
  const [el, setEl] = useState<HTMLElement | null>(null);
  const [pinned, setPinned] = useState(true);
  const [unseen, setUnseen] = useState(0);
  // The truth for the handlers; `pinned` mirrors it for rendering.
  const pin = useRef(true);
  const settleUntil = useRef(0);
  const lastTop = useRef(0);
  const seen = useRef<Seen | null>(null);
  const observer = useRef<ResizeObserver | null>(null);
  const watched = useRef<Element[]>([]);
  const anchor = useRef<Anchor | null>(null);
  const isOwn = useRef(o.isOwn);
  isOwn.current = o.isOwn;
  const focusAfterJump = useRef(o.focusAfterJump);
  focusAfterJump.current = o.focusAfterJump;

  const setPin = useCallback((v: boolean) => {
    pin.current = v;
    setPinned(v);
    if (v) {
      setUnseen(0);
      anchor.current = null;
    }
  }, []);

  /** While the member reads: put the first item they had in view back where it was. True when
   *  the place was checked against that item (moved or not), false when there is none to read. */
  const keepPlace = useCallback((node: HTMLElement): boolean => {
    const a = anchor.current;
    if (!a || !a.node.isConnected) return false;
    // The member scrolled since the anchor was read (its scroll event has not been handled yet):
    // that movement is theirs, so there is nothing to put back. Read the anchor again instead.
    if (node.scrollTop !== a.top) {
      anchor.current = firstInView(node);
      return true;
    }
    const r = a.node.getBoundingClientRect();
    if (r.height <= 0) return false;
    const moved = r.top - node.getBoundingClientRect().top - a.offset;
    if (Math.abs(moved) >= 1) {
      node.scrollTop += moved;
      a.top = node.scrollTop;
    }
    return true;
  }, []);

  /** Instant: used wherever content grew under a pinned reader (a smooth scroll restarted on every
   *  streamed chunk would never arrive). */
  const settle = useCallback((node: HTMLElement) => {
    scrollToEdge(node, "bottom", { reduced: true });
    if (seen.current) seen.current.height = node.scrollHeight;
  }, []);

  /** Smooth to the bottom, or instant under reduced motion or past `panes` pane heights away. */
  const glide = useCallback((node: HTMLElement, panes: number) => {
    const away = node.scrollHeight - node.scrollTop - node.clientHeight;
    const reduced = prefersReducedMotion() || away > panes * node.clientHeight;
    lastTop.current = node.scrollTop;
    scrollToEdge(node, "bottom", { reduced });
    // A smooth scroll returns at once and moves over the next frames: until it arrives, its own
    // scroll events (still far from the bottom) must not read as the member scrolling away. One
    // that already arrived (instant, or no smooth scrolling here) needs no such window.
    const arrived = node.scrollHeight - node.scrollTop - node.clientHeight < 1;
    settleUntil.current = reduced || arrived ? 0 : Date.now() + SMOOTH_SETTLE_MS;
  }, []);

  // The member's own scrolling decides whether the view is pinned; late growth (an image, a code
  // block, a resized window) re-pins a pinned view.
  useLayoutEffect(() => {
    if (!el) return;
    // The reader's place is kept here; the engine's own scroll anchoring would correct it twice.
    el.style.overflowAnchor = "none";
    const onScroll = () => {
      // This hook's smooth scroll only ever moves down: a step back up is the member's.
      if (el.scrollTop < lastTop.current - 1) settleUntil.current = 0;
      lastTop.current = el.scrollTop;
      const at = Date.now() < settleUntil.current || shouldFollow(el, STICK_THRESHOLD_PX);
      if (at !== pin.current) setPin(at);
      else if (at) setUnseen(0);
      // Reading: remember the first item in view, so later changes can keep it in place.
      if (!at) anchor.current = firstInView(el);
    };
    // A wheel, a touch, a press or a reading key ends this hook's smooth scroll: the member is
    // reading again.
    const reading = () => {
      settleUntil.current = 0;
    };
    const onKey = (e: KeyboardEvent) => {
      if (READING_KEYS.has(e.key)) reading();
    };
    const follow = () => {
      if (!pin.current) {
        keepPlace(el);
        if (seen.current) seen.current.height = el.scrollHeight;
        return;
      }
      // A smooth scroll of this hook's is on its way down: leave it unless the bottom moved.
      if (Date.now() < settleUntil.current && seen.current && el.scrollHeight === seen.current.height) return;
      settle(el);
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    el.addEventListener("wheel", reading, { passive: true });
    el.addEventListener("touchstart", reading, { passive: true });
    // A press on the scrollbar is a pointer press on the element itself.
    el.addEventListener("pointerdown", reading, { passive: true });
    el.addEventListener("keydown", onKey);
    // `load` does not bubble: capture it, so an image that finishes loading re-pins.
    el.addEventListener("load", follow, true);
    window.addEventListener("resize", follow);
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(follow) : null;
    observer.current = ro;
    watched.current = [];
    ro?.observe(el);
    const unregister = registerFollower(el, follow);
    return () => {
      el.removeEventListener("scroll", onScroll);
      el.removeEventListener("wheel", reading);
      el.removeEventListener("touchstart", reading);
      el.removeEventListener("pointerdown", reading);
      el.removeEventListener("keydown", onKey);
      el.removeEventListener("load", follow, true);
      window.removeEventListener("resize", follow);
      ro?.disconnect();
      observer.current = null;
      watched.current = [];
      unregister();
    };
  }, [el, setPin, settle, keepPlace]);

  // Every commit: what changed in the transcript since the last one decides what the view does.
  useLayoutEffect(() => {
    if (!el) return;
    const key = o.ids.join("\u0000");
    const was = seen.current;
    const now: Seen = { conversation: o.conversation, ids: o.ids, key, height: el.scrollHeight };
    seen.current = now;

    // Watch each item's size, so content that grows after it was drawn re-pins a pinned view.
    const ro = observer.current;
    if (ro) {
      const kids = Array.from(el.children);
      const same = kids.length === watched.current.length && kids.every((k, i) => k === watched.current[i]);
      if (!same) {
        for (const k of watched.current) ro.unobserve(k);
        for (const k of kids) ro.observe(k);
        watched.current = kids;
      }
    }

    // A conversation was opened: start at its newest message.
    const open = () => {
      settleUntil.current = 0;
      setPin(true);
      settle(el);
    };
    if (!was || was.conversation !== o.conversation) return open();
    if (was.key === key) {
      // The same items, taller or shorter (a streamed chunk, an opened fold, a status row).
      if (pin.current) {
        if (now.height !== was.height) settle(el);
      } else if (keepPlace(el)) now.height = el.scrollHeight;
      return;
    }
    const fresh = arrivedBelow(was.ids, o.ids);
    // Every item is new and none of the old ones is left: another conversation took its place.
    if (was.ids.length > 0 && fresh.length === o.ids.length && o.ids.length > 0) return open();
    const own = isOwn.current;
    if (own && fresh.some((id) => own(id))) {
      setPin(true);
      // From further than a jump glides, the member's own message lands at once: a long smooth
      // scroll would outlast the window in which its scroll events count as this hook's, and
      // the control would show for a moment on the way down.
      glide(el, JUMP_SMOOTH_PANES);
      return;
    }
    if (pin.current) {
      // A first message or a loaded history is not an arrival to glide to.
      if (was.ids.length === 0 || fresh.length === 0) settle(el);
      else glide(el, FOLLOW_SMOOTH_PANES);
      return;
    }
    // Reading older messages: nothing moves under the reader. Arrivals from others are counted,
    // the ones that land out of order (not at the very end) too; older history added above is
    // not an arrival. The first item they had in view is put back where it was (older history
    // above, an out-of-order message, a pruned window); where that item cannot be read, older
    // history added above pushes the scroll position down by its own height.
    const arrived = arrivedSince(was.ids, o.ids).filter((id) => !own || !own(id)).length;
    if (arrived > 0) setUnseen((u) => u + arrived);
    if (keepPlace(el)) now.height = el.scrollHeight;
    else if (fresh.length === 0 && addedAbove(was.ids, o.ids) > 0 && now.height !== was.height) {
      el.scrollTop += now.height - was.height;
    }
  });

  const jump = useCallback(() => {
    if (!el) return;
    setPin(true);
    glide(el, JUMP_SMOOTH_PANES);
    // The control unmounts once pinned: focus must not fall to the page. It goes to the composer
    // the surface names, else to the transcript.
    const active = typeof document !== "undefined" ? document.activeElement : null;
    if (active instanceof HTMLElement && active.closest(".chat-jump-anchor")) {
      const to = focusAfterJump.current?.() ?? null;
      if (to && !(to as HTMLElement & { disabled?: boolean }).disabled) to.focus({ preventScroll: true });
      else {
        if (!el.hasAttribute("tabindex")) el.tabIndex = -1;
        el.focus({ preventScroll: true });
      }
    }
  }, [el, setPin, glide]);

  const repin = useCallback(() => setPin(true), [setPin]);

  return { ref: setEl, pinned, unseen, jump, pin: repin };
}

export interface JumpToLatestProps {
  /** Show the control (the member is not at the newest message). */
  show: boolean;
  /** Messages that arrived while they were reading older ones. */
  unseen: number;
  onJump: () => void;
  testId?: string;
}

/** The words for `n` waiting messages ("99+" past the cap). */
export const newMessagesLabel = (n: number): string => `${n > UNSEEN_CAP ? UNSEEN_CAP + "+" : n} new ${n === 1 ? "message" : "messages"}`;

/**
 * The floating "Jump to latest" control. Render it as the next sibling after the scrolling
 * transcript (outside any live region, so appearing is not read out as conversation), before the
 * composer, so it is the next tab stop after the messages. It is a real button with the shared
 * `.btn` focus ring. With messages waiting it shows their count and takes the accent.
 */
export function JumpToLatest({ show, unseen, onJump, testId = "chat-jump-latest" }: JumpToLatestProps) {
  if (!show) return null;
  const waiting = unseen > 0;
  return (
    <div className="chat-jump-anchor">
      <button
        type="button"
        className={"btn btn-sm chat-jump-latest cc-fade-up" + (waiting ? " chat-jump-unseen" : "")}
        data-testid={testId}
        data-unseen={unseen}
        aria-label={waiting ? `Jump to latest, ${newMessagesLabel(unseen)}` : "Jump to latest message"}
        onClick={onJump}
      >
        <svg width="12" height="12" viewBox="0 0 16 16" aria-hidden="true" focusable="false">
          <path d="M8 2.5v10M3.5 8.5 8 13l4.5-4.5" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
        <span>{waiting ? newMessagesLabel(unseen) : "Jump to latest"}</span>
      </button>
    </div>
  );
}
