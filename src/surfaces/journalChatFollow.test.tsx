// 0.6.2: the Journal's "Capture & chat" rail follows like every chat (the shared hook,
// components/chatLayoutFollow.tsx): newest at the bottom, pinned near the bottom, never moved while
// the member reads back, "Jump to latest" with a count, and the store's scroll after each streamed
// token moves it only while pinned (it used to force the rail to the bottom every time).
//
// Data source (Rule 7): the store's chatMsgs, the same transcript the agent chat shows.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Journal } from "./Journal";
import { freshState, type AppState, type ChatMsg } from "../shell/state";
import type { Store } from "../shell/store";
import { scrollChat } from "../shell/actions/l1/turn";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let host: HTMLDivElement | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = null;
  host = null;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const m = (id: string, who: string, text: string): ChatMsg => ({ id, who, text, chips: [], streaming: false });
const first = [m("a1", "You", "one"), m("a2", "Hermes", "two"), m("a3", "You", "three"), m("a4", "Hermes", "four")];

function mount() {
  const store = { chatScrollEl: null, jChatScrollEl: null, jChatInputEl: null } as unknown as Store;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  // One state for the whole test: a fresh one carries a new thread id, which is a new conversation.
  const base = freshState("p1");
  const show = (chatMsgs: ChatMsg[]) => {
    const s: AppState = { ...base, route: "journal", chatMsgs };
    act(() => root!.render(<Journal store={store} s={s} />));
  };
  show(first);
  const el = host.querySelector('[data-testid="journal-chat-messages"]') as HTMLElement;
  let top = 0;
  let height = 900;
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => height });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => 300 });
  Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
  const readAt = (px: number) =>
    act(() => {
      top = px;
      el.dispatchEvent(new Event("scroll"));
    });
  show(first);
  return { store, el, show, readAt, top: () => top, grow: (px: number) => { height += px; } };
}
const jump = () => host!.querySelector('[data-testid="journal-jump-latest"]') as HTMLButtonElement | null;

describe("Journal capture and chat rail: follow", () => {
  it("is_a_named_polite_log_with_the_newest_message_last_and_the_composer_under_it", () => {
    const j = mount();
    expect(j.el.getAttribute("role")).toBe("log");
    expect(j.el.getAttribute("aria-live")).toBe("polite");
    expect(j.el.getAttribute("aria-label")).toBe("Capture and chat");
    expect(j.el.textContent).toMatch(/one[\s\S]*two[\s\S]*three[\s\S]*four/);
    const input = host!.querySelector("input[placeholder], textarea[placeholder]") as HTMLElement;
    expect(j.store.jChatScrollEl).toBe(j.el);
    expect(j.store.jChatInputEl).not.toBeNull();
    expect(j.el.compareDocumentPosition(j.store.jChatInputEl as unknown as Node) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(input).not.toBeNull();
    // Opened at the bottom, with no jump control.
    expect(j.top()).toBe(900);
    expect(jump()).toBeNull();
  });

  it("the_log_is_busy_while_a_reply_streams_so_it_is_read_once_when_it_ends", () => {
    const j = mount();
    // Nothing streams: the log is not busy, so a finished message is announced as it arrives.
    expect(j.el.getAttribute("aria-busy")).toBe("false");
    const streamed = (text: string, streaming: boolean): ChatMsg => ({ ...m("a5", "Hermes", text), streaming });
    // A reply streams in three pieces: busy for every one of them, so no piece is read out.
    for (const piece of ["Here", "Here is the", "Here is the answer"]) {
      j.show([...first, streamed(piece, true)]);
      expect(j.el.getAttribute("aria-busy")).toBe("true");
      expect(j.el.getAttribute("aria-live")).toBe("polite");
    }
    // The stream ends: busy goes, and the whole reply is in the log to be read once.
    j.show([...first, streamed("Here is the answer.", false)]);
    expect(j.el.getAttribute("aria-busy")).toBe("false");
    expect(j.el.textContent).toContain("Here is the answer.");
    // Only what the rail shows counts: a streaming message scrolled out of its last six does not.
    const later = Array.from({ length: 6 }, (_, i) => m("b" + i, "You", "later " + i));
    j.show([streamed("old", true), ...later]);
    expect(j.el.textContent).not.toContain("old");
    expect(j.el.getAttribute("aria-busy")).toBe("false");
  });

  it("follows_at_the_bottom_and_never_moves_a_member_who_scrolled_up", () => {
    const j = mount();
    j.grow(100);
    j.show([...first, m("a5", "Hermes", "five")]);
    expect(j.top()).toBe(1000);
    expect(jump()).toBeNull();
    // Reading back: 400 px from the bottom.
    j.readAt(300);
    j.grow(100);
    j.show([...first, m("a5", "Hermes", "five"), m("a6", "Hermes", "six")]);
    expect(j.top()).toBe(300);
    expect(jump()!.textContent).toBe("1 new message");
    expect(j.el.contains(jump())).toBe(false);
    // Their own message returns to the bottom.
    j.grow(100);
    j.show([...first, m("a5", "Hermes", "five"), m("a6", "Hermes", "six"), m("a7", "You", "seven")]);
    expect(j.top()).toBe(1200);
    expect(jump()).toBeNull();
  });

  it("the_stores_scroll_after_a_token_moves_the_rail_only_while_pinned", () => {
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      cb(0);
      return 0;
    });
    const j = mount();
    j.readAt(100);
    j.grow(200);
    scrollChat(j.store);
    expect(j.top()).toBe(100);
    j.readAt(1100 - 300);
    j.grow(50);
    scrollChat(j.store);
    expect(j.top()).toBe(1150);
  });

  it("jump_returns_to_the_bottom_and_focuses_the_rail_input", () => {
    const j = mount();
    j.readAt(100);
    const b = jump()!;
    expect(b.textContent).toBe("Jump to latest");
    b.focus();
    act(() => b.click());
    expect(j.top()).toBe(900);
    expect(jump()).toBeNull();
    expect(document.activeElement).toBe(j.store.jChatInputEl);
  });
});
