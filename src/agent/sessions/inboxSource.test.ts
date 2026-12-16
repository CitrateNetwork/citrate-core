// 0.6.2 (A-04): an approval waiting in an agent session is a sticky inbox item until answered.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { resolveRoute } from "../../shell/places";
import type { InboxItem } from "../../notify/types";
import { AGENT_SESSIONS_SOURCE_ID, agentSessionsSource } from "./inboxSource";
import { withOpened, withSession, emptySessions } from "./sessionsModel";
import { agentSessions, resetAgentSessions } from "./sessionsRuntime";

beforeEach(() => resetAgentSessions());
afterEach(() => resetAgentSessions());

describe("agent sessions inbox source (A-04)", () => {
  it("pushes one sticky waiting item per session with a card waiting, and clears it when answered", () => {
    const pushes: InboxItem[][] = [];
    const stop = agentSessionsSource.start((items) => pushes.push(items));
    expect(pushes).toEqual([[]]);
    const a = withOpened(emptySessions(), "goose", "goose");
    agentSessions.set(withSession(a.state, a.id!, (s) => ({ ...s, working: true, pendingApprovals: 1 })));
    const first = pushes[pushes.length - 1];
    expect(first.length).toBe(1);
    expect(first[0]).toMatchObject({
      id: `${AGENT_SESSIONS_SOURCE_ID}:${a.id}`,
      kind: "waiting",
      title: "goose is waiting for your approval",
      sticky: true,
      route: "agent/chat",
      sourceId: AGENT_SESSIONS_SOURCE_ID,
    });
    expect(first[0].detail).toContain("Nothing runs until you answer.");
    expect(first[0].title.length).toBeLessThanOrEqual(64);
    expect(first[0].detail.length).toBeLessThanOrEqual(180);
    expect(resolveRoute(first[0].route)?.route).toBe("agent/chat");
    // Streaming tokens change the slice; the inbox is not pushed again for them.
    const n = pushes.length;
    agentSessions.set((st) => withSession(st, a.id!, (s) => ({ ...s, msgs: s.msgs.concat([{ id: "m1", role: "agent", text: "x" }]) })));
    expect(pushes.length).toBe(n);
    agentSessions.set((st) => withSession(st, a.id!, (s) => ({ ...s, pendingApprovals: 0 })));
    expect(pushes[pushes.length - 1]).toEqual([]);
    stop();
  });

  it("is registered with the inbox under its own id", async () => {
    const { registeredInboxSources } = await import("../../notify/inboxSlice");
    await import("../../notify/sources");
    expect(registeredInboxSources().map((s) => s.id)).toContain(AGENT_SESSIONS_SOURCE_ID);
  });
});
