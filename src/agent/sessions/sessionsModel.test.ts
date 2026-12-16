// 0.6.2 (A-04): the open-sessions model. Switching never closes; the bound is enforced and
// explained; an approval waiting is the status that wins; a reading position survives a switch.
import { describe, it, expect } from "vitest";
import {
  AT_BOTTOM_PX,
  MAIN_SESSION_ID,
  MAX_AGENT_SESSIONS,
  SESSION_BOUND_REASON,
  STATUS_LABEL,
  approvalsWaiting,
  backgroundApprovals,
  captureScroll,
  closeWarning,
  emptySessions,
  nextTitle,
  openBlocked,
  restoreScroll,
  statusOf,
  withActive,
  withClosed,
  withOpened,
  withSession,
  type SessionsState,
} from "./sessionsModel";

function opened(n: number, runtime = "goose", label = "goose"): SessionsState {
  let st = emptySessions();
  for (let i = 0; i < n; i++) st = withOpened(st, runtime, label).state;
  return st;
}

describe("open agent sessions: the model (A-04)", () => {
  it("starts on the main chat with no sessions", () => {
    expect(emptySessions()).toEqual({ sessions: [], activeId: MAIN_SESSION_ID, seq: 0 });
  });

  it("opening a session shows it and keeps the others", () => {
    const a = withOpened(emptySessions(), "goose", "goose");
    const b = withOpened(a.state, "codex", "Codex");
    expect(b.state.sessions.map((s) => s.title)).toEqual(["goose", "Codex"]);
    expect(b.state.activeId).toBe(b.id);
    expect(a.id).not.toBe(b.id);
  });

  it("a second session of the same agent is numbered", () => {
    const st = opened(3);
    expect(st.sessions.map((s) => s.title)).toEqual(["goose", "goose 2", "goose 3"]);
    // A closed number is reused; an id never is.
    const closed = withClosed(st, st.sessions[1].id);
    expect(nextTitle(closed, "goose", "goose")).toBe("goose 2");
    const again = withOpened(closed, "goose", "goose");
    expect(st.sessions.map((s) => s.id)).not.toContain(again.id);
  });

  it("is bounded, and the refusal says why", () => {
    const full = opened(MAX_AGENT_SESSIONS);
    expect(openBlocked(opened(MAX_AGENT_SESSIONS - 1))).toBeNull();
    expect(openBlocked(full)).toBe(SESSION_BOUND_REASON);
    expect(SESSION_BOUND_REASON).toContain(`Up to ${MAX_AGENT_SESSIONS} agent sessions`);
    expect(SESSION_BOUND_REASON).toContain("its own agent process");
    const refused = withOpened(full, "goose", "goose");
    expect(refused.id).toBeNull();
    expect(refused.state).toBe(full);
  });

  it("switching closes nothing and clears only the shown session's unread count", () => {
    let st = opened(2);
    const [a, b] = st.sessions.map((s) => s.id);
    st = withSession(st, a, (s) => ({ ...s, unread: 2 }));
    st = withSession(st, b, (s) => ({ ...s, unread: 1 }));
    const onMain = withActive(st, MAIN_SESSION_ID);
    expect(onMain.sessions.length).toBe(2);
    const onA = withActive(onMain, a);
    expect(onA.activeId).toBe(a);
    expect(onA.sessions.map((s) => s.unread)).toEqual([0, 1]);
    expect(withActive(onA, "nope")).toBe(onA);
  });

  it("closing the shown session shows the main chat; closing another keeps the view", () => {
    const st = opened(2);
    const [a, b] = st.sessions.map((s) => s.id);
    expect(withClosed(st, b).activeId).toBe(MAIN_SESSION_ID);
    expect(withClosed(st, a).activeId).toBe(b);
    expect(withClosed(st, "nope")).toBe(st);
  });

  it("a late change for a closed session is dropped", () => {
    const st = opened(1);
    expect(withSession(st, "gone", (s) => ({ ...s, working: true }))).toBe(st);
  });

  it("an approval waiting wins over working, working over an old error", () => {
    expect(statusOf({ working: false, pendingApprovals: 0, error: null })).toBe("idle");
    expect(statusOf({ working: true, pendingApprovals: 0, error: "x" })).toBe("working");
    expect(statusOf({ working: true, pendingApprovals: 1, error: null })).toBe("approval");
    expect(statusOf({ working: false, pendingApprovals: 0, error: "x" })).toBe("error");
    expect(STATUS_LABEL.approval).toBe("Waiting for your approval");
  });

  it("counts approvals across sessions and names the ones in the background", () => {
    let st = opened(3);
    const [a, b, c] = st.sessions.map((s) => s.id);
    st = withSession(st, a, (s) => ({ ...s, pendingApprovals: 2 }));
    st = withSession(st, c, (s) => ({ ...s, pendingApprovals: 1 }));
    expect(approvalsWaiting(st)).toBe(3);
    // c is the shown session (opened last): only a is in the background.
    expect(backgroundApprovals(st).map((s) => s.id)).toEqual([a]);
    expect(backgroundApprovals(withActive(st, b)).map((s) => s.id)).toEqual([a, c]);
  });

  it("the close confirm says what closing does, including a stopped reply and declined approvals", () => {
    const s = opened(1).sessions[0];
    expect(closeWarning(s)).toContain("Close goose?");
    expect(closeWarning(s)).toContain("This conversation is not kept.");
    expect(closeWarning({ ...s, working: true })).toContain("The reply in progress is stopped.");
    expect(closeWarning({ ...s, pendingApprovals: 1 })).toContain("Its waiting approval is declined.");
    expect(closeWarning({ ...s, pendingApprovals: 3 })).toContain("Its 3 waiting approvals are declined.");
  });

  it("a reading position is kept exactly; a view at the bottom returns to the newest message", () => {
    const reading = captureScroll({ scrollTop: 120, scrollHeight: 1000, clientHeight: 300 });
    expect(reading).toEqual({ top: 120, atBottom: false });
    const el = { scrollTop: 0, scrollHeight: 1400 };
    restoreScroll(el, reading);
    expect(el.scrollTop).toBe(120);
    const bottom = captureScroll({ scrollTop: 700 - AT_BOTTOM_PX, scrollHeight: 1000, clientHeight: 300 });
    expect(bottom.atBottom).toBe(true);
    // New messages arrived while it was hidden: it opens at the new bottom, not the old offset.
    restoreScroll(el, bottom);
    expect(el.scrollTop).toBe(1400);
    restoreScroll(el, undefined);
    expect(el.scrollTop).toBe(1400);
  });
});
