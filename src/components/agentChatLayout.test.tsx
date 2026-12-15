// v0.5.0-rc.5 FIX 4 — the Hermes chat fits the window; the composer is never off-screen.
//
// Before: on the Dashboard the chat was a grid item stretched to the height of the right rail
// (widgets + daemons + transactions + tutorials), so the composer sat below the fold; on the
// Agent surface it was a fixed 460 px box. Now the chat pane sizes itself to the space between
// its top edge (with the page scrolled to the top) and the bottom of the visible scroll area,
// grows with the window, and only the message list scrolls. The page scroll carries the rest.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { AgentChat } from "./AgentChat";
import { fitChatHeight, CHAT_MIN_HEIGHT, CHAT_BOTTOM_GAP, shouldFollow } from "./chatLayout";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe("fitChatHeight (pure)", () => {
  it("fills from the chat's top (at scroll 0) to the bottom of the visible area, minus the page gap", () => {
    expect(fitChatHeight({ viewportBottom: 600, chatTop: 150, scrollTop: 0 })).toBe(600 - 150 - CHAT_BOTTOM_GAP);
  });
  it("is stable while the page scrolls (uses the top at scroll 0)", () => {
    expect(fitChatHeight({ viewportBottom: 600, chatTop: 50, scrollTop: 100 })).toBe(600 - 150 - CHAT_BOTTOM_GAP);
  });
  it("grows with the window", () => {
    const small = fitChatHeight({ viewportBottom: 600, chatTop: 150, scrollTop: 0 });
    const big = fitChatHeight({ viewportBottom: 1000, chatTop: 150, scrollTop: 0 });
    expect(big - small).toBe(400);
  });
  it("never collapses below a usable minimum", () => {
    expect(fitChatHeight({ viewportBottom: 300, chatTop: 250, scrollTop: 0 })).toBe(CHAT_MIN_HEIGHT);
    expect(fitChatHeight({ viewportBottom: NaN, chatTop: 0, scrollTop: 0 })).toBe(CHAT_MIN_HEIGHT);
  });
});

describe("shouldFollow (auto-scroll)", () => {
  it("follows when at (or near) the bottom, not when the member scrolled up", () => {
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 600, clientHeight: 400 })).toBe(true);
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 570, clientHeight: 400 })).toBe(true);
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 200, clientHeight: 400 })).toBe(false);
  });
});

function msgs(n: number): ChatMsg[] {
  return Array.from({ length: n }, (_, i) => ({ id: "m" + i, who: i % 2 ? "Hermes" : "You", text: "message " + i }) as ChatMsg);
}

describe("AgentChat in a 600 px window", () => {
  let host: HTMLDivElement;
  let root: Root;
  let innerHeight: number;

  beforeEach(() => {
    innerHeight = window.innerHeight;
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 600 });
    host = document.createElement("div");
    host.style.overflow = "auto";
    document.body.appendChild(host);
    // jsdom has no layout: the scroll area spans the window and the chat starts 150 px down.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this === host) return { top: 0, bottom: 600, left: 0, right: 800, width: 800, height: 600, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
      return { top: 150, bottom: 150, left: 0, right: 800, width: 800, height: 0, x: 0, y: 150, toJSON: () => ({}) } as DOMRect;
    });
    store.setState({ ...freshState("p1"), chatMsgs: msgs(60), chatStatus: "ready" });
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    vi.restoreAllMocks();
    Object.defineProperty(window, "innerHeight", { configurable: true, value: innerHeight });
  });

  it("sizes the pane to the visible space, so the composer's bottom is inside the window", () => {
    act(() => root.render(<AgentChat store={store} s={store.state} />));
    const pane = host.querySelector('[data-testid="agent-chat"]') as HTMLElement;
    expect(pane).toBeTruthy();
    const h = parseFloat(pane.style.height);
    expect(h).toBe(600 - 150 - CHAT_BOTTOM_GAP);
    expect(150 + h).toBeLessThanOrEqual(600);
    // The composer is a direct, non-shrinking child at the bottom of the pane.
    const composer = host.querySelector('[data-testid="chat-composer"]') as HTMLElement;
    expect(composer.parentElement).toBe(pane);
    expect(pane.lastElementChild).toBe(composer);
    expect(composer.style.flexShrink).toBe("0");
    // 0.5.4: the composer's field is a growing text area (agentChatComposer.test.tsx).
    expect(composer.querySelector("textarea")).toBeTruthy();
  });

  it("only the message list scrolls (flex: 1, min-height: 0, overflow: auto); the pane clips", () => {
    act(() => root.render(<AgentChat store={store} s={store.state} />));
    const pane = host.querySelector('[data-testid="agent-chat"]') as HTMLElement;
    const list = host.querySelector('[data-testid="chat-messages"]') as HTMLElement;
    expect(pane.style.display).toBe("flex");
    expect(pane.style.flexDirection).toBe("column");
    expect(pane.style.overflow).toBe("hidden");
    expect(list.style.flex).toMatch(/^1/);
    expect(list.style.minHeight).toMatch(/^0(px)?$/);
    expect(list.style.overflow).toBe("auto");
  });

  it("re-fits when the window grows", () => {
    act(() => root.render(<AgentChat store={store} s={store.state} />));
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this === host) return { top: 0, bottom: 900, left: 0, right: 800, width: 800, height: 900, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
      return { top: 150, bottom: 150, left: 0, right: 800, width: 800, height: 0, x: 0, y: 150, toJSON: () => ({}) } as DOMRect;
    });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 900 });
    act(() => {
      window.dispatchEvent(new Event("resize"));
    });
    const pane = host.querySelector('[data-testid="agent-chat"]') as HTMLElement;
    expect(parseFloat(pane.style.height)).toBe(900 - 150 - CHAT_BOTTOM_GAP);
  });

  it("the extra panels (model picker, plan card) scroll inside a bounded area, never push the composer out", () => {
    const html = renderToStaticMarkup(<AgentChat store={store} s={store.state} />);
    // Every non-list block between header and composer is bounded.
    expect(html).toMatch(/data-testid="chat-extras"[^>]*style="[^"]*max-height:\s*45%[^"]*overflow:\s*auto/);
  });
});

describe("the Dashboard and Agent surfaces do not stretch or box the chat", () => {
  it("Dashboard grid aligns items to the start (the right rail scrolls with the page)", () => {
    const src = readFileSync(join(__dirname, "../surfaces/Dashboard.tsx"), "utf8");
    // 0.5.4: the right column may be collapsed to a strip; open, it is still 316 px.
    expect(src).toMatch(/gridTemplateColumns: railCollapsed \? [^}]*"minmax\(0,1fr\) 316px"[^}]*alignItems: "start"/);
  });
  it("the Agent surface no longer pins the chat in a fixed 460 px box", () => {
    const src = readFileSync(join(__dirname, "../surfaces/Agent.tsx"), "utf8");
    expect(src).not.toMatch(/height: 460/);
  });
});

describe("pop-out windows scroll their own content", () => {
  it("the pop-out root may scroll (the main window root stays clipped)", () => {
    const css = readFileSync(join(__dirname, "../styles/index.css"), "utf8");
    const main = readFileSync(join(__dirname, "../main.tsx"), "utf8");
    expect(css).toMatch(/#root\.popout-root\s*\{[^}]*overflow:\s*auto/);
    expect(main).toMatch(/classList\.add\("popout-root"\)/);
  });
});

// rc.5 FIX 5: a toolchain refusal in the chat offers a way to the toolchain step.
describe("AgentChat toolchain action", () => {
  it("shows 'Open toolchain settings' only on a toolchain refusal", () => {
    const base = { who: "Workflow", text: "", chips: [], streaming: false } as const;
    store.setState({
      ...freshState("p1"),
      chatStatus: "ready",
      chatMsgs: [
        { ...base, id: "a", error: "This workflow needs the contract toolchain.", toolchainHelp: true },
        { ...base, id: "b", error: "the session refused the workflow" },
      ],
    });
    const html = renderToStaticMarkup(<AgentChat store={store} s={store.state} />);
    expect(html.match(/data-testid="open-toolchain-settings"/g)?.length).toBe(1);
    expect(html).toContain("Open toolchain settings");
  });
});

// L4-WP14 (AR-E6.1): reading back while Hermes streams. The view stays put and "Jump to latest"
// appears; pressing it scrolls smoothly to the bottom (instantly under reduced motion) and follow
// resumes; sending always returns to the latest.
describe("L4-WP14: Jump to latest", () => {
  let host: HTMLDivElement;
  let root: Root;
  beforeEach(() => {
    host = document.createElement("div");
    document.body.appendChild(host);
    store.setState({ ...freshState("p1"), chatMsgs: msgs(20), chatStatus: "ready" });
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const render = () => act(() => root.render(<AgentChat store={store} s={store.state} />));
  const jumpBtn = () => host.querySelector('[data-testid="chat-jump-latest"]') as HTMLButtonElement | null;
  /** jsdom has no layout: a 2000 px transcript in a 400 px pane, with a settable scrollTop. */
  function layout() {
    const el = host.querySelector('[data-testid="chat-messages"]') as HTMLElement;
    let top = 1600;
    let height = 2000;
    Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => height });
    Object.defineProperty(el, "clientHeight", { configurable: true, get: () => 400 });
    Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
    const scrollTo = vi.fn((o: ScrollToOptions) => {
      top = o.top ?? top;
    });
    (el as unknown as { scrollTo: typeof scrollTo }).scrollTo = scrollTo;
    const scrollAt = (px: number) => act(() => {
      top = px;
      el.dispatchEvent(new Event("scroll"));
    });
    return { el, scrollTo, scrollAt, top: () => top, grow: (px: number) => { height += px; } };
  }
  const stream = (text: string) => {
    store.setState({ chatMsgs: [...msgs(20), { id: "live", who: "Hermes", text, chips: [], streaming: true } as ChatMsg] });
    render();
  };

  it("jump_to_latest_hidden_when_following", () => {
    render();
    layout();
    stream("Working");
    expect(jumpBtn()).toBeNull();
  });

  it("jump_to_latest_shown_after_scroll_up", () => {
    render();
    const l = layout();
    l.scrollAt(900);
    l.grow(200);
    stream("Working on the next step");
    // The view stays put while the reply streams.
    expect(l.top()).toBe(900);
    // 0.6.2: the control counts what arrived while they read (the reply that started streaming).
    const b = jumpBtn()!;
    expect(b.getAttribute("aria-label")).toBe("Jump to latest, 1 new message");
    expect(b.textContent).toBe("1 new message");
    // It is not inside the live log (so appearing is not announced as conversation).
    expect(l.el.contains(b)).toBe(false);
  });

  it("jump_scrolls_smooth_then_follows", () => {
    render();
    const l = layout();
    l.scrollAt(900);
    stream("one");
    act(() => jumpBtn()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 2000, behavior: "smooth" });
    expect(jumpBtn()).toBeNull();
    // Follow resumed: the next streamed chunk keeps the view at the bottom.
    l.grow(300);
    stream("one two");
    expect(l.top()).toBe(2300);
  });

  it("a_wheel_during_the_jump_lets_the_member_read_again", () => {
    render();
    const l = layout();
    l.scrollAt(900);
    stream("one");
    act(() => jumpBtn()!.click());
    act(() => {
      l.el.dispatchEvent(new WheelEvent("wheel", { bubbles: true }));
    });
    l.scrollAt(700);
    expect(jumpBtn()).not.toBeNull();
  });

  it("reduced_motion_scrolls_instant", () => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(prefers-reduced-motion: reduce)" }));
    render();
    const l = layout();
    l.scrollAt(900);
    stream("one");
    act(() => jumpBtn()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 2000, behavior: "auto" });
  });

  // 0.6.2 (design review 5.12): the turn code calls store.scrollChat() after every streamed token.
  // It used to set scrollTop itself, which pulled a member who had scrolled up back to the bottom.
  it("the_stores_scroll_after_a_token_never_moves_a_member_who_scrolled_up", () => {
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      cb(0);
      return 0;
    });
    render();
    const l = layout();
    l.scrollAt(900);
    l.grow(200);
    stream("Working");
    store.scrollChat();
    expect(l.top()).toBe(900);
    expect(jumpBtn()).not.toBeNull();
    // Back at the bottom the same call follows the stream.
    l.scrollAt(2200 - 400);
    expect(jumpBtn()).toBeNull();
    l.grow(100);
    store.scrollChat();
    expect(l.top()).toBe(2300);
  });

  it("jump_moves_focus_to_the_composer", () => {
    render();
    const l = layout();
    l.scrollAt(900);
    const b = jumpBtn()!;
    b.focus();
    act(() => b.click());
    expect(jumpBtn()).toBeNull();
    expect(document.activeElement).toBe(host.querySelector('[data-testid="chat-composer"] textarea'));
  });

  it("send_always_returns_to_latest", async () => {
    vi.spyOn(store, "sendChat").mockResolvedValue(undefined as never);
    render();
    const l = layout();
    l.scrollAt(900);
    stream("one");
    expect(jumpBtn()).not.toBeNull();
    const input = host.querySelector('[data-testid="chat-composer"] textarea') as HTMLTextAreaElement;
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, "next question");
    act(() => input.dispatchEvent(new Event("input", { bubbles: true })));
    store.setState({ chatMsgs: store.state.chatMsgs.map((m) => (m.id === "live" ? { ...m, streaming: false } : m)) });
    render();
    await act(async () => (host.querySelector('[data-testid="chat-send"]') as HTMLButtonElement).click());
    expect(jumpBtn()).toBeNull();
    l.grow(100);
    store.setState({ chatMsgs: [...store.state.chatMsgs, { id: "q2", who: "You", text: "next question", chips: [], streaming: false } as ChatMsg] });
    render();
    expect(l.top()).toBe(2100);
  });
});

