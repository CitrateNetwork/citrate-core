// =====================================================================
// citrate-core: one agent session's pane (0.6.2; inventory row A-04).
//
// The transcript and composer of a session opened beside the main chat. Every open session's pane
// stays mounted and only the active one is shown, so a session keeps its unsent text; its reading
// position is saved as the member scrolls and put back when the session is shown again (a hidden
// element does not keep its scroll offset in every webview). The transcript follows the newest
// message with the shared hook and "Jump to latest" control (src/components/chatLayoutFollow.tsx).
//
// Data source (Rule 7): the session's transcript in sessionsRuntime.ts, written from core's
// per-session event log. The agent's text is shown through Markdown, as in the main chat.
// 0.6.4 (UX-DECLUTTER-064): the chat's Simple view (src/components/chatView.ts, the default) hides
// routine activity rows (a tool started or finished, an approval asked or given, a plan); a failure,
// a refusal, a notice and the session's own lines always show. Advanced shows every row.
// =====================================================================
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { Markdown } from "../../components/Markdown";
import { JumpToLatest, useStickToBottom } from "../../components/chatLayoutFollow";
import { useFitToViewport } from "../../components/chatLayout";
import "../../components/chatBubbles.css";
import { EXTERNAL_AGENT_SAFETY } from "../harnessAvailability";
import { STATUS_LABEL, captureScroll, restoreScroll, statusOf, type AgentSession } from "./sessionsModel";
import { draftOf, scrollOf, sendInSession, setDraft, setScroll, stopSession } from "./sessionsRuntime";
import { useChatView } from "../../components/chatView";

export const paneIdOf = (id: string) => `agent-session-panel-${id}`;
export const tabIdOf = (id: string) => `agent-session-tab-${id}`;

export function AgentSessionPane({ session, active }: { session: AgentSession; active: boolean }) {
  const paneRef = useRef<HTMLElement | null>(null);
  const scrollRef = useRef<HTMLElement | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const shown = useRef(active);
  shown.current = active;
  const height = useFitToViewport(paneRef);
  const simple = useChatView() === "simple";
  const ids = useMemo(() => session.msgs.map((m) => m.id), [session.msgs]);
  const own = useMemo(() => new Set(session.msgs.filter((m) => m.role === "user").map((m) => m.id)), [session.msgs]);
  const stick = useStickToBottom({ conversation: session.id, ids, isOwn: (id) => own.has(id), focusAfterJump: () => inputRef.current });
  const stickRef = stick.ref;
  const setScrollEl = useCallback(
    (el: HTMLElement | null) => {
      scrollRef.current = el;
      stickRef(el);
    },
    [stickRef],
  );

  // Shown again: put the member back where they were reading (or at the newest message).
  useLayoutEffect(() => {
    if (active && scrollRef.current) restoreScroll(scrollRef.current, scrollOf(session.id));
  }, [active, session.id]);

  const onScroll = () => {
    // A hidden pane reports no real position; only the pane on screen is recorded.
    if (shown.current && scrollRef.current) setScroll(session.id, captureScroll(scrollRef.current));
  };

  useEffect(() => {
    if (active) inputRef.current?.focus({ preventScroll: true });
  }, [active]);

  const status = statusOf(session);
  const busy = session.working;

  const send = () => {
    const el = inputRef.current;
    if (!el || busy) return;
    const text = el.value;
    if (!text.trim()) return;
    el.value = "";
    setDraft(session.id, "");
    stick.pin();
    void sendInSession(session.id, text);
  };

  return (
    <section
      ref={paneRef}
      role="tabpanel"
      id={paneIdOf(session.id)}
      aria-labelledby={tabIdOf(session.id)}
      data-testid={`agent-session-pane-${session.id}`}
      data-status={status}
      hidden={!active}
      className="surface"
      style={{ display: active ? "flex" : "none", flexDirection: "column", minHeight: 0, overflow: "hidden", flex: "none", height }}
    >
      <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: 10, padding: "12px 16px", borderBottom: "1px solid var(--line-1)", flexShrink: 0 }}>
        <span style={{ fontSize: 14, fontWeight: 500 }}>{session.title}</span>
        <span style={{ fontSize: 11.5, color: "var(--tx-2)" }}>{session.harnessLabel} over ACP, beta</span>
        <span style={{ flex: 1 }}></span>
        <span role="status" data-testid={`agent-session-status-${session.id}`} style={{ fontSize: 11.5, color: status === "approval" ? "var(--warn)" : status === "error" ? "var(--danger)" : "var(--tx-2)" }}>
          {STATUS_LABEL[status]}
        </span>
      </div>
      <div
        ref={setScrollEl}
        role="log"
        aria-live="polite"
        aria-label={`${session.title} conversation`}
        tabIndex={0}
        onScroll={onScroll}
        data-testid={`agent-session-log-${session.id}`}
        style={{ flex: 1, minHeight: 0, overflow: "auto", padding: "14px 16px", display: "flex", flexDirection: "column", gap: 12 }}
      >
        {session.msgs.length === 0 ? (
          <div data-chat-anchor-skip="" style={{ fontSize: 13, color: "var(--tx-2)", maxWidth: 560 }}>
            <p style={{ margin: "0 0 8px" }}>Send a message to start {session.title}. The agent starts with your first message, in its own copy of your workspace.</p>
            <p style={{ margin: 0 }}>{EXTERNAL_AGENT_SAFETY}</p>
          </div>
        ) : null}
        {session.msgs.filter((m) => !(simple && m.role === "activity" && m.routine)).map((m) =>
          m.role === "user" ? (
            <div key={m.id} className="chat-msg-you" style={{ display: "flex", flexDirection: "column" }}>
              <div className="chat-bubble-you">
                <span className="sr-only">You: </span>
                <span style={{ whiteSpace: "pre-wrap" }}>{m.text}</span>
              </div>
            </div>
          ) : m.role === "agent" ? (
            <div key={m.id} className="chat-msg-agent" style={{ display: "flex", flexDirection: "column", gap: 2 }}>
              <span style={{ fontSize: 12, fontWeight: 600, color: "var(--tx-2)" }}>{session.title}</span>
              {/* 0.6.2 L4-WP13b (owner: input and output in bubbles): the reply sits in the agent
                  bubble, as in the main chat, while working and when final; the name stays above it. */}
              <div className="chat-bubble-agent" style={{ fontSize: 13.5, lineHeight: 1.6, color: "var(--tx-1)", overflowWrap: "anywhere" }}>
                {m.text ? <Markdown text={m.text} /> : <span style={{ fontSize: 12, color: "var(--tx-3)" }}>Working…</span>}
              </div>
            </div>
          ) : (
            <div key={m.id} data-role="activity" style={{ fontSize: 12, color: "var(--tx-3)" }}>
              {m.text}
            </div>
          ),
        )}
      </div>
      <JumpToLatest show={!stick.pinned} unseen={stick.unseen} onJump={stick.jump} testId={`agent-session-jump-${session.id}`} />
      <div style={{ display: "flex", gap: 8, alignItems: "flex-end", padding: "10px 16px 12px", borderTop: "1px solid var(--line-1)", flexShrink: 0 }}>
        <textarea
          ref={inputRef}
          className="input"
          rows={2}
          aria-label={`Message ${session.title}`}
          placeholder={`Message ${session.title}`}
          data-testid={`agent-session-input-${session.id}`}
          defaultValue={draftOf(session.id)}
          onChange={(e) => setDraft(session.id, e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              send();
            }
          }}
          style={{ flex: 1, minWidth: 0 }}
        />
        {busy ? (
          <button type="button" className="btn btn-ghost btn-sm" data-testid={`agent-session-stop-${session.id}`} onClick={() => stopSession(session.id)}>
            Stop
          </button>
        ) : (
          <button type="button" className="btn btn-primary btn-sm" data-testid={`agent-session-send-${session.id}`} onClick={send}>
            Send
          </button>
        )}
      </div>
    </section>
  );
}
