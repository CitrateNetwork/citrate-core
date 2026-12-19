// =====================================================================
// citrate-core: open agent sessions, the runtime (0.6.2; inventory row A-04).
//
// Drives the sessions of sessionsModel.ts: opens one per agent the member picks, runs each turn on
// that session's own ACP provider (src/agent/acpProvider.ts, so its own core session, agent
// process, model route and worktree), and keeps running a session's turn while the member looks at
// another. The slice and the providers live at module level, so a session also survives leaving
// the Chat tab.
//
// Human in control: an agent's permission request reaches the member on the same approval card as
// in the main chat (`approve`, the Signature Ceremony's chainless card). A request from a session
// the member is not looking at also raises that session's count (the switcher badge, the Chat tab
// badge and an inbox item) and a notice. A card lives as long as the turn that raised it: when the
// turn ends (it finished, failed or was stopped) or the session closes, a card still waiting is
// withdrawn and the count goes back down. Only the member's explicit approval allows it: a closed
// session, a stopped or ended turn or a withdrawn card is a refusal, and core is told so. Nothing
// here approves on the member's behalf.
//
// These sessions run goose and Codex. Hermes is refused over ACP in this build (core's
// HERMES_ACP_PARITY is off), so Hermes stays the main chat, on its own service, one conversation
// at a time. External agents get no chat tools (core refuses them), so a `core_tool_call` never
// arrives here; if one did, it is answered as declined.
//
// Data source (Rule 7): core's agent_session_* commands through the injected `api` (bridge.acp in
// the app); the harness rows are core's agent_runtimes_list.
// =====================================================================
import { createSlice } from "../../shell/slices/createSlice";
import { createAcpProvider, type AcpOpened, type AcpSessionApi } from "../acpProvider";
import { TurnStopped, type AgentPermissionAsk, type ChatProvider, type TurnActivityEvent } from "../harness";
import {
  MAIN_SESSION_ID,
  emptySessions,
  openBlocked,
  withActive,
  withClosed,
  withOpened,
  withSession,
  type AgentSession,
  type SavedScroll,
  type SessionMsg,
  type SessionsState,
} from "./sessionsModel";

/** What the runtime needs from the app. Injected, so tests drive it with a real event sequence. */
export interface SessionsDeps {
  api: AcpSessionApi;
  /** The system prompt for a new session. */
  systemPrompt: () => string;
  /** The member's cloud model through core's proxy (true) or core's local model (false). Core
   *  refuses a cloud session while remote sends are not allowed. */
  cloud: () => boolean;
  /** Put the request on the member's approval card; true only on an explicit approval. The card
   *  is withdrawn (and answers false) when `signal` aborts: when its turn ends or its session
   *  closes. */
  approve: (ask: AgentPermissionAsk, signal: AbortSignal) => Promise<boolean>;
  /** A short notice inside the app (store.toast). */
  notify: (text: string) => void;
}

export interface HarnessChoice {
  id: string;
  label: string;
  runnable: boolean;
  reason: string | null;
}

export const agentSessions = createSlice<SessionsState>(emptySessions());

interface Live {
  provider: ChatProvider;
  /** Aborted when the session closes: withdraws its cards and stops its turn. */
  life: AbortController;
  /** The running turn's Stop. */
  turn: AbortController | null;
}

const live = new Map<string, Live>();
const drafts = new Map<string, string>();
const scrolls = new Map<string, SavedScroll>();
let deps: SessionsDeps | null = null;
let msgSeq = 0;
/** Whether the chat surface (the switcher and the panes) is on screen. The host sets it on mount
 *  and unmount; a session whose tab is active is still "away" while the member is elsewhere in the
 *  app. True until a host says otherwise (sessions open only from a mounted host). */
let chatShown = true;

/** The host says whether the chat surface is on screen. Shown again: the active session's replies
 *  are read, so its unread count clears. */
export function setChatShown(shown: boolean): void {
  chatShown = shown;
  if (!shown) return;
  const st = agentSessions.get();
  if (st.sessions.some((x) => x.id === st.activeId && x.unread)) agentSessions.set(withSession(st, st.activeId, (x) => ({ ...x, unread: 0 })));
}

/** Away from a session: another tab is active, or the chat surface is not on screen. */
const awayFrom = (id: string) => !chatShown || agentSessions.get().activeId !== id;

/** Wire the runtime to the app (the Chat surface does this once it mounts). */
export function configureAgentSessions(d: SessionsDeps): void {
  deps = d;
}

const patch = (id: string, f: (s: AgentSession) => AgentSession) => agentSessions.set((st) => withSession(st, id, f));
const sessionOf = (id: string) => agentSessions.get().sessions.find((s) => s.id === id);
const say = (id: string, text: string) =>
  patch(id, (s) => ({ ...s, msgs: s.msgs.concat([{ id: `m${++msgSeq}`, role: "activity", text }]) }));

/** Where a session that just opened works, in one line (the member's own agent name is not used:
 *  the session's title names it). */
export function openedLine(title: string, o: AcpOpened): string {
  const where = o.branch ? `its own worktree on ${o.branch}` : o.workReason ? `${o.workPath} (${o.workReason})` : o.workPath;
  const line = `${title} runs on the ${o.cloud ? "cloud" : "local"} model ${o.model} and works in ${where}.`;
  // 0.6.4: core's line on why the agent starts read-only, shown as-is.
  return o.notice ? `${line} ${o.notice}` : line;
}

/** One activity event as a transcript line, or null for events that are not shown. */
export function activityLine(ev: TurnActivityEvent): string | null {
  switch (ev.kind) {
    case "tool_start":
      return `Using ${ev.tool}`;
    case "tool_output":
      return ev.status === "failed" ? `${ev.tool} failed` : `${ev.tool} finished`;
    case "approval":
      if (ev.state === "pending") return `Asked for your approval: ${ev.tool}`;
      if (ev.state === "approved") return `You approved: ${ev.tool}`;
      if (ev.state === "declined") return `Not approved: ${ev.tool}`;
      return `The approval could not be recorded: ${ev.tool}`;
    case "notice":
      return ev.text;
    case "plan":
      return ev.steps.length ? `Plan: ${ev.steps.join("; ")}` : null;
    default:
      return null;
  }
}

/** Whether an activity event's line only narrates a routine step, hidden in the chat's Simple view
 *  (0.6.4). A refused or failed tool, a declined or unrecorded approval and a notice always show. */
export function activityRoutine(ev: TurnActivityEvent): boolean {
  switch (ev.kind) {
    case "tool_start":
      return ev.host !== "refused";
    case "plan":
      return true;
    case "tool_output":
      return ev.status !== "failed";
    case "approval":
      return ev.state === "pending" || ev.state === "approved";
    default:
      return false;
  }
}

/**
 * Open a session with `row` (a row of core's agent_runtimes_list) and show it. Returns its id, or
 * the reason it was not opened: the bound, a harness core does not run in this build, or Hermes
 * (which is the main chat in this build). Core starts the agent with the first message.
 */
export function openAgentSession(row: HarnessChoice): { ok: true; id: string } | { ok: false; why: string } {
  const d = deps;
  if (!d) return { ok: false, why: "Agent sessions are not ready yet." };
  if (row.id === "hermes") return { ok: false, why: "Hermes is the main chat in this build. Start a new Hermes chat there." };
  if (row.runnable !== true) return { ok: false, why: row.reason || `${row.label} does not run in this build.` };
  const blocked = openBlocked(agentSessions.get());
  if (blocked) return { ok: false, why: blocked };
  const { state, id } = withOpened(agentSessions.get(), row.id, row.label);
  if (!id) return { ok: false, why: "The session could not be opened." };
  const title = state.sessions.find((s) => s.id === id)?.title ?? row.label;
  const cloud = d.cloud();
  const provider = createAcpProvider(d.api, {
    runtimeId: row.id,
    agentName: () => title,
    systemPrompt: d.systemPrompt,
    cloud,
    worktree: true,
    label: `${title} over ACP · ${cloud ? "cloud model" : "local model"}`,
    onOpened: (o) => say(id, openedLine(title, o)),
  });
  live.set(id, { provider, life: new AbortController(), turn: null });
  agentSessions.set(state);
  return { ok: true, id };
}

/** Show a session or the main chat. Nothing is closed or stopped by a switch. */
export function showSession(id: string): void {
  agentSessions.set((st) => withActive(st, id));
}

/**
 * Send the member's message in session `id`. False (and nothing sent) when the session is gone, a
 * turn is already running in it, or the text is empty. The turn keeps running when the member
 * switches away.
 */
export async function sendInSession(id: string, text: string): Promise<boolean> {
  const d = deps;
  const l = live.get(id);
  const s = sessionOf(id);
  const body = text.trim();
  if (!d || !l || !s || s.working || !body) return false;
  const turn = new AbortController();
  l.turn = turn;
  const stopWithLife = () => turn.abort();
  l.life.signal.addEventListener("abort", stopWithLife, { once: true });
  // This turn's approval cards: withdrawn when the turn ends or the session closes. `waiting` is
  // how many of them still count toward the session's badge; once the turn has ended the count is
  // settled here, and a card that settles later changes nothing (it is not the next turn's).
  const cards = new AbortController();
  const withdrawWithLife = () => cards.abort();
  l.life.signal.addEventListener("abort", withdrawWithLife, { once: true });
  let waiting = 0;
  let ended = false;
  const replyId = `m${++msgSeq}`;
  const sent: SessionMsg[] = [
    { id: `m${++msgSeq}`, role: "user", text: body },
    { id: replyId, role: "agent", text: "", streaming: true },
  ];
  patch(id, (x) => ({ ...x, working: true, error: null, msgs: x.msgs.concat(sent) }));
  const reply = (f: (m: SessionMsg) => SessionMsg) => patch(id, (x) => ({ ...x, msgs: x.msgs.map((m) => (m.id === replyId ? f(m) : m)) }));
  /** Activity lines read in order: each goes above the reply still being written. */
  const line = (t: string, routine: boolean) =>
    patch(id, (x) => {
      const at = x.msgs.findIndex((m) => m.id === replyId);
      const row: SessionMsg = { id: `m${++msgSeq}`, role: "activity", text: t, ...(routine ? { routine: true } : {}) };
      return { ...x, msgs: at < 0 ? x.msgs.concat([row]) : [...x.msgs.slice(0, at), row, ...x.msgs.slice(at)] };
    });
  const onAgentPermission = async (ask: AgentPermissionAsk): Promise<boolean> => {
    if (ended || cards.signal.aborted) return false;
    waiting += 1;
    patch(id, (x) => ({ ...x, pendingApprovals: x.pendingApprovals + 1 }));
    if (awayFrom(id)) d.notify(`${sessionOf(id)?.title ?? ask.agent} is waiting for your approval.`);
    try {
      // Only an explicit approval is true; a withdrawn or failed card is a refusal.
      return (await d.approve(ask, cards.signal)) === true;
    } catch {
      return false;
    } finally {
      if (!ended) {
        waiting -= 1;
        patch(id, (x) => ({ ...x, pendingApprovals: Math.max(0, x.pendingApprovals - 1) }));
      }
    }
  };
  let failed: string | null = null;
  let stopped = false;
  try {
    const out = await l.provider.send({
      messages: [{ role: "user", content: body }],
      signal: turn.signal,
      callbacks: {
        onStatus: () => undefined,
        onToken: (t) => reply((m) => ({ ...m, text: m.text + t })),
        // External agents are offered no chat tools; a call that arrives anyway is not run.
        onToolCall: async () => "declined: this session has no chat tools",
        onActivity: (ev) => {
          const t = activityLine(ev);
          if (t) line(t, activityRoutine(ev));
        },
        onAgentPermission,
      },
    });
    reply((m) => ({ ...m, text: m.text || out.content, streaming: false }));
  } catch (e) {
    reply((m) => ({ ...m, streaming: false }));
    if (e instanceof TurnStopped) stopped = true;
    else failed = e instanceof Error ? e.message : String(e);
  } finally {
    l.life.signal.removeEventListener("abort", stopWithLife);
    l.life.signal.removeEventListener("abort", withdrawWithLife);
    if (l.turn === turn) l.turn = null;
    // The turn is over: a card still waiting is withdrawn (a refusal) and leaves the count now.
    ended = true;
    cards.abort();
    const left = waiting;
    waiting = 0;
    if (left > 0) patch(id, (x) => ({ ...x, pendingApprovals: Math.max(0, x.pendingApprovals - left) }));
  }
  if (stopped) say(id, "Stopped by you.");
  if (failed) say(id, failed);
  const away = awayFrom(id);
  patch(id, (x) => ({
    ...x,
    working: false,
    error: failed,
    // An empty reply bubble (stopped or failed before any text) is not kept.
    msgs: x.msgs.filter((m) => m.id !== replyId || m.text !== ""),
    unread: away && !stopped && !failed ? x.unread + 1 : x.unread,
  }));
  if (away && sessionOf(id)) d.notify(failed ? `${s.title} stopped with an error.` : stopped ? `${s.title} was stopped.` : `${s.title} answered.`);
  return true;
}

/** Stop the running turn of a session (the member's Stop). The session stays open. */
export function stopSession(id: string): void {
  live.get(id)?.turn?.abort();
}

/**
 * Close a session: its turn stops, its waiting cards are withdrawn (a refusal), core stops the
 * agent, revokes its model route and closes its worktree, and it leaves the list. The caller asks
 * the member first (the switcher's confirm); this function does not ask.
 */
export function closeAgentSession(id: string): void {
  const l = live.get(id);
  if (l) {
    l.life.abort();
    l.provider.release?.();
    live.delete(id);
  }
  drafts.delete(id);
  scrolls.delete(id);
  agentSessions.set((st) => withClosed(st, id));
}

/** Close every session (sign-out, or the app shutting the chat down). */
export function closeAllAgentSessions(): void {
  for (const s of agentSessions.get().sessions.slice()) closeAgentSession(s.id);
  agentSessions.set((st) => withActive(st, MAIN_SESSION_ID));
}

/** A session's unsent text. Kept outside the slice: typing must not re-render every pane. */
export function draftOf(id: string): string {
  return drafts.get(id) ?? "";
}
export function setDraft(id: string, text: string): void {
  if (text) drafts.set(id, text);
  else drafts.delete(id);
}

/** A session's reading position (also the main chat's, under MAIN_SESSION_ID). */
export function scrollOf(id: string): SavedScroll | undefined {
  return scrolls.get(id);
}
export function setScroll(id: string, at: SavedScroll): void {
  scrolls.set(id, at);
}

/** Tests: forget everything. */
export function resetAgentSessions(): void {
  for (const l of live.values()) l.life.abort();
  live.clear();
  drafts.clear();
  scrolls.clear();
  deps = null;
  msgSeq = 0;
  chatShown = true;
  agentSessions.set(emptySessions());
}
