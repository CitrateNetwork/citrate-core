// 0.6.0 L4-WP01: characterization suite for the Hermes chat pane (AgentChat).
//
// Every assertion here describes how the chat pane behaves TODAY (citrate-core main a826e441) and
// passes on day 1. These are not red tests and not a statement of what is right: they pin current
// behaviour so the later L4 work packages change it on purpose. LQ runs this file on every merge;
// a later WP may replace an assertion here only with a stricter one, and says so in its PR.
//
// Data source (Rule 7): the shipped components with the same store setup as hermesChatBoard.test.tsx
// (the app store, fresh state, fixture runs built with src/agent/runTimeline.ts), and the shipped
// stylesheet src/styles/tokens.css read from disk.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { AgentChat } from "./AgentChat";
import { Markdown } from "./Markdown";
import { shouldFollow, STICK_THRESHOLD_PX } from "./chatLayout";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";
import { newRun, runDraft, runEnd, runThink, runToolEnd, runToolStart } from "../agent/runTimeline";
import { setEnvelopeForAuthority } from "../fl/authority";
import { setChatView } from "./chatView";

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function doneRun() {
  let r = runThink(newRun(0), 0, 1);
  r = runToolStart(r, "c0", "node_status", 10, "core");
  r = runToolEnd(r, "c0", "node_status", "ok", '{"height":1204311}', 420);
  r = runToolStart(r, "c1", "fl_round_plan", 500, "core");
  r = runToolEnd(r, "c1", "fl_round_plan", "ok", "no rounds", 3300);
  r = runDraft(r, 3400);
  return runEnd(r, "answered", 6000);
}
const you = (text: string, id = "u1"): ChatMsg => ({ id, who: "You", text, chips: [], streaming: false });
const agent = (patch: Partial<ChatMsg>): ChatMsg => ({ id: "a1", who: "Agent", text: "", chips: [], streaming: false, ...patch });

describe("L4 characterization: the Hermes chat pane", () => {
  let host: HTMLDivElement;
  let root: Root;
  beforeEach(() => {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    store.setState({ ...freshState("p1"), chatMsgs: [], chatStatus: "ready", chatQueue: [], chatHermesDown: null });
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    setEnvelopeForAuthority(null);
    setChatView("simple");
    vi.restoreAllMocks();
  });
  const render = () => act(() => root.render(<AgentChat store={store} s={store.state} />));
  const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
  const qa = (id: string) => Array.from(host.querySelectorAll(`[data-testid="${id}"]`)) as HTMLElement[];

  it("char_follow_within_40px", () => {
    // 0.6.2 replaced this pin (owner ask, one follow for every chat): the pane follows while the
    // bottom is less than STICK_THRESHOLD_PX (80 px) away, and the pane itself is held to it below.
    // The helper's own default (40 px) is kept and still asserted. The name is kept as the test id
    // (ci/characterization.d/l4.json "replaced").
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 600, clientHeight: 400 })).toBe(true);
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 561, clientHeight: 400 })).toBe(true);
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 560, clientHeight: 400 })).toBe(false);
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 0, clientHeight: 400 })).toBe(false);
    // Content shorter than the pane always follows.
    expect(shouldFollow({ scrollHeight: 200, scrollTop: 0, clientHeight: 400 })).toBe(true);
    expect(STICK_THRESHOLD_PX).toBe(80);
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 521, clientHeight: 400 }, STICK_THRESHOLD_PX)).toBe(true);
    expect(shouldFollow({ scrollHeight: 1000, scrollTop: 520, clientHeight: 400 }, STICK_THRESHOLD_PX)).toBe(false);
    // The pane: 79 px from the bottom follows a new message, 80 px does not.
    store.setState({ chatMsgs: [you("first")] });
    render();
    const el = q("chat-messages")!;
    let top = 0;
    Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => 1000 });
    Object.defineProperty(el, "clientHeight", { configurable: true, get: () => 400 });
    Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
    const readAt = (px: number) =>
      act(() => {
        top = px;
        el.dispatchEvent(new Event("scroll"));
      });
    readAt(521);
    store.setState({ chatMsgs: [you("first"), agent({ text: "second" })] });
    render();
    expect(top).toBe(1000);
    readAt(520);
    store.setState({ chatMsgs: [you("first"), agent({ text: "second" }), agent({ id: "a2", text: "third" })] });
    render();
    expect(top).toBe(520);
  });

  it("char_follow_effect_sets_scrolltop_bottom", () => {
    store.setState({ chatMsgs: [you("first")] });
    render();
    const el = q("chat-messages")!;
    expect(store.chatScrollEl).toBe(el);
    // jsdom has no layout: give the pane a height and record what the effect writes.
    let top = 0;
    Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => 900 });
    Object.defineProperty(el, "clientHeight", { configurable: true, get: () => 300 });
    Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
    store.setState({ chatMsgs: [you("first"), agent({ text: "second" })] });
    render();
    // Following: a new message puts the pane at the very bottom (scrollTop = scrollHeight).
    expect(top).toBe(900);
    // The member scrolls up to read (100 + 300 is 500 px from the bottom): the follow stops.
    top = 100;
    act(() => {
      el.dispatchEvent(new Event("scroll"));
    });
    store.setState({ chatMsgs: [you("first"), agent({ text: "second" }), agent({ id: "a2", text: "third" })] });
    render();
    expect(top).toBe(100);
    // Back near the bottom (30 px from it): the next message follows again.
    top = 570;
    act(() => {
      el.dispatchEvent(new Event("scroll"));
    });
    store.setState({ chatMsgs: [you("first"), agent({ text: "second" }), agent({ id: "a2", text: "third" }), agent({ id: "a3", text: "fourth" })] });
    render();
    expect(top).toBe(900);
  });

  it("char_actions_always_visible_for_finished_reply", () => {
    store.setState({ chatMsgs: [you("Network status"), agent({ text: "Your node is synced.", run: doneRun(), model: "Local 8B" })] });
    render();
    const reply = qa("msg-agent")[0];
    const labels = Array.from(reply.querySelectorAll("button")).map((b) => b.textContent);
    // Copy, Retry, Retry with another model and Branch from here are in the page for a finished
    // reply, with no hover or focus needed to reveal them.
    for (const l of ["Copy", "Retry", "Retry with another model", "Branch from here"]) expect(labels).toContain(l);
    // L4-WP15 replaced this pin with a stricter one (AR-E6.2): the actions are in the page, in the
    // quiet .chat-actions row (opacity only, shown on hover, keyboard focus and touch screens, never
    // out of the tab order); the name is kept as the test id (ci/characterization.d/l4.json "replaced").
    const row = reply.querySelector("[data-testid=msg-retry]")!.parentElement as HTMLElement;
    expect(row.classList.contains("chat-actions")).toBe(true);
    expect(row.style.display).toBe("flex");
    expect(row.style.visibility).toBe("");
    expect(row.hidden).toBe(false);
    const css = readFileSync(join(__dirname, "chatBubbles.css"), "utf8");
    expect(css).toMatch(/\.chat-msg-agent:focus-within \.chat-actions/);
    expect(css).toMatch(/@media \(hover: none\) \{\s*\.chat-actions \{[^}]*opacity: 1/);
    expect(css.match(/\.chat-actions \{[^}]*\}/)?.[0]).not.toMatch(/display: none|visibility: hidden/);
    // The member's own message keeps Edit and Copy.
    const mine = Array.from(qa("msg-you")[0].querySelectorAll("button")).map((b) => b.textContent);
    expect(mine).toEqual(["Edit", "Copy"]);
  });

  it("char_actions_hidden_while_streaming", () => {
    // The same row is absent while the reply is still streaming (the counterpart of the test above).
    store.setState({ chatStatus: "thinking", chatMsgs: [you("Network status"), agent({ text: "Your node", streaming: true })] });
    render();
    expect(q("msg-retry")).toBeNull();
    expect(q("msg-branch")).toBeNull();
  });

  // L4-WP16 replaced this pin with a stricter one (AR-E6.3): a finished run now starts collapsed to
  // its quiet line, and opening it shows every step; the name is kept as the test id
  // (ci/characterization.d/l4.json "replaced").
  // 0.6.4 (UX-DECLUTTER-064) made it stricter again: in the Simple view (the default) a finished run
  // with no refused or failed step shows nothing; the Advanced view keeps every assertion above.
  it("char_run_timeline_open_by_default_after_end", () => {
    store.setState({ chatMsgs: [you("Network status"), agent({ text: "Your node is synced.", run: doneRun() })] });
    render();
    expect(q("run-timeline")).toBeNull();
    expect(q("run-toggle")).toBeNull();
    expect(qa("run-step")).toHaveLength(0);
    act(() => setChatView("advanced"));
    render();
    const toggle = q("run-toggle")!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.textContent).toBe("Show steps");
    expect(host.querySelector('ol[aria-label="Steps"]')).toBeNull();
    expect(q("run-summary")?.textContent).toMatch(/^4 steps · /);
    expect(q("run-stop")).toBeNull();
    act(() => toggle.click());
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(toggle.textContent).toBe("Hide steps");
    expect(qa("run-step")).toHaveLength(4);
  });

  // L4-WP12 made this pin stricter: a bare http(s) URL is now one link, bounded exactly (no trailing
  // punctuation, no www. guess), while written links and the unsafe-scheme refusal stay as they were.
  // The name is kept as the suite's test id (the LQ ratchet tracks tests by name); read it as "no
  // bare-URL link beyond the bounded http(s) one".
  it("char_markdown_no_bare_url_link", () => {
    const bare = renderToStaticMarkup(<Markdown text="Read https://citrate.ai/docs and www.citrate.ai for more." />);
    expect(bare.match(/<a /g)).toHaveLength(1);
    expect(bare).toContain('<a href="https://citrate.ai/docs" target="_blank" rel="noreferrer" style="color:var(--accent-text)">https://citrate.ai/docs</a> and www.citrate.ai for more.');
    // Only a written [label](url) link with a safe scheme becomes a link.
    const written = renderToStaticMarkup(<Markdown text="Read [the docs](https://citrate.ai/docs)." />);
    expect(written).toContain('<a href="https://citrate.ai/docs" target="_blank" rel="noreferrer"');
    expect(written.match(/<a /g)).toHaveLength(1);
    const unsafe = renderToStaticMarkup(<Markdown text="[x](javascript:alert(1)) javascript:alert(1) data:text/html,x" />);
    expect(unsafe).not.toContain("<a");
  });

  // L4-WP12 made this pin stricter: the fence is still a pre.mono whose code text is exactly the
  // source and whose info string is not shown, now with token runs (text unchanged) and one Copy
  // button outside the pre. The name is kept as the suite's test id (the LQ ratchet tracks tests by
  // name); "plain" now means the code text itself is unchanged.
  it("char_fence_renders_plain_pre", () => {
    const html = renderToStaticMarkup(<Markdown text={"```ts\nconst a = 1;\nconst b = a + 1;\n```"} />);
    const box = document.createElement("div");
    box.innerHTML = html;
    const pre = box.querySelector("pre")!;
    expect(pre.className).toBe("mono");
    const code = pre.querySelector("code")!;
    expect(code.getAttribute("data-lang")).toBe("typescript");
    expect(code.textContent).toBe("const a = 1;\nconst b = a + 1;");
    expect(pre.textContent).toBe(code.textContent);
    // Only token spans inside the code, never other markup.
    for (const el of Array.from(code.querySelectorAll("*"))) {
      expect(el.tagName).toBe("SPAN");
      expect(el.getAttribute("data-tok")).toMatch(/^(keyword|string|comment|number)$/);
    }
    expect(code.querySelectorAll('[data-tok="keyword"]').length).toBe(2);
    const buttons = box.querySelectorAll("button");
    expect(buttons).toHaveLength(1);
    expect(buttons[0].textContent).toBe("Copy");
    expect(buttons[0].closest("pre")).toBeNull();
    // The info string ("ts") is not shown.
    expect(box.textContent).toBe(code.textContent + "Copy");
  });

  it("char_reduced_motion_kills_animations", () => {
    const css = readFileSync(join(__dirname, "../styles/tokens.css"), "utf8");
    const at = css.indexOf("@media (prefers-reduced-motion: reduce)");
    expect(at).toBeGreaterThan(-1);
    // The block, up to its closing brace at the start of a line.
    const block = css.slice(at, css.indexOf("\n}", at) + 2);
    expect(block).toContain(".run-pulse { animation: none; }");
    expect(block).toContain("*, *::before, *::after {");
    for (const rule of ["animation-duration: .01ms !important;", "animation-iteration-count: 1 !important;", "transition-duration: .01ms !important;", "scroll-behavior: auto !important;"]) {
      expect(block).toContain(rule);
    }
  });
});
