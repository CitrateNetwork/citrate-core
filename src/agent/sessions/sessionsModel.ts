// =====================================================================
// citrate-core: open agent sessions, the pure model (0.6.2; inventory row A-04).
//
// Core's ACP host runs many agent sessions at once (one agent process, one model route and one
// worktree each). Until now the app held one chat and closed the old session on a switch. This
// model is the list the session switcher shows: the main chat (the store's conversation, Hermes by
// default) plus the agent sessions the member opened beside it. Each session keeps its own
// transcript, status and count of approvals waiting; switching never closes one.
//
// Pure: no store, no bridge, no React. The runtime that drives the sessions is sessionsRuntime.ts.
//
// Data source (Rule 7): none of its own. Transcripts and statuses are written by the runtime from
// core's per-session event log (agent_session_events, through src/agent/acpProvider.ts).
// =====================================================================

/** The id of the main chat in the switcher (the store's conversation). Never an ACP session id. */
export const MAIN_SESSION_ID = "main";

/**
 * How many agent sessions can be open beside the main chat. Each open session is its own agent
 * process with its own copy of the member's workspace on this computer, and all of them share one
 * model, so past a few they wait on each other and only use memory. Core's own ceiling (64 gateway
 * sessions) is far higher and guards core; this bound is the member-facing one.
 */
export const MAX_AGENT_SESSIONS = 4;

/** Said wherever the bound is reached or explained. */
export const SESSION_BOUND_REASON =
  `Up to ${MAX_AGENT_SESSIONS} agent sessions can be open beside the main chat. Each one is its own agent process with its own copy of your workspace on this computer, and they all share one model, so more of them would wait on each other.`;

export type SessionStatus = "idle" | "working" | "approval" | "error";

/** The words shown for a status (and read by a screen reader). */
export const STATUS_LABEL: Record<SessionStatus, string> = {
  idle: "Idle",
  working: "Working",
  approval: "Waiting for your approval",
  error: "Stopped with an error",
};

export type SessionMsgRole = "user" | "agent" | "activity";

export interface SessionMsg {
  id: string;
  role: SessionMsgRole;
  text: string;
  /** An agent message still being written. */
  streaming?: boolean;
  /** An activity row that only narrates a routine step (a tool started or finished, an approval
   *  asked or given, a plan). The chat's Simple view hides these (0.6.4, src/components/chatView.ts);
   *  a failure, a refusal, a notice and the session's own lines are never routine. */
  routine?: boolean;
}

export interface AgentSession {
  /** Local id (never core's session id, which exists only after the first message). */
  id: string;
  /** The agents-lock id of the harness (goose, codex). */
  runtimeId: string;
  /** Core's label for the harness. */
  harnessLabel: string;
  /** What the switcher shows: the label, numbered when the member has more than one ("goose 2"). */
  title: string;
  msgs: SessionMsg[];
  /** A turn is running. */
  working: boolean;
  /** Approval cards of this session waiting for the member's answer. */
  pendingApprovals: number;
  /** The last turn failed; cleared by the next send. */
  error: string | null;
  /** Agent replies that finished while the member was looking at another session. */
  unread: number;
}

export interface SessionsState {
  sessions: AgentSession[];
  /** MAIN_SESSION_ID or the id of an open agent session. */
  activeId: string;
  /** Counts ids handed out (never reused, so a closed session's id cannot name a new one). */
  seq: number;
}

export function emptySessions(): SessionsState {
  return { sessions: [], activeId: MAIN_SESSION_ID, seq: 0 };
}

/** A session's status. An approval waiting wins over working: it is what needs the member. */
export function statusOf(s: Pick<AgentSession, "working" | "pendingApprovals" | "error">): SessionStatus {
  if (s.pendingApprovals > 0) return "approval";
  if (s.working) return "working";
  if (s.error) return "error";
  return "idle";
}

/** Why another session cannot be opened, or null. */
export function openBlocked(state: SessionsState): string | null {
  return state.sessions.length >= MAX_AGENT_SESSIONS ? SESSION_BOUND_REASON : null;
}

/** The title of a new session of `label`: the label, or "label N" when one is already open. */
export function nextTitle(state: SessionsState, runtimeId: string, label: string): string {
  const taken = new Set(state.sessions.filter((s) => s.runtimeId === runtimeId).map((s) => s.title));
  if (!taken.has(label)) return label;
  for (let n = 2; ; n++) {
    const t = `${label} ${n}`;
    if (!taken.has(t)) return t;
  }
}

/** Open a session and make it the active one. Refused (state unchanged, `id` null) at the bound. */
export function withOpened(state: SessionsState, runtimeId: string, harnessLabel: string): { state: SessionsState; id: string | null } {
  if (openBlocked(state)) return { state, id: null };
  const seq = state.seq + 1;
  const id = `a${seq}`;
  const session: AgentSession = {
    id,
    runtimeId,
    harnessLabel,
    title: nextTitle(state, runtimeId, harnessLabel),
    msgs: [],
    working: false,
    pendingApprovals: 0,
    error: null,
    unread: 0,
  };
  return { state: { sessions: state.sessions.concat([session]), activeId: id, seq }, id };
}

/** Remove a session. Closing the active one shows the main chat. */
export function withClosed(state: SessionsState, id: string): SessionsState {
  if (!state.sessions.some((s) => s.id === id)) return state;
  return { ...state, sessions: state.sessions.filter((s) => s.id !== id), activeId: state.activeId === id ? MAIN_SESSION_ID : state.activeId };
}

/** Show a session (or the main chat). An unknown id changes nothing; nothing is closed. */
export function withActive(state: SessionsState, id: string): SessionsState {
  if (id !== MAIN_SESSION_ID && !state.sessions.some((s) => s.id === id)) return state;
  if (state.activeId === id) return state;
  return { ...state, activeId: id, sessions: state.sessions.map((s) => (s.id === id && s.unread ? { ...s, unread: 0 } : s)) };
}

/** Change one session; an unknown id changes nothing (a closed session's late event is dropped). */
export function withSession(state: SessionsState, id: string, f: (s: AgentSession) => AgentSession): SessionsState {
  let hit = false;
  const sessions = state.sessions.map((s) => {
    if (s.id !== id) return s;
    hit = true;
    return f(s);
  });
  return hit ? { ...state, sessions } : state;
}

/** Approval cards waiting across every open agent session. */
export function approvalsWaiting(state: SessionsState): number {
  return state.sessions.reduce((n, s) => n + s.pendingApprovals, 0);
}

/** The sessions with an approval waiting that the member is not looking at. */
export function backgroundApprovals(state: SessionsState): AgentSession[] {
  return state.sessions.filter((s) => s.pendingApprovals > 0 && s.id !== state.activeId);
}

/** What closing a session does, said on the confirm (never closes silently). */
export function closeWarning(s: AgentSession): string {
  const parts = [`Close ${s.title}? Its agent stops and its copy of your workspace is closed. This conversation is not kept.`];
  if (s.working) parts.push("The reply in progress is stopped.");
  if (s.pendingApprovals > 0) parts.push(s.pendingApprovals === 1 ? "Its waiting approval is declined." : `Its ${s.pendingApprovals} waiting approvals are declined.`);
  return parts.join(" ");
}

export interface SavedScroll {
  top: number;
  /** The view was at the newest message. */
  atBottom: boolean;
}

/** The slack under which a view counts as "at the newest message". */
export const AT_BOTTOM_PX = 48;

/** A scroll position worth keeping: where the member was, and whether that was the bottom. */
export function captureScroll(el: { scrollTop: number; scrollHeight: number; clientHeight: number }): SavedScroll {
  return { top: el.scrollTop, atBottom: el.scrollHeight - el.scrollTop - el.clientHeight <= AT_BOTTOM_PX };
}

/** Put a view back: at the newest message when it was there (new ones may have arrived), or at
 *  the exact place the member was reading. No saved position opens at the newest message. */
export function restoreScroll(el: { scrollTop: number; scrollHeight: number }, saved: SavedScroll | undefined): void {
  el.scrollTop = !saved || saved.atBottom ? el.scrollHeight : saved.top;
}
