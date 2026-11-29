// L4-WP13 (AR-E6.1, F-15): agent chat bubbles and motion. The member's messages sit right-aligned
// in a filled bubble; the agent's sit left on the page under its name. A message that appears in
// this thread fades up once (.cc-fade-up, tokens.css); restored history does not; reduced motion
// stops it through the tokens.css rule.
//
// Data source (Rule 7): `AppState.chatMsgs` and `chatThreadId`, as AgentChat renders them today.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, StrictMode } from "react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";
import { setEnvelopeForAuthority } from "../fl/authority";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const you = (text: string, id: string): ChatMsg => ({ id, who: "You", text, chips: [], streaming: false });
const agent = (text: string, id: string, patch: Partial<ChatMsg> = {}): ChatMsg => ({ id, who: "Hermes", text, chips: [], streaming: false, ...patch });
const css = (f: string) => readFileSync(join(__dirname, f), "utf8");
/** The declarations of the first rule for `selector` in `text`. */
const rule = (text: string, selector: string) => {
  const at = text.indexOf(selector + " {");
  expect(at, selector).toBeGreaterThan(-1);
  return text.slice(at, text.indexOf("}", at));
};

describe("L4-WP13: agent chat bubbles and motion", () => {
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

  it("you_bubble_right_aligned_class", () => {
    store.setState({ chatMsgs: [you("plan my week", "u1")] });
    render();
    const msg = host.querySelector("[data-testid=msg-you]") as HTMLElement;
    expect(msg.classList.contains("chat-msg-you")).toBe(true);
    const bubble = msg.querySelector(".chat-bubble-you") as HTMLElement;
    expect(bubble.textContent).toContain("plan my week");
    // Right-aligned and filled.
    const sheet = css("chatBubbles.css");
    expect(rule(sheet, ".chat-msg-you")).toContain("align-items: flex-end");
    const b = rule(sheet, ".chat-bubble-you");
    expect(b).toMatch(/background: var\(--srf-2\)/);
    expect(b).toMatch(/border-radius:/);
    expect(b).toMatch(/max-width:/);
  });

  it("agent_message_left_with_name", () => {
    store.setState({ chatMsgs: [agent("Here is a plan.", "a1")] });
    render();
    const msg = host.querySelector("[data-testid=msg-agent]") as HTMLElement;
    expect(msg.classList.contains("chat-msg-agent")).toBe(true);
    expect(msg.querySelector(".chat-bubble-you")).toBeNull();
    // Its name is the first line, above the text.
    const name = msg.firstElementChild as HTMLElement;
    expect(name.textContent).toContain("Hermes");
    const t = msg.textContent ?? "";
    expect(t.indexOf("Hermes")).toBeLessThan(t.indexOf("Here is a plan."));
    expect(rule(css("chatBubbles.css"), ".chat-msg-agent")).toContain("align-items: stretch");
  });

  it("new_message_has_cc_fade_up_once", () => {
    store.setState({ chatMsgs: [agent("Hello.", "g1")] });
    render();
    // What is on screen when the pane opens does not animate.
    expect(byId("g1").classList.contains("cc-fade-up")).toBe(false);
    store.setState({ chatMsgs: [agent("Hello.", "g1"), you("hi", "u1"), agent("", "a1", { streaming: true })] });
    render();
    expect(byId("u1").classList.contains("cc-fade-up")).toBe(true);
    expect(byId("a1").classList.contains("cc-fade-up")).toBe(true);
    expect(byId("g1").classList.contains("cc-fade-up")).toBe(false);
    // Streaming re-renders keep the same element, so the animation does not start again.
    const node = byId("a1");
    store.setState({ chatMsgs: [agent("Hello.", "g1"), you("hi", "u1"), agent("Working on it", "a1", { streaming: true })] });
    render();
    expect(byId("a1")).toBe(node);
    expect(host.querySelectorAll(".cc-fade-up")).toHaveLength(2);
    // History restore (another thread) shows its messages without motion.
    store.setState({ chatThreadId: "t-2", chatMsgs: [you("older ask", "h1"), agent("older answer", "h2")] });
    render();
    expect(host.querySelectorAll(".cc-fade-up")).toHaveLength(0);
    // And a new message in the restored thread fades up.
    store.setState({ chatMsgs: [you("older ask", "h1"), agent("older answer", "h2"), you("one more", "h3")] });
    render();
    expect(byId("h3").classList.contains("cc-fade-up")).toBe(true);
    expect(host.querySelectorAll(".cc-fade-up")).toHaveLength(1);
  });

  it("the_fade_is_the_same_under_strict_mode_double_render", () => {
    const strict = () => act(() => root.render(<StrictMode><AgentChat store={store} s={store.state} /></StrictMode>));
    store.setState({ chatMsgs: [agent("Hello.", "g1")] });
    strict();
    store.setState({ chatMsgs: [agent("Hello.", "g1"), you("hi", "u1")] });
    strict();
    strict();
    expect(byId("u1").classList.contains("cc-fade-up")).toBe(true);
    expect(byId("g1").classList.contains("cc-fade-up")).toBe(false);
    expect(host.querySelectorAll(".cc-fade-up")).toHaveLength(1);
  });

  it("reduced_motion_no_animation", () => {
    // The fade is the shared token animation, which the tokens.css reduced-motion rule stops.
    const tokens = css("../styles/tokens.css");
    expect(tokens).toContain(".cc-fade-up { animation: ccFadeUp var(--dur-slow) var(--ease-standard) both; }");
    const at = tokens.indexOf("@media (prefers-reduced-motion: reduce)");
    const block = tokens.slice(at, tokens.indexOf("\n}", at) + 2);
    expect(block).toContain("*, *::before, *::after {");
    expect(block).toContain("animation-duration: .01ms !important;");
    // The bubble sheet adds no motion of its own (no keyframes, animations or transitions).
    expect(css("chatBubbles.css")).not.toMatch(/@keyframes|animation|transition/);
  });

  it("streaming_caret_kept", () => {
    store.setState({ chatMsgs: [you("hi", "u1"), agent("Thinking", "a1", { streaming: true })] });
    render();
    const msg = byId("a1");
    const caret = [...msg.querySelectorAll("span")].find((s) => s.style.animation.includes("ccCaret"));
    expect(caret).toBeTruthy();
    // The transcript stays a log.
    expect(host.querySelector("[data-testid=chat-messages]")?.getAttribute("role")).toBe("log");
  });
});
