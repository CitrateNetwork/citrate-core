// 0.6.2 (A-04): several agent sessions run at once, each on its own core session. A request for
// approval from a session the member is not looking at is counted and announced, is never answered
// for the member, and is refused (not lost) when its session closes.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import type { AgentPermissionAsk } from "../harness";
import { AcpReplay } from "./fixtures/acpSessionReplay";
import { MAIN_SESSION_ID, MAX_AGENT_SESSIONS, SESSION_BOUND_REASON, statusOf } from "./sessionsModel";
import {
  activityLine,
  activityRoutine,
  agentSessions,
  closeAgentSession,
  closeAllAgentSessions,
  configureAgentSessions,
  draftOf,
  openAgentSession,
  resetAgentSessions,
  sendInSession,
  setChatShown,
  setDraft,
  showSession,
  stopSession,
} from "./sessionsRuntime";

const goose = { id: "goose", label: "goose", runnable: true, reason: null };
const codex = { id: "codex", label: "Codex", runnable: true, reason: null };

interface Pending {
  ask: AgentPermissionAsk;
  answer: (allow: boolean) => void;
}

let api: AcpReplay;
let notices: string[];
let cards: Pending[];
let cloud: boolean;

beforeEach(() => {
  resetAgentSessions();
  api = new AcpReplay();
  notices = [];
  cards = [];
  cloud = false;
  configureAgentSessions({
    api,
    systemPrompt: () => "system",
    cloud: () => cloud,
    // The approval card: answered only by the test (the member), or withdrawn with its session.
    approve: (ask, signal) =>
      new Promise<boolean>((res) => {
        cards.push({ ask, answer: res });
        signal.addEventListener("abort", () => res(false), { once: true });
      }),
    notify: (t) => notices.push(t),
  });
});

afterEach(() => resetAgentSessions());

const open = (row = goose) => {
  const r = openAgentSession(row);
  if (!r.ok) throw new Error(r.why);
  return r.id;
};
const get = (id: string) => agentSessions.get().sessions.find((s) => s.id === id)!;
const textOf = (id: string) =>
  get(id)
    .msgs.filter((m) => m.role === "agent")
    .map((m) => m.text)
    .join("|");

describe("agent sessions runtime (A-04)", () => {
  it("opens a session per pick; core starts the agent only with the first message", async () => {
    const a = open();
    expect(agentSessions.get().activeId).toBe(a);
    expect(api.opened).toEqual([]);
    const sent = sendInSession(a, "hello");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["hello"]));
    api.say(api.id(1), "hi there");
    api.finish(api.id(1));
    expect(await sent).toBe(true);
    expect(textOf(a)).toBe("hi there");
    expect(get(a).working).toBe(false);
    // Where it works is said once, from core's own answer.
    expect(get(a).msgs.some((m) => m.role === "activity" && m.text.includes("works in its own worktree on citrate/core-1"))).toBe(true);
  });

  it("runs two sessions at once, each on its own core session, and neither closes on a switch", async () => {
    const a = open(goose);
    const b = open(codex);
    const pa = sendInSession(a, "one");
    const pb = sendInSession(b, "two");
    await vi.waitFor(() => expect(api.opened.length).toBe(2));
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts.length + api.core(api.id(2)).prompts.length).toBe(2));
    const coreOf = (runtime: string) => api.opened.find((id) => api.core(id).runtimeId === runtime)!;
    expect(get(a).working && get(b).working).toBe(true);
    api.say(coreOf("goose"), "from goose");
    api.say(coreOf("codex"), "from codex");
    await vi.waitFor(() => expect(textOf(a)).toBe("from goose"));
    await vi.waitFor(() => expect(textOf(b)).toBe("from codex"));
    showSession(MAIN_SESSION_ID);
    showSession(a);
    expect(api.closed).toEqual([]);
    expect(api.cancelled).toEqual([]);
    api.finish(coreOf("goose"));
    await pa;
    expect(statusOf(get(a))).toBe("idle");
    expect(statusOf(get(b))).toBe("working");
    api.finish(coreOf("codex"));
    await pb;
    // b finished while the member was looking at a: one unread reply and a notice.
    expect(get(b).unread).toBe(1);
    expect(notices).toContain("Codex answered.");
    showSession(b);
    expect(get(b).unread).toBe(0);
  });

  it("the member away from the chat, with this session's tab still active, is told and the reply counts as unread (review 1782 item 7)", async () => {
    const a = open(goose);
    expect(agentSessions.get().activeId).toBe(a);
    // The member goes to another place of the app (the chat surface is not on screen).
    setChatShown(false);
    const pa = sendInSession(a, "edit");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    api.ask(api.id(1), "card-7");
    await vi.waitFor(() => expect(cards.length).toBe(1));
    expect(notices).toContain("goose is waiting for your approval.");
    cards[0].answer(true);
    await vi.waitFor(() => expect(api.decided).toEqual([["card-7", true]]));
    api.say(api.id(1), "done");
    api.finish(api.id(1));
    await pa;
    expect(get(a).unread).toBe(1);
    expect(notices).toContain("goose answered.");
    // Back on the chat with the same tab active: the reply is read.
    setChatShown(true);
    expect(get(a).unread).toBe(0);
  });

  it("an approval from a background session is counted and announced, and never answered for the member", async () => {
    const a = open(goose);
    open(codex); // the member is now looking at Codex
    const pa = sendInSession(a, "edit the file");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    api.ask(api.id(1), "card-1");
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(1));
    expect(statusOf(get(a))).toBe("approval");
    expect(notices).toContain("goose is waiting for your approval.");
    expect(cards.length).toBe(1);
    expect(cards[0].ask).toMatchObject({ cardId: "card-1", toolKind: "edit", agent: "goose", harness: "goose" });
    // Time passes and other sessions work: core is told nothing until the member answers.
    await new Promise((r) => setTimeout(r, 40));
    expect(api.decided).toEqual([]);
    cards[0].answer(true);
    await vi.waitFor(() => expect(api.decided).toEqual([["card-1", true]]));
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(0));
    expect(statusOf(get(a))).toBe("working");
    api.finish(api.id(1));
    await pa;
  });

  it("only an explicit approval allows: a declined card is sent to core as a refusal", async () => {
    const a = open();
    const pa = sendInSession(a, "run it");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    api.ask(api.id(1), "card-9", "rm -rf build", "execute");
    await vi.waitFor(() => expect(cards.length).toBe(1));
    // The member is looking at this session: no extra notice, the card itself is the ask.
    expect(notices).toEqual([]);
    cards[0].answer(false);
    await vi.waitFor(() => expect(api.decided).toEqual([["card-9", false]]));
    api.finish(api.id(1));
    await pa;
    expect(get(a).msgs.some((m) => m.text === "Not approved: rm -rf build")).toBe(true);
  });

  it("closing a session with an approval waiting withdraws the card as a refusal and closes the core session", async () => {
    const a = open();
    const pa = sendInSession(a, "edit");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    api.ask(api.id(1), "card-2");
    await vi.waitFor(() => expect(cards.length).toBe(1));
    closeAgentSession(a);
    await pa;
    await vi.waitFor(() => expect(api.decided).toEqual([["card-2", false]]));
    expect(api.cancelled).toEqual([api.id(1)]);
    expect(api.closed).toEqual([api.id(1)]);
    expect(agentSessions.get().sessions).toEqual([]);
    expect(agentSessions.get().activeId).toBe(MAIN_SESSION_ID);
  });

  it("a card still waiting when its turn ends is withdrawn and the count returns to zero", async () => {
    const a = open(goose);
    open(codex); // the member is looking at Codex: the count is what tells them goose waits
    const pa = sendInSession(a, "edit");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    api.ask(api.id(1), "card-3");
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(1));
    // The turn ends with the card unanswered (the agent finished, or core's card expired).
    api.finish(api.id(1));
    await pa;
    expect(get(a).pendingApprovals).toBe(0);
    expect(statusOf(get(a))).toBe("idle");
    expect(agentSessions.get().sessions.every((x) => x.pendingApprovals === 0)).toBe(true);
    // The card was withdrawn (a refusal), not left for the member to answer.
    await vi.waitFor(() => expect(api.decided).toEqual([["card-3", false]]));
    cards[0].answer(true);
    await new Promise((r) => setTimeout(r, 10));
    expect(api.decided).toEqual([["card-3", false]]);
  });

  it("a card waiting when the turn fails or is stopped is withdrawn too", async () => {
    const a = open(goose);
    const pa = sendInSession(a, "go");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    api.ask(api.id(1), "card-4");
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(1));
    api.emit(api.id(1), "error", { message: "the agent exited" });
    api.core(api.id(1)).answer?.({ stopReason: "end_turn" });
    await pa;
    expect(get(a).pendingApprovals).toBe(0);
    expect(statusOf(get(a))).toBe("error");

    const again = sendInSession(a, "again");
    await vi.waitFor(() => expect(api.opened.length).toBe(2));
    await vi.waitFor(() => expect(api.core(api.id(2)).prompts).toEqual(["again"]));
    api.ask(api.id(2), "card-5");
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(1));
    stopSession(a);
    await again;
    expect(get(a).pendingApprovals).toBe(0);
    expect(get(a).working).toBe(false);
  });

  it("a withdrawn card from an ended turn does not change the next turn's count", async () => {
    const slow: Pending[] = [];
    // A card that answers only when the test says so, even after it is withdrawn.
    configureAgentSessions({
      api,
      systemPrompt: () => "system",
      cloud: () => false,
      approve: (ask) => new Promise<boolean>((res) => slow.push({ ask, answer: res })),
      notify: () => undefined,
    });
    const a = open(goose);
    const p1 = sendInSession(a, "one");
    await vi.waitFor(() => expect(api.opened.length).toBe(1));
    api.ask(api.id(1), "card-6");
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(1));
    api.finish(api.id(1));
    await p1;
    expect(get(a).pendingApprovals).toBe(0);
    const p2 = sendInSession(a, "two");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["one", "two"]));
    api.ask(api.id(1), "card-7");
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(1));
    // The first turn's card settles late: the second turn's card is still waiting.
    slow[0].answer(false);
    await new Promise((r) => setTimeout(r, 10));
    expect(get(a).pendingApprovals).toBe(1);
    slow[1].answer(false);
    await vi.waitFor(() => expect(get(a).pendingApprovals).toBe(0));
    api.finish(api.id(1));
    await p2;
  });

  it("Stop ends the turn and keeps the session open for the next message", async () => {
    const a = open();
    const pa = sendInSession(a, "long task");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts.length).toBe(1));
    api.say(api.id(1), "partial");
    await vi.waitFor(() => expect(textOf(a)).toBe("partial"));
    stopSession(a);
    await pa;
    expect(api.cancelled).toEqual([api.id(1)]);
    expect(api.closed).toEqual([]);
    expect(get(a).working).toBe(false);
    expect(get(a).msgs[get(a).msgs.length - 1].text).toBe("Stopped by you.");
    const again = sendInSession(a, "next");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["long task", "next"]));
    api.finish(api.id(1));
    await again;
    // The same core session answered both turns.
    expect(api.opened.length).toBe(1);
  });

  it("one turn at a time per session; an empty message is not sent", async () => {
    const a = open();
    expect(await sendInSession(a, "   ")).toBe(false);
    const pa = sendInSession(a, "first");
    expect(await sendInSession(a, "second")).toBe(false);
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["first"]));
    api.finish(api.id(1));
    await pa;
  });

  it("a failed turn shows core's reason and the session can be used again", async () => {
    const a = open();
    const pa = sendInSession(a, "go");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts.length).toBe(1));
    api.emit(api.id(1), "error", { message: "the model route was refused" });
    api.core(api.id(1)).answer?.({ stopReason: "end_turn" });
    await pa;
    expect(statusOf(get(a))).toBe("error");
    expect(get(a).error).toContain("the model route was refused");
    expect(get(a).msgs.every((m) => m.role !== "agent")).toBe(true);
  });

  it("is bounded: the next open is refused with the reason, and a close frees a place", () => {
    const ids = Array.from({ length: MAX_AGENT_SESSIONS }, () => open());
    const refused = openAgentSession(goose);
    expect(refused).toEqual({ ok: false, why: SESSION_BOUND_REASON });
    closeAgentSession(ids[0]);
    expect(openAgentSession(goose).ok).toBe(true);
  });

  it("refuses Hermes (the main chat in this build) and an agent core does not run", () => {
    expect(openAgentSession({ id: "hermes", label: "Hermes", runnable: true, reason: null })).toEqual({
      ok: false,
      why: "Hermes is the main chat in this build. Start a new Hermes chat there.",
    });
    const no = openAgentSession({ id: "goose", label: "goose", runnable: false, reason: "goose: not on Windows yet (sandbox)" });
    expect(no).toEqual({ ok: false, why: "goose: not on Windows yet (sandbox)" });
    expect(agentSessions.get().sessions).toEqual([]);
  });

  it("a session uses the member's model route at the time it opens", async () => {
    cloud = true;
    const a = open();
    const pa = sendInSession(a, "hi");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["hi"]));
    expect(api.cloudAsked).toEqual([true]);
    api.finish(api.id(1));
    await pa;
  });

  it("keeps each session's unsent text apart and forgets it with the session", () => {
    const a = open(goose);
    const b = open(codex);
    setDraft(a, "for goose");
    setDraft(b, "for codex");
    expect([draftOf(a), draftOf(b)]).toEqual(["for goose", "for codex"]);
    closeAgentSession(a);
    expect(draftOf(a)).toBe("");
    expect(draftOf(b)).toBe("for codex");
  });

  it("closing every session (sign-out) releases each core session that was started", async () => {
    const a = open(goose);
    open(codex);
    const pa = sendInSession(a, "hi");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["hi"]));
    closeAllAgentSessions();
    await pa;
    expect(api.cancelled).toEqual([api.id(1)]);
    expect(api.closed).toEqual([api.id(1)]);
    expect(agentSessions.get()).toMatchObject({ sessions: [], activeId: MAIN_SESSION_ID });
  });

  it("a session closed while core is still starting its agent leaves no core session open and sends no prompt", async () => {
    const a = open(goose);
    const pa = sendInSession(a, "hi");
    // Core has been asked to start the agent; its answer has not arrived yet.
    expect(api.opened.length).toBe(1);
    closeAgentSession(a);
    await pa;
    expect(api.closed).toEqual([api.id(1)]);
    expect(api.core(api.id(1)).prompts).toEqual([]);
  });

  it("names activity in plain lines and shows nothing for events with no meaning to the member", () => {
    expect(activityLine({ kind: "tool_start", callId: "c", tool: "read file", host: "sidecar" })).toBe("Using read file");
    expect(activityLine({ kind: "tool_output", callId: "c", tool: "read file", status: "failed", content: "" })).toBe("read file failed");
    expect(activityLine({ kind: "approval", callId: "c", tool: "edit", state: "approved" })).toBe("You approved: edit");
    expect(activityLine({ kind: "plan", steps: [] })).toBeNull();
    expect(activityLine({ kind: "page", at: 1 })).toBeNull();
  });

  // 0.6.4 (UX-DECLUTTER-064): the chat's Simple view hides routine rows only; anything that went
  // wrong, was refused or is a notice is never routine.
  it("marks only routine activity as routine: failures, refusals and notices always show", () => {
    expect(activityRoutine({ kind: "tool_start", callId: "c", tool: "read file", host: "sidecar" })).toBe(true);
    expect(activityRoutine({ kind: "tool_start", callId: "c", tool: "shell", host: "refused" })).toBe(false);
    expect(activityRoutine({ kind: "tool_output", callId: "c", tool: "read file", status: "ok", content: "" })).toBe(true);
    expect(activityRoutine({ kind: "tool_output", callId: "c", tool: "read file", status: "failed", content: "" })).toBe(false);
    expect(activityRoutine({ kind: "approval", callId: "c", tool: "edit", state: "pending" })).toBe(true);
    expect(activityRoutine({ kind: "approval", callId: "c", tool: "edit", state: "approved" })).toBe(true);
    expect(activityRoutine({ kind: "approval", callId: "c", tool: "edit", state: "declined" })).toBe(false);
    expect(activityRoutine({ kind: "approval", callId: "c", tool: "edit", state: "failed" })).toBe(false);
    expect(activityRoutine({ kind: "plan", steps: ["a"] })).toBe(true);
    expect(activityRoutine({ kind: "notice", text: "The agent restarted." })).toBe(false);
  });
});
