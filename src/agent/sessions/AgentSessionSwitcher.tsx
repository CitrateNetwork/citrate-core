// =====================================================================
// citrate-core: the agent session switcher (0.6.2; inventory rows A-02 and A-04).
//
// One strip above the chat: the main chat and every agent session open beside it, each with its
// status in words (idle, working, waiting for your approval) and a count when approvals wait. A
// press shows a session; nothing is closed by switching. Closing asks first and says what closing
// does. "New chat" opens the picker: Hermes, goose and Codex with what core reports for each on
// this computer (src/agent/harnessAvailability.ts), the note that goose and Codex ask before they
// act, and the bound on open sessions with its reason.
//
// Keyboard: the strip is a tablist (Left and Right move between sessions, Home and End jump,
// Delete asks to close the focused session). The confirm and the picker take focus when they open,
// close on Escape, and give focus back to the control that opened them.
//
// Data source (Rule 7): the open sessions (sessionsRuntime.ts) and core's agent_runtimes_list
// (passed in as `list`). Nothing here decides that an agent runs.
// =====================================================================
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { EXTERNAL_AGENT_SAFETY, HERMES_ID, harnessAvailability, type HarnessAvailabilityRow } from "../harnessAvailability";
import {
  MAIN_SESSION_ID,
  SESSION_BOUND_REASON,
  STATUS_LABEL,
  closeWarning,
  openBlocked,
  statusOf,
  type AgentSession,
  type SessionStatus,
  type SessionsState,
} from "./sessionsModel";
import { paneIdOf, tabIdOf } from "./AgentSessionPane";
import "./agentSessions.css";

export interface SwitcherRuntimeRow extends HarnessAvailabilityRow {
  version: string;
  license: string;
}

export interface AgentSessionSwitcherProps {
  state: SessionsState;
  /** The main chat's name and status (the store's conversation). */
  main: { title: string; status: SessionStatus };
  /** The id of the element that holds the main chat (the main tab controls it). */
  mainPanelId: string;
  /** bridge.acp.runtimesList in the app. */
  list: () => Promise<SwitcherRuntimeRow[]>;
  onShow: (id: string) => void;
  onClose: (id: string) => void;
  /** Open a session with this row; resolves to why not, or null. */
  onOpen: (row: SwitcherRuntimeRow) => string | null;
  /** Start a new Hermes conversation in the main chat; resolves to why not, or null. */
  onNewHermes: (row: SwitcherRuntimeRow) => string | null;
}

const DOT: Record<SessionStatus, string> = {
  idle: "var(--tx-3)",
  working: "var(--accent)",
  approval: "var(--warn)",
  error: "var(--danger)",
};

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

function Tab({
  id,
  title,
  status,
  selected,
  badge,
  unread,
  controls,
  onShow,
  onKeyDown,
}: {
  id: string;
  title: string;
  status: SessionStatus;
  selected: boolean;
  badge: number;
  unread: number;
  controls: string;
  onShow: () => void;
  onKeyDown: (e: KeyboardEvent<HTMLButtonElement>) => void;
}) {
  const extra = badge > 0 ? `, ${badge} ${badge === 1 ? "approval" : "approvals"} waiting` : unread > 0 ? `, ${unread} new ${unread === 1 ? "reply" : "replies"}` : "";
  return (
    <button
      type="button"
      role="tab"
      id={tabIdOf(id)}
      className="agent-session-tab"
      data-session-tab={id}
      data-status={status}
      aria-selected={selected}
      aria-controls={controls}
      aria-label={`${title}: ${STATUS_LABEL[status]}${extra}`}
      tabIndex={selected ? 0 : -1}
      onClick={onShow}
      onKeyDown={onKeyDown}
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: 6,
        padding: "5px 10px",
        fontSize: 12,
        border: "1px solid " + (selected ? "var(--line-strong)" : "var(--line-1)"),
        borderRadius: "var(--r-1)",
        background: selected ? "var(--srf-2)" : "transparent",
        color: selected ? "var(--tx-1)" : "var(--tx-2)",
        cursor: "pointer",
        whiteSpace: "nowrap",
      }}
    >
      <span aria-hidden="true" style={{ width: 7, height: 7, borderRadius: 999, background: DOT[status], flexShrink: 0 }}></span>
      <span style={{ fontWeight: selected ? 600 : 500 }}>{title}</span>
      <span aria-hidden="true" style={{ color: "var(--tx-3)" }}>
        {STATUS_LABEL[status]}
      </span>
      {badge > 0 ? (
        <span aria-hidden="true" data-testid={`agent-session-badge-${id}`} className="tabular" style={{ minWidth: 16, height: 16, padding: "0 4px", borderRadius: 999, background: "var(--warn-bg)", color: "var(--warn)", fontSize: 10.5, display: "inline-flex", alignItems: "center", justifyContent: "center" }}>
          {badge}
        </span>
      ) : unread > 0 ? (
        <span aria-hidden="true" data-testid={`agent-session-unread-${id}`} style={{ width: 7, height: 7, borderRadius: 999, background: "var(--info)" }}></span>
      ) : null}
    </button>
  );
}

function CloseConfirm({ session, onConfirm, onCancel }: { session: AgentSession; onConfirm: () => void; onCancel: () => void }) {
  const keep = useRef<HTMLButtonElement | null>(null);
  // Focus lands on the safe answer.
  useEffect(() => keep.current?.focus(), []);
  const labelId = `agent-session-close-${session.id}`;
  return (
    <div
      role="alertdialog"
      aria-modal="false"
      aria-labelledby={labelId}
      data-testid="agent-session-close-confirm"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onCancel();
        }
      }}
      className="surface"
      style={{ padding: "10px 12px", display: "flex", alignItems: "center", flexWrap: "wrap", gap: 10, fontSize: 13 }}
    >
      <span id={labelId} style={{ flex: "1 1 280px" }}>
        {closeWarning(session)}
      </span>
      <button ref={keep} type="button" className="btn btn-ghost btn-sm" data-testid="agent-session-close-cancel" onClick={onCancel}>
        Keep open
      </button>
      <button type="button" className="btn btn-sm" data-testid="agent-session-close-ok" onClick={onConfirm} style={{ background: "var(--danger)", color: "var(--on-danger)", borderColor: "var(--danger)" }}>
        Close session
      </button>
    </div>
  );
}

function NewChatPicker({
  state,
  list,
  onOpen,
  onNewHermes,
  onDone,
}: Pick<AgentSessionSwitcherProps, "state" | "list" | "onOpen" | "onNewHermes"> & { onDone: () => void }) {
  const [rows, setRows] = useState<SwitcherRuntimeRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const box = useRef<HTMLDivElement | null>(null);
  const listOnce = useRef(list);
  useEffect(() => {
    let alive = true;
    box.current?.focus();
    listOnce.current().then(
      (r) => alive && setRows(r),
      (e) => alive && setError(msg(e)),
    );
    return () => {
      alive = false;
    };
  }, []);
  const full = openBlocked(state);
  const start = (r: SwitcherRuntimeRow) => {
    const why = r.id === HERMES_ID ? onNewHermes(r) : onOpen(r);
    if (why) setNote(why);
    else onDone();
  };
  return (
    <div
      ref={box}
      role="dialog"
      aria-modal="false"
      aria-label="Start a new chat"
      tabIndex={-1}
      data-testid="agent-new-chat"
      className="surface agent-session-dialog"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onDone();
        }
      }}
      style={{ padding: "12px 14px", display: "flex", flexDirection: "column", gap: 8 }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <span style={{ fontFamily: "var(--font-display)", fontSize: 16 }}>Start a new chat</span>
        <span style={{ flex: 1 }}></span>
        <button type="button" className="btn btn-ghost btn-sm" data-testid="agent-new-chat-close" onClick={onDone}>
          Cancel
        </button>
      </div>
      {error ? <p role="alert" style={{ margin: 0 }}>The list of agents could not be read: {error}</p> : null}
      {!rows && !error ? <p style={{ margin: 0 }}>Reading the agents this build can run…</p> : null}
      {rows ? (
        <ul data-testid="agent-new-chat-list" style={{ listStyle: "none", padding: 0, margin: 0, display: "flex", flexDirection: "column", gap: 6 }}>
          {rows.map((r) => {
            const a = harnessAvailability(r);
            const hermes = r.id === HERMES_ID;
            const blocked = !r.runnable || (!hermes && full !== null);
            const detailId = `agent-new-chat-${r.id}-detail`;
            const whyId = `agent-new-chat-${r.id}-why`;
            return (
              <li key={r.id} data-harness={r.id} data-availability={a.state} style={{ display: "flex", alignItems: "center", gap: 10, padding: "8px 10px", border: "1px solid var(--line-1)", borderRadius: "var(--r-1)" }}>
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <span style={{ fontWeight: 600 }}>{r.label}</span>
                    <span data-testid={`agent-new-chat-status-${r.id}`} style={{ fontSize: 11.5, color: a.state === "ready" || a.state === "builtin" ? "var(--ok)" : a.state === "not_on_windows" ? "var(--warn)" : "var(--tx-2)" }}>
                      {a.status}
                    </span>
                  </div>
                  <div id={detailId} style={{ fontSize: 12, color: "var(--tx-2)" }}>
                    {a.detail}
                  </div>
                  {a.why ? (
                    <div id={whyId} data-testid={`agent-new-chat-why-${r.id}`} style={{ fontSize: 11.5, color: "var(--tx-3)" }}>
                      Details from this build: {a.why}
                    </div>
                  ) : null}
                </div>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  data-testid={`agent-new-chat-start-${r.id}`}
                  disabled={blocked}
                  aria-describedby={a.why ? `${detailId} ${whyId}` : detailId}
                  aria-label={hermes ? "Start a new Hermes chat in the main chat" : `Start a ${r.label} session`}
                  onClick={() => start(r)}
                >
                  {hermes ? "New Hermes chat" : "Start"}
                </button>
              </li>
            );
          })}
        </ul>
      ) : null}
      <p data-testid="agent-new-chat-safety" style={{ margin: 0, fontSize: 12, color: "var(--tx-2)" }}>
        {EXTERNAL_AGENT_SAFETY}
      </p>
      <p data-testid="agent-new-chat-bound" style={{ margin: 0, fontSize: 12, color: full ? "var(--warn)" : "var(--tx-3)" }}>
        {full ? "Close a session to start another. " : ""}
        {SESSION_BOUND_REASON}
      </p>
      {note ? (
        <p role="status" data-testid="agent-new-chat-note" style={{ margin: 0, fontSize: 13 }}>
          {note}
        </p>
      ) : null}
    </div>
  );
}

export function AgentSessionSwitcher({ state, main, mainPanelId, list, onShow, onClose, onOpen, onNewHermes }: AgentSessionSwitcherProps) {
  const [closing, setClosing] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const strip = useRef<HTMLDivElement | null>(null);
  const newBtn = useRef<HTMLButtonElement | null>(null);
  const order = [MAIN_SESSION_ID, ...state.sessions.map((s) => s.id)];
  const closingSession = state.sessions.find((s) => s.id === closing) ?? null;

  const focusTab = (id: string) => strip.current?.querySelector<HTMLButtonElement>(`[data-session-tab="${id}"]`)?.focus();

  const onKeyDown = (id: string) => (e: KeyboardEvent<HTMLButtonElement>) => {
    const at = order.indexOf(id);
    let to: string | null = null;
    if (e.key === "ArrowRight") to = order[(at + 1) % order.length];
    else if (e.key === "ArrowLeft") to = order[(at - 1 + order.length) % order.length];
    else if (e.key === "Home") to = order[0];
    else if (e.key === "End") to = order[order.length - 1];
    else if ((e.key === "Delete" || e.key === "Backspace") && id !== MAIN_SESSION_ID) {
      e.preventDefault();
      setClosing(id);
      return;
    }
    if (to === null) return;
    e.preventDefault();
    onShow(to);
    focusTab(to);
  };

  const endClose = (confirmed: boolean) => {
    const id = closing;
    setClosing(null);
    if (!id) return;
    if (confirmed) {
      onClose(id);
      focusTab(MAIN_SESSION_ID);
    } else focusTab(id);
  };

  const endPick = () => {
    setPicking(false);
    newBtn.current?.focus();
  };

  return (
    <div data-testid="agent-session-switcher" style={{ display: "flex", flexDirection: "column", gap: 8 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
        <div ref={strip} role="tablist" aria-label="Open chats and agent sessions" style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
          <Tab
            id={MAIN_SESSION_ID}
            title={main.title}
            status={main.status}
            selected={state.activeId === MAIN_SESSION_ID}
            badge={0}
            unread={0}
            controls={mainPanelId}
            onShow={() => onShow(MAIN_SESSION_ID)}
            onKeyDown={onKeyDown(MAIN_SESSION_ID)}
          />
          {state.sessions.map((s) => (
            <span key={s.id} style={{ display: "inline-flex", alignItems: "center", gap: 2 }}>
              <Tab
                id={s.id}
                title={s.title}
                status={statusOf(s)}
                selected={state.activeId === s.id}
                badge={s.pendingApprovals}
                unread={s.unread}
                controls={paneIdOf(s.id)}
                onShow={() => onShow(s.id)}
                onKeyDown={onKeyDown(s.id)}
              />
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                data-testid={`agent-session-close-${s.id}`}
                aria-label={`Close ${s.title}`}
                title={`Close ${s.title}`}
                onClick={() => setClosing(s.id)}
                style={{ padding: "0 6px", minWidth: 0 }}
              >
                <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true" focusable="false">
                  <path d="M4 4 L12 12 M12 4 L4 12"></path>
                </svg>
              </button>
            </span>
          ))}
        </div>
        <button
          ref={newBtn}
          type="button"
          className="btn btn-ghost btn-sm"
          data-testid="agent-new-chat-open"
          aria-haspopup="dialog"
          aria-expanded={picking}
          onClick={() => setPicking((p) => !p)}
        >
          New chat
        </button>
      </div>
      {closingSession ? <CloseConfirm session={closingSession} onConfirm={() => endClose(true)} onCancel={() => endClose(false)} /> : null}
      {picking ? <NewChatPicker state={state} list={list} onOpen={onOpen} onNewHermes={onNewHermes} onDone={endPick} /> : null}
    </div>
  );
}
