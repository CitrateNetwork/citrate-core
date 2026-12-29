// HERMES-TOOLS-066: the sidecar loop's `notice` event (a tool call the model wrote as text could not
// be read, or a reply described a change no tool made) is a note on the reply, not a failure: the
// turn goes on to its answer, and the chat marks the reply with the step-notice chip.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { createSidecarProvider, STEP_NOTICE_CHIP, type SidecarSessionApi } from "./sidecarProvider";
import type { ChatProvider, TurnActivityEvent } from "./harness";
import { store } from "../shell/store";

const NOTE = "Hermes wrote a step the app could not read, so it could not run that step. Nothing was changed by it, and Hermes was asked to try again.";
const ANSWER = "I could not list the folder yet; shall I try again?";

function api(): SidecarSessionApi {
  const page = {
    events: [
      { seq: 1, event: { type: "step_start", step: 1 } },
      { seq: 2, event: { type: "assistant_delta", step: 1, text: "Let's run ls first ..." } },
      { seq: 3, event: { type: "notice", step: 1, text: NOTE } },
      { seq: 4, event: { type: "step_start", step: 2 } },
      { seq: 5, event: { type: "final", content: ANSWER } },
      { seq: 6, event: { type: "done", outcome: "answered" } },
    ],
    lastSeq: 6,
    busy: false,
  };
  return { open: vi.fn(async () => "s1"), send: vi.fn(async () => undefined), events: vi.fn(async () => page), toolResult: vi.fn(async () => undefined), stop: vi.fn(async () => undefined) };
}

describe("HERMES-TOOLS-066 the loop's step notice", () => {
  it("reaches the caller as a step_notice and the turn still answers", async () => {
    const acts: TurnActivityEvent[] = [];
    const p = createSidecarProvider(api(), () => "p", () => []);
    const r = await p.send({
      messages: [{ role: "user", content: "list test-folder" }],
      callbacks: { onStatus: vi.fn(), onToken: vi.fn(), onToolCall: vi.fn(async () => ""), onActivity: (e) => acts.push(e) },
    });
    expect(acts).toContainEqual({ kind: "step_notice", step: 1, text: NOTE });
    expect(r.content).toBe(ANSWER);
  });

  describe("in the chat", () => {
    beforeEach(() => store.setState({ chatMsgs: [], chatStatus: "ready", chatThreadId: "t066-" + Math.random().toString(36).slice(2) }));
    afterEach(() => {
      store.provider = null;
      vi.restoreAllMocks();
    });
    it("the reply carries the step-notice chip once and the answer, never markup", async () => {
      store.provider = { ...createSidecarProvider(api(), () => "p", () => []), kind: "sidecar" } as ChatProvider;
      await store.sendChat("list test-folder");
      const m = store.state.chatMsgs.find((x) => x.who !== "You")!;
      expect(m.text).toContain(ANSWER);
      expect(m.text).not.toMatch(/tool_call|<call>/);
      expect(m.chips.filter((c) => c.label === STEP_NOTICE_CHIP)).toHaveLength(1);
    });
  });
});
