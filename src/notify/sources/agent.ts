// L3-WP14b inbox source "agent". Data source (Rule 7): the pings the agent's notify_member call
// routed in Rust (lanes/l3/agent_tools.rs), through bridge.notify.onAgentPing (event
// notify://agent-ping), whether the OS showed them or quiet hours held them; a refused call never
// arrives. Pings over the agent's hourly limit collapse into one line. On start the source reports
// this device's UTC offset (the OS time zone, as the webview sees it) so quiet hours are local.
import { bridge } from "../../bridge";
import { ROUTABLE } from "../../shell/places";
import type { InboxItem, InboxSource } from "../types";

// An item opens where the agent asked when that is a place the inbox can open (an agent route);
// "inbox" itself, or anything else, opens the agent's chat.
const routeOf = (r: string) => (r !== "inbox" && (ROUTABLE as readonly string[]).includes(r) ? r : "agent/chat");
const cut = (t: string, n: number) => (t.length <= n ? t : t.slice(0, n - 1).trimEnd() + "…");

function atOf(itemId: string): number {
  const ms = Number(itemId.split(":").pop());
  return Number.isSafeInteger(ms) && ms > 0 ? ms : Date.now();
}

export const agentPingSource: InboxSource = {
  id: "agent",
  start(push) {
    let stop: (() => void) | null = null;
    let stopped = false;
    let limited = 0;
    bridge.notify.setUtcOffset(-new Date().getTimezoneOffset()).catch(() => {
      /* no backend: quiet hours stay in UTC */
    });
    bridge.notify
      .onAgentPing(({ request, outcome }) => {
        const at = atOf(request.itemId);
        if (outcome.kind === "rateLimited") {
          limited += 1;
          const item: InboxItem = {
            id: "agent:rate-limited",
            kind: "agent",
            title: `Your agent tried to notify you ${limited} more ${limited === 1 ? "time" : "times"}`,
            detail: "Over the hourly limit you set for agent notifications.",
            at,
            route: "agent/chat",
            sourceId: "agent",
            sticky: false,
            read: false,
          };
          push([item]);
          return;
        }
        push([
          {
            id: `agent:ping:${at}`,
            kind: "agent",
            title: cut(request.title, 64),
            detail: cut(request.body, 180),
            at,
            route: routeOf(request.route),
            sourceId: "agent",
            sticky: false,
            read: false,
          },
        ]);
      })
      .then((un) => (stopped ? un() : (stop = un)))
      .catch(() => {
        /* no agent ping stream in this build: nothing to add */
      });
    return () => {
      stopped = true;
      stop?.();
    };
  },
};
