// L3-WP14b inbox source "agent": every ping the agent's notify_member call routed (Rust emits
// notify://agent-ping) is an inbox item, shown on the OS or held; refused calls never arrive.
// Rate-limited pings collapse into one line. The source reports the UTC offset for quiet hours.
import { beforeEach, describe, expect, it, vi } from "vitest";

type Ping = { request: { category: string; title: string; body: string; route: string; itemId: string }; outcome: { kind: string } };
let emit: ((p: Ping) => void) | null = null;
const offsets: number[] = [];

vi.mock("../bridge", () => ({
  bridge: {
    notify: {
      onAgentPing: async (cb: (p: Ping) => void) => {
        emit = cb;
        return () => {
          emit = null;
        };
      },
      setUtcOffset: async (m: number) => {
        offsets.push(m);
      },
    },
  },
}));

const ping = (ms: number, kind: string, title = "Okra says: Done"): Ping => ({
  request: { category: "agentPing", title, body: "Your build passed", route: "agent/chat", itemId: `agent-ping:${ms}` },
  outcome: { kind },
});

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  offsets.length = 0;
});

describe("agent source", () => {
  it("each_routed_ping_is_an_item_and_rate_limited_ones_collapse", async () => {
    const { agentPingSource } = await import("./sources/agent");
    const { pushItems, inboxItems } = await import("./inboxSlice");
    const stop = agentPingSource.start((items) => pushItems("agent", items));
    await Promise.resolve();
    await Promise.resolve();
    expect(offsets).toEqual([-new Date().getTimezoneOffset()]);
    emit!(ping(1000, "unsupported"));
    emit!(ping(2000, "queuedQuietHours"));
    emit!(ping(3000, "rateLimited"));
    emit!(ping(4000, "rateLimited"));
    const items = inboxItems();
    const pings = items.filter((i) => i.id.startsWith("agent:ping:"));
    expect(pings.map((i) => i.id).sort()).toEqual(["agent:ping:1000", "agent:ping:2000"]);
    expect(pings[0]).toMatchObject({ kind: "agent", sourceId: "agent", route: "agent/chat", sticky: false });
    const limited = items.find((i) => i.id === "agent:rate-limited");
    expect(limited?.title).toBe("Your agent tried to notify you 2 more times");
    stop();
    expect(emit).toBeNull();
  });
});
