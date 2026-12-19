// L4-WP21 (part a, G-UX gux-a11y): accessibility of the agent chat on main. axe-core (WCAG 2.0 to
// 2.2 A + AA and best practice; contrast is checked against the register tokens elsewhere) over the
// empty chat, a finished conversation (markdown with a link and a code block, the quiet actions, a
// collapsed run), a live run, and a failed turn. Every action is a named button in the tab order.
//
// Data source (Rule 7): AppState.chatMsgs as the store holds them; no new data.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AgentChat } from "./AgentChat";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";
import { setEnvelopeForAuthority } from "../fl/authority";
import { newRun, runDraft, runEnd, runToolEnd, runToolStart } from "../agent/runTimeline";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { act } from "react";
import { setChatView } from "./chatView";

const you = (text: string): ChatMsg => ({ id: "u1", who: "You", text, chips: [], streaming: false });
const agent = (patch: Partial<ChatMsg>): ChatMsg => ({ id: "a1", who: "Hermes", text: "", chips: [], streaming: false, ...patch });

function liveRun() {
  let r = newRun(0);
  r = runToolStart(r, "c0", "node_status", 100, "core");
  r = runToolEnd(r, "c0", "node_status", "ok", '{"height":1204311}', 420);
  return runToolStart(r, "c1", "fl_round_plan", 500, "core");
}
function doneRun() {
  let r = liveRun();
  r = runToolEnd(r, "c1", "fl_round_plan", "refused", "not allowed at this level", 3300);
  r = runDraft(r, 3400);
  return runEnd(r, "answered", 6000);
}

const REPLY = "Your node is **synced**. Details: https://scan.citrate.ai/block/1204311\n\n```ts\nconst h = 1204311;\n```";

beforeEach(() => {
  store.setState({ ...freshState("p1"), chatMsgs: [], chatStatus: "ready", chatQueue: [], chatHermesDown: null });
});
afterEach(() => {
  cleanupMounted();
  setEnvelopeForAuthority(null);
  vi.restoreAllMocks();
});
const render = () => mount(<AgentChat store={store} s={store.state} />);

describe("L4-WP21a: agent chat accessibility", () => {
  it("empty_chat_has_no_axe_violations", async () => {
    const m = render();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("finished_conversation_has_no_axe_violations", async () => {
    store.setState({ chatMsgs: [you("Network status"), agent({ text: REPLY, run: doneRun(), model: "Local 8B" })] });
    const m = render();
    expect(m.host.querySelector("pre")).not.toBeNull();
    expect(m.host.querySelector('a[href^="https://scan.citrate.ai"]')).not.toBeNull();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("live_run_has_no_axe_violations_and_a_polite_live_region", async () => {
    store.setState({ chatStatus: "tool", chatMsgs: [you("Can this machine join group rounds?"), agent({ streaming: true, run: liveRun(), model: "Local 8B" })] });
    const m = render();
    const live = m.host.querySelector('[data-testid="run-announce"]')!;
    expect(live.getAttribute("aria-live")).toBe("polite");
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("failed_turn_has_no_axe_violations", async () => {
    store.setState({ chatMsgs: [you("Network status"), agent({ text: "", error: "timeout", retryText: "Network status" })] });
    const m = render();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("every_transcript_action_is_a_named_button_in_the_tab_order", () => {
    store.setState({ chatMsgs: [you("Network status"), agent({ text: REPLY, run: doneRun(), model: "Local 8B" })] });
    const m = render();
    const buttons = [...m.host.querySelectorAll<HTMLButtonElement>('[data-testid="msg-you"] button, [data-testid="msg-agent"] button')];
    expect(buttons.length).toBeGreaterThan(3);
    for (const b of buttons) {
      const name = (b.getAttribute("aria-label") ?? b.textContent ?? "").trim();
      expect(name, b.outerHTML.slice(0, 120)).not.toBe("");
      expect(b.tabIndex, name).toBeGreaterThanOrEqual(0);
    }
  });

  // 0.6.4 (UX-DECLUTTER-064): the "⋯" menu open, and the Advanced view of a finished conversation.
  it("chat_menu_open_has_no_axe_violations", async () => {
    const m = render();
    const btn = m.host.querySelector<HTMLButtonElement>('[data-testid="chat-menu"]')!;
    act(() => btn.click());
    expect(btn.getAttribute("aria-expanded")).toBe("true");
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("advanced_view_finished_conversation_has_no_axe_violations", async () => {
    setChatView("advanced");
    try {
      store.setState({ chatMsgs: [you("Network status"), agent({ text: REPLY, run: doneRun(), model: "Local 8B" })] });
      const m = render();
      expect(m.host.querySelector('[data-testid="run-timeline"]')).not.toBeNull();
      expect(await axeFindings(m.host)).toEqual([]);
    } finally {
      setChatView("simple");
    }
  });
});
