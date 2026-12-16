// 0.6.2 (A-04) inbox source "agent-sessions". Data source (Rule 7): the open agent sessions
// (sessionsRuntime.ts `agentSessions`), each session's count of approval cards waiting for the
// member. One sticky "waiting" item per session with a card waiting; it leaves the inbox when the
// member answers (or the session closes). The item opens Agent › Chat, where the card and the
// session are. It carries no approve action: the answer is given on the card only.
import { agentSessions } from "./sessionsRuntime";
import type { InboxItem, InboxSource } from "../../notify/types";

export const AGENT_SESSIONS_SOURCE_ID = "agent-sessions";

export const agentSessionsSource: InboxSource = {
  id: AGENT_SESSIONS_SOURCE_ID,
  start(push) {
    const firstSeen = new Map<string, number>();
    let last: string | null = null;
    const emit = () => {
      const waiting = agentSessions.get().sessions.filter((s) => s.pendingApprovals > 0);
      const key = waiting.map((s) => `${s.id}:${s.pendingApprovals}`).join(",");
      // The slice changes on every streamed token; push only when what is waiting changed.
      if (key === last) return;
      last = key;
      const now = Date.now();
      for (const id of [...firstSeen.keys()]) if (!waiting.some((s) => s.id === id)) firstSeen.delete(id);
      const items: InboxItem[] = waiting.map((s) => {
        if (!firstSeen.has(s.id)) firstSeen.set(s.id, now);
        return {
          id: `${AGENT_SESSIONS_SOURCE_ID}:${s.id}`,
          kind: "waiting",
          title: `${s.title} is waiting for your approval`.slice(0, 64),
          detail:
            s.pendingApprovals === 1
              ? "One action waits for your answer on its approval card. Nothing runs until you answer."
              : `${s.pendingApprovals} actions wait for your answers on their approval cards. Nothing runs until you answer.`,
          at: firstSeen.get(s.id) ?? now,
          route: "agent/chat",
          sourceId: AGENT_SESSIONS_SOURCE_ID,
          sticky: true,
          read: false,
        };
      });
      push(items);
    };
    emit();
    return agentSessions.subscribe(emit);
  },
};
