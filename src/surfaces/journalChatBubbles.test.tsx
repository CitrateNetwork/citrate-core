// 0.6.2 (owner 2026-12-15: "input text and output text in bubbles"): the Journal's "Capture & chat"
// rail shows the member's turn and the model's turn in the same bubbles as the agent chat
// (.chat-bubble-you, .chat-bubble-agent from components/chatBubbles.css), while a reply streams and
// once it is final. The rail keeps its own text size.
//
// Data source (Rule 7): the store's chatMsgs, the same transcript the agent chat shows. No new IPC.
import { afterEach, describe, expect, it } from "vitest";
import { act } from "react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createRoot, type Root } from "react-dom/client";
import { Journal } from "./Journal";
import { freshState, type AppState, type ChatMsg } from "../shell/state";
import type { Store } from "../shell/store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let host: HTMLDivElement | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = null;
  host = null;
});

const m = (id: string, who: string, text: string, streaming = false): ChatMsg => ({ id, who, text, chips: [], streaming });

function show(chatMsgs: ChatMsg[]) {
  const store = { chatScrollEl: null, jChatScrollEl: null, jChatInputEl: null } as unknown as Store;
  if (!host) {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
  }
  const s: AppState = { ...freshState("p1"), route: "journal", chatMsgs };
  act(() => root!.render(<Journal store={store} s={s} />));
  return host.querySelector('[data-testid="journal-chat-messages"]') as HTMLElement;
}
const turn = (log: HTMLElement, id: string) => log.querySelector(`[data-msg-id="${id}"]`) as HTMLElement;

describe("Journal capture and chat rail: bubbles", () => {
  it("member_and_model_turns_each_sit_in_their_bubble", () => {
    const log = show([m("u1", "You", "note this for later"), m("a1", "Hermes", "Saved as a note.")]);
    const you = turn(log, "u1");
    const agent = turn(log, "a1");
    expect(you.classList.contains("chat-msg-you")).toBe(true);
    expect(agent.classList.contains("chat-msg-agent")).toBe(true);
    expect(you.querySelector(".chat-bubble-you")?.textContent).toBe("note this for later");
    expect(agent.querySelector(".chat-bubble-agent")?.textContent).toBe("Saved as a note.");
    // The name stays above the bubble, outside it; no turn carries the other's bubble.
    expect(agent.firstElementChild?.textContent).toContain("Hermes");
    expect(you.querySelector(".chat-bubble-agent")).toBeNull();
    expect(agent.querySelector(".chat-bubble-you")).toBeNull();
  });

  it("a_streaming_reply_is_in_its_bubble_with_the_caret_and_keeps_it_when_final", () => {
    let log = show([m("u1", "You", "hi"), m("a1", "Hermes", "Thinking", true)]);
    const live = turn(log, "a1").querySelector(".chat-bubble-agent") as HTMLElement;
    expect(live?.textContent).toContain("Thinking");
    expect([...live.querySelectorAll("span")].some((x) => x.style.animation.includes("ccCaret"))).toBe(true);
    log = show([m("u1", "You", "hi"), m("a1", "Hermes", "Thinking done.")]);
    expect(turn(log, "a1").querySelector(".chat-bubble-agent")?.textContent).toBe("Thinking done.");
  });

  it("a_finished_turn_with_no_text_draws_no_empty_bubble", () => {
    const log = show([m("u1", "You", "hi"), m("a1", "Hermes", "")]);
    expect(turn(log, "a1").querySelector(".chat-bubble-agent")).toBeNull();
  });

  it("keeps_the_rail_text_size_and_loads_the_shared_bubble_sheet", () => {
    const log = show([m("u1", "You", "hi"), m("a1", "Hermes", "hello")]);
    const bubbles = log.querySelectorAll<HTMLElement>(".chat-bubble-you, .chat-bubble-agent");
    expect(bubbles).toHaveLength(2);
    for (const b of bubbles) {
      expect(b.style.fontSize).toBe("12.5px");
      expect(b.style.whiteSpace).toBe("pre-wrap");
    }
    // The bubble rules come from the agent chat's sheet; the Journal loads it itself, so the rail
    // has its bubbles even when the agent chat has not been opened.
    expect(readFileSync(join(__dirname, "Journal.tsx"), "utf8")).toContain('import "../components/chatBubbles.css";');
  });
});
