// 0.6.2 L4-WP13b (owner report 2026-12-15: "We are supposed to have input text and output text in
// bubbles. some of the output text is too big."). The member's turn and the model's turn each sit in
// a bubble, while the reply streams and once it is final, and a reply's markdown headings and code
// render at the body size, inside the bubble.
//
// Data source (Rule 7): `AppState.chatMsgs`, as AgentChat renders them today. No new IPC.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";
import { setEnvelopeForAuthority } from "../fl/authority";
import type { RunRecord } from "../agent/runTimeline";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const you = (text: string, id: string): ChatMsg => ({ id, who: "You", text, chips: [], streaming: false });
const agent = (text: string, id: string, patch: Partial<ChatMsg> = {}): ChatMsg => ({ id, who: "Hermes", text, chips: [], streaming: false, ...patch });
const css = readFileSync(join(__dirname, "chatBubbles.css"), "utf8");
/** The declarations of the first rule for `selector` in the bubble sheet. */
const rule = (selector: string) => {
  const at = css.indexOf(selector + " {");
  expect(at, selector).toBeGreaterThan(-1);
  return css.slice(at, css.indexOf("}", at));
};

/** The body size of a chat message (AgentChat's message text). */
const BODY_PX = 13.5;
const LONG_LINE = "const x = " + "1 + ".repeat(120) + "1;";
const REPLY = ["# Heading one", "", "## Heading two", "", "Some body text.", "", "```ts", LONG_LINE, LONG_LINE, "```"].join("\n");

/** Every inline font size inside `el` is the body size or smaller: px at most BODY_PX, em or % at most 1. */
function sizesAtMostBody(el: HTMLElement): string[] {
  const over: string[] = [];
  for (const n of [el, ...el.querySelectorAll<HTMLElement>("*")]) {
    const f = n.style.fontSize;
    if (!f) continue;
    const v = parseFloat(f);
    const ok = f.endsWith("px") ? v <= BODY_PX : f.endsWith("em") ? v <= 1 : f.endsWith("%") ? v <= 100 : false;
    if (!ok) over.push(`${n.tagName}:${f}:${(n.textContent ?? "").slice(0, 20)}`);
  }
  return over;
}

describe("L4-WP13b: both turns in bubbles, output at body size", () => {
  let host: HTMLDivElement;
  let root: Root;
  beforeEach(() => {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    store.setState({ ...freshState("p1"), chatMsgs: [], chatStatus: "ready", chatQueue: [], chatHermesDown: null, chatThreadId: "t-1" });
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    setEnvelopeForAuthority(null);
    vi.restoreAllMocks();
  });
  const render = () => act(() => root.render(<AgentChat store={store} s={store.state} />));
  const byId = (id: string) => host.querySelector(`[data-msg-id="${id}"]`) as HTMLElement;
  const agentBubble = (id: string) => byId(id).querySelector(".chat-bubble-agent") as HTMLElement | null;

  it("member_and_model_turns_each_in_a_bubble_final", () => {
    store.setState({ chatMsgs: [you("plan my week", "u1"), agent("Here is a plan.", "a1")] });
    render();
    expect(byId("u1").querySelector(".chat-bubble-you")?.textContent).toContain("plan my week");
    const b = agentBubble("a1");
    expect(b, "the model's reply sits in a bubble").not.toBeNull();
    expect(b?.textContent).toContain("Here is a plan.");
    // The name stays above the bubble, outside it.
    expect(b?.textContent).not.toContain("Hermes");
    // One bubble per turn, never the member's bubble on the model's turn.
    expect(byId("a1").querySelectorAll(".chat-bubble-agent")).toHaveLength(1);
    expect(byId("a1").querySelector(".chat-bubble-you")).toBeNull();
    expect(byId("u1").querySelector(".chat-bubble-agent")).toBeNull();
  });

  it("model_turn_in_a_bubble_while_streaming_and_the_same_bubble_when_final", () => {
    store.setState({ chatMsgs: [you("hi", "u1"), agent("Thinking", "a1", { streaming: true })] });
    render();
    const live = agentBubble("a1");
    expect(live, "a streaming reply sits in a bubble").not.toBeNull();
    expect(live?.textContent).toContain("Thinking");
    // The caret streams inside the bubble.
    expect([...(live as HTMLElement).querySelectorAll("span")].some((s) => s.style.animation.includes("ccCaret"))).toBe(true);
    store.setState({ chatMsgs: [you("hi", "u1"), agent("Thinking done.", "a1")] });
    render();
    expect(agentBubble("a1")?.textContent).toContain("Thinking done.");
  });

  it("a_tool_run_turn_gets_its_bubble_once_text_arrives", () => {
    const run: RunRecord = { startedAt: 1, endedAt: null, steps: [], outcome: null };
    store.setState({ chatMsgs: [you("do it", "u1"), agent("", "a1", { streaming: true, run })] });
    render();
    // While only the run timeline shows, there is no empty bubble.
    expect(agentBubble("a1")).toBeNull();
    store.setState({ chatMsgs: [you("do it", "u1"), agent("Done, two files changed.", "a1", { streaming: true, run })] });
    render();
    expect(agentBubble("a1")?.textContent).toContain("Done, two files changed.");
  });

  it("a_failed_turn_with_no_text_draws_no_empty_bubble", () => {
    store.setState({ chatMsgs: [you("hi", "u1"), agent("", "a1", { error: "Hermes is not running." })] });
    render();
    expect(byId("a1").querySelector("[data-testid=chat-failure]")).not.toBeNull();
    expect(agentBubble("a1")).toBeNull();
  });

  for (const streaming of [true, false]) {
    it(`headings_and_code_render_at_body_size_inside_the_bubble_${streaming ? "streaming" : "final"}`, () => {
      // A streaming reply may stop before the closing fence; the final one is closed.
      const text = streaming ? REPLY.slice(0, REPLY.lastIndexOf("```")) : REPLY;
      store.setState({ chatMsgs: [you("explain", "u1"), agent(text, "a1", { streaming })] });
      render();
      const b = agentBubble("a1") as HTMLElement;
      expect(b, "the reply sits in a bubble").not.toBeNull();
      expect(b.textContent).toContain("Heading one");
      expect(b.textContent).toContain("Heading two");
      // The code block is inside the bubble and scrolls inside it rather than widening it.
      const code = b.querySelector("[data-testid=code-block]") as HTMLElement;
      expect(code, "the code block is inside the bubble").not.toBeNull();
      expect(code.textContent).toContain(LONG_LINE);
      expect((code.querySelector("pre") as HTMLElement).style.overflowX).toBe("auto");
      // Nothing in the reply is larger than the body text.
      expect(sizesAtMostBody(b)).toEqual([]);
      // Paragraphs carry their own relative size, so the global p rule (foundation.css, 16 px)
      // cannot make them larger than the message.
      const ps = [...b.querySelectorAll("p")];
      expect(ps.length).toBeGreaterThan(0);
      for (const p of ps) expect(p.style.fontSize).toBe("1em");
    });
  }

  it("agent_bubble_uses_existing_tokens_and_stays_in_the_pane", () => {
    const b = rule(".chat-bubble-agent");
    expect(b).toMatch(/background: var\(--srf-[a-z0-9-]+\)/);
    expect(b).toMatch(/border: 1px solid var\(--line-1\)/);
    expect(b).toMatch(/border-radius:/);
    expect(b).toMatch(/max-width:/);
    // A flex child that may shrink below its content's width, so a long code line scrolls inside.
    expect(b).toMatch(/min-width: 0/);
    // Sized to its text, on the left; the run timeline and cards beside it keep the full width.
    expect(b).toMatch(/align-self: flex-start/);
    // The two turns read apart: the reply is not the member's fill.
    expect(b).not.toMatch(/background: var\(--srf-2\)/);
    // The member's bubble can shrink the same way.
    expect(rule(".chat-bubble-you")).toMatch(/min-width: 0/);
    // No motion added (the reduced-motion rule in tokens.css stays the only motion control).
    expect(css).not.toMatch(/@keyframes|animation|transition/);
  });
});
