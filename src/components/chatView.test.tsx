// 0.6.4 (lane UX-DECLUTTER-064): the chat's Simple and Advanced views. Owner ask: the front matter
// on every reply should be optional, a simple and an advanced view of the same window on a toggle.
// Simple is the default. It hides each reply's model suffix, a finished run's step card, the
// Sources list and the status chips, and an agent session's routine activity rows. It always keeps
// a live run with Stop, refused or failed steps, approval cards and a file change's Undo. Advanced
// is the view as it was before 0.6.4. The choice is kept on this device.
//
// Data source (Rule 7): the chat view slice (src/components/chatView.ts, localStorage key
// citrate-core.v60.l4.chatview); the messages are fixture ChatMsgs built with the shipped run
// helpers (src/agent/runTimeline.ts), as in hermesChatBoard.test.tsx.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { AgentSessionPane } from "../agent/sessions/AgentSessionPane";
import { chipShownInSimple, setChatView } from "./chatView";
import { store } from "../shell/store";
import { freshState, type ChatMsg, type ChatProposal } from "../shell/state";
import { newRun, runDraft, runEnd, runThink, runToolEnd, runToolStart } from "../agent/runTimeline";
import { setEnvelopeForAuthority } from "../fl/authority";
import { agentUndo, resetAgentUndo } from "../shell/slices/agentUndo";
import type { AgentSession } from "../agent/sessions/sessionsModel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function liveRun() {
  let r = runThink(newRun(0), 0, 1);
  r = runToolStart(r, "c0", "node_status", 10, "core");
  r = runToolEnd(r, "c0", "node_status", "ok", '{"height":1204311}', 420);
  return runToolStart(r, "c1", "fl_round_plan", 500, "core");
}
function doneRun() {
  let r = liveRun();
  r = runToolEnd(r, "c1", "fl_round_plan", "ok", "no rounds", 3300);
  r = runDraft(r, 3400);
  return runEnd(r, "answered", 6000);
}
function refusedRun() {
  let r = liveRun();
  r = runToolEnd(r, "c1", "fl_round_plan", "denied", "declined: not allowed here", 3300);
  return runEnd(r, "answered", 6000);
}
const you = (text: string): ChatMsg => ({ id: "u1", who: "You", text, chips: [], streaming: false });
const agent = (patch: Partial<ChatMsg>): ChatMsg => ({ id: "a1", who: "Agent", text: "", chips: [], streaming: false, ...patch });
const proposal: ChatProposal = {
  id: "p1",
  kind: "worker_terms",
  terms: { floorSaltPerUnit: "1.20", hours: { start: "23:00", end: "07:00" }, weekdaysOnly: true, mainsOnly: true, dataClasses: [] },
  state: "pending",
};

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  localStorage.clear();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  store.setState({ ...freshState("p1"), chatMsgs: [], chatStatus: "ready", chatQueue: [], chatHermesDown: null });
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  setEnvelopeForAuthority(null);
  resetAgentUndo();
  setChatView("simple");
  vi.restoreAllMocks();
});
const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const qa = (id: string) => Array.from(host.querySelectorAll(`[data-testid="${id}"]`)) as HTMLElement[];
// Async so each call site reads the same; the render itself is synchronous.
async function renderChat() {
  act(() => root.render(<AgentChat store={store} s={store.state} />));
}

describe("0.6.4 Simple view (the default) hides per-reply detail", () => {
  it("simple_hides_model_suffix_finished_timeline_receipts_and_chips", async () => {
    store.setState({
      chatMsgs: [you("Network status"), agent({ text: "Your node is synced.", run: doneRun(), model: "Local 8B", chips: [{ label: "approved", status: "approved" }] })],
    });
    await renderChat();
    expect(q("msg-agent")?.textContent).toContain("Your node is synced.");
    expect(host.textContent).not.toContain("Local 8B");
    expect(q("run-timeline")).toBeNull();
    expect(q("run-toggle")).toBeNull();
    expect(q("run-receipts")).toBeNull();
    expect(q("msg-agent")?.textContent).not.toContain("approved");
    // The reply's actions stay.
    expect(q("msg-retry")).not.toBeNull();
  });

  it("advanced_shows_every_detail_as_before", async () => {
    setChatView("advanced");
    store.setState({
      chatMsgs: [you("Network status"), agent({ text: "Your node is synced.", run: doneRun(), model: "Local 8B", chips: [{ label: "approved", status: "approved" }] })],
    });
    await renderChat();
    expect(host.textContent).toContain("Agent · Local 8B");
    expect(q("run-timeline")?.textContent).toContain("Worked for 6.0 s");
    expect(q("run-toggle")).not.toBeNull();
    expect(qa("run-receipt").length).toBeGreaterThan(0);
    expect(q("msg-agent")?.textContent).toContain("approved");
  });

  it("switching_views_rerenders_the_same_messages", async () => {
    store.setState({ chatMsgs: [you("Network status"), agent({ text: "Your node is synced.", run: doneRun(), model: "Local 8B" })] });
    await renderChat();
    expect(q("run-timeline")).toBeNull();
    act(() => q("chat-view-switch")!.click());
    expect(q("run-timeline")).not.toBeNull();
    expect(host.textContent).toContain("Local 8B");
    act(() => q("chat-view-switch")!.click());
    expect(q("run-timeline")).toBeNull();
  });
});

describe("0.6.4 Simple view always keeps what needs the member", () => {
  it("a_live_run_shows_with_stop", async () => {
    store.setState({ chatStatus: "tool", chatMsgs: [you("Can this machine join group rounds?"), agent({ streaming: true, run: liveRun(), model: "Local 8B" })] });
    await renderChat();
    expect(qa("run-step").map((s) => s.dataset.state)).toEqual(["done", "done", "running"]);
    expect(q("run-stop")?.textContent).toBe("Stop · Esc");
  });

  it("refused_or_failed_steps_of_a_finished_run_stay_visible", async () => {
    store.setState({ chatMsgs: [you("Plan a round"), agent({ text: "I could not plan it.", run: refusedRun() })] });
    await renderChat();
    expect(qa("run-step").map((s) => s.dataset.state)).toEqual(["refused"]);
    expect(q("run-timeline")?.textContent).toContain("not allowed here");
    expect(q("run-timeline")?.getAttribute("data-view")).toBe("simple");
    // Only the refused step: not the quiet line, not the toggle, not the done steps.
    expect(q("run-summary")).toBeNull();
    expect(q("run-toggle")).toBeNull();
  });

  it("approval_cards_and_file_change_undo_stay", async () => {
    store.setState({ chatMsgs: [you("Set my terms"), agent({ text: "I drafted a policy.", proposal, run: doneRun() })] });
    act(() => agentUndo.set({ cards: [{ session: "s1", seq: 2, tool: "fs_edit", paths: ["/w/a.rs"], msgId: "a1", state: "applied", note: null }] }));
    await renderChat();
    expect(q("policy-proposal")).not.toBeNull();
    expect(q("proposal-confirm")).not.toBeNull();
    expect(q("file-change-card")).not.toBeNull();
    expect(q("file-change-undo")).not.toBeNull();
  });

  it("a_declined_chip_and_a_brief_chip_stay_while_confirmations_hide", async () => {
    store.setState({
      chatMsgs: [
        you("Deploy it"),
        agent({ text: "Deployed.", chips: [{ label: "fs.read ✓", status: "ok" }, { label: "contract.deploy · declined", status: "declined" }, { label: "check: build", status: "approved" }] }),
      ],
    });
    await renderChat();
    const chips = q("msg-chips")?.textContent ?? "";
    expect(chips).toContain("contract.deploy · declined");
    expect(chips).not.toContain("fs.read");
    expect(chips).not.toContain("check: build");
  });

  it("chip_rule_keeps_problems_and_brief_guidance", () => {
    expect(chipShownInSimple({ status: "declined" }, false)).toBe(true);
    expect(chipShownInSimple({ status: "expired" }, false)).toBe(true);
    expect(chipShownInSimple({ status: "failed" }, false)).toBe(true);
    expect(chipShownInSimple({ status: "error" }, false)).toBe(true);
    expect(chipShownInSimple({ status: "approved" }, false)).toBe(false);
    expect(chipShownInSimple({ status: "ok" }, false)).toBe(false);
    expect(chipShownInSimple({ status: "approved" }, true)).toBe(true);
  });

  it("a_failed_turn_still_says_what_failed", async () => {
    store.setState({ chatMsgs: [you("Network status"), agent({ text: "", error: "the model server stopped" })] });
    await renderChat();
    expect(q("chat-failure")).not.toBeNull();
  });
});

describe("0.6.4 Simple view in an agent session pane", () => {
  const session = (): AgentSession => ({
    id: "s1",
    runtimeId: "goose",
    harnessLabel: "Goose",
    title: "Goose",
    working: false,
    pendingApprovals: 0,
    error: null,
    unread: 0,
    msgs: [
      { id: "m1", role: "activity", text: "Goose works in a copy of your workspace." },
      { id: "m2", role: "user", text: "fix the test" },
      { id: "m3", role: "activity", text: "Using read file", routine: true },
      { id: "m4", role: "activity", text: "read file finished", routine: true },
      { id: "m5", role: "activity", text: "edit failed" },
      { id: "m6", role: "activity", text: "Not approved: shell" },
      { id: "m7", role: "agent", text: "Done." },
    ],
  });
  async function renderPane() {
    act(() => root.render(<AgentSessionPane session={session()} active />));
    return Array.from(host.querySelectorAll('[data-role="activity"]')).map((e) => e.textContent);
  }

  it("simple_hides_routine_activity_rows_and_keeps_failures_and_refusals", async () => {
    expect(await renderPane()).toEqual(["Goose works in a copy of your workspace.", "edit failed", "Not approved: shell"]);
    expect(host.textContent).toContain("Done.");
  });

  it("advanced_shows_every_activity_row", async () => {
    setChatView("advanced");
    expect(await renderPane()).toEqual(["Goose works in a copy of your workspace.", "Using read file", "read file finished", "edit failed", "Not approved: shell"]);
  });
});

// These load fresh copies of the slice module (a new app start); the component suites above use the
// copy imported at the top of the file.
describe("0.6.4 chat view slice", () => {
  it("defaults_to_simple_and_persists_the_choice_on_this_device", async () => {
    vi.resetModules();
    localStorage.clear();
    const v1 = await import("./chatView");
    expect(v1.chatView()).toBe("simple");
    v1.setChatView("advanced");
    expect(localStorage.getItem(v1.CHAT_VIEW_STORAGE_KEY)).toContain("advanced");
    // A fresh load (a new app start) reads the saved choice back.
    vi.resetModules();
    const v2 = await import("./chatView");
    expect(v2.chatView()).toBe("advanced");
    v2.setChatView("simple");
  });

  it("anything_but_a_saved_advanced_reads_as_simple", async () => {
    vi.resetModules();
    localStorage.setItem("citrate-core.v60.l4.chatview", JSON.stringify({ view: "everything" }));
    const v = await import("./chatView");
    expect(v.chatView()).toBe("simple");
    v.setChatView("bogus" as unknown as "advanced");
    expect(v.chatView()).toBe("simple");
  });
});
