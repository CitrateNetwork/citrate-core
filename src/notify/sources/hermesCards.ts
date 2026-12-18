// 0.6.3 (AI-6 notify half, owner D6) inbox source "hermes-cards". Data source (Rule 7): the bundled
// Hermes sidecar's session list (`GET /sessions`, `waitingForMember` per session, from
// citrate-agent-runtime #166), read through core's `hermes_sessions_waiting` every few seconds while
// the app runs. Each session with waiting cards is one sticky "waiting" item; the OS router
// (../osRouter.ts) turns a growing waiting set into one OS notification that opens the app, as for
// the `agent-cards` source (core's own ACP cards).
//
// The sidecar parks its action, command and MCP cards with no deadline, so a member who stepped
// away comes back to a run that is still waiting. The item carries no approve action: the answer is
// given on the card only, in the app.
import { bridge } from "../../bridge";
import type { HermesWaiting } from "../../bridge/lanes/l1";
import type { InboxItem, InboxSource } from "../types";

export const HERMES_CARDS_SOURCE_ID = "hermes-cards";
/** How often the session list is read again (a local loopback read). */
export const HERMES_CARDS_POLL_MS = 5_000;
/** The plain keys a session id may be (core checks the same). */
const PLAIN_KEY = /^[A-Za-z0-9_.:-]{1,100}$/;

export interface HermesCardsDeps {
  waiting: () => Promise<HermesWaiting[]>;
  every: (cb: () => void, ms: number) => () => void;
  now: () => number;
}

/** The inbox item for one session with waiting cards. `since` is when this source first saw the
 *  session waiting (the sidecar does not say when a card opened). */
export function sessionItem(w: HermesWaiting, since: number): InboxItem {
  const n = Math.max(1, Math.min(99, Math.trunc(w.waiting)));
  return {
    id: `${HERMES_CARDS_SOURCE_ID}:${w.sessionId}`,
    kind: "waiting",
    title: "Hermes is waiting for your approval",
    detail:
      n === 1
        ? "Hermes's run is paused until you answer its approval card. Nothing runs until you answer."
        : `Hermes's run is paused until you answer its ${n} approval cards. Nothing runs until you answer.`,
    at: since,
    route: "agent/chat",
    sourceId: HERMES_CARDS_SOURCE_ID,
    sticky: true,
    read: false,
  };
}

export function createHermesCardsSource(deps: HermesCardsDeps): InboxSource {
  return {
    id: HERMES_CARDS_SOURCE_ID,
    start(push) {
      let stopped = false;
      let last: string | null = null;
      // When each waiting session was first seen; forgotten once it stops waiting.
      const since = new Map<string, number>();
      const read = async () => {
        let list: HermesWaiting[];
        try {
          list = await deps.waiting();
        } catch {
          // No answer from the sidecar: keep what the inbox shows until the next read.
          return;
        }
        if (stopped) return;
        const open = list.filter((w) => PLAIN_KEY.test(w.sessionId) && Number.isFinite(w.waiting) && w.waiting >= 1);
        const now = deps.now();
        const ids = new Set(open.map((w) => w.sessionId));
        for (const id of [...since.keys()]) if (!ids.has(id)) since.delete(id);
        for (const w of open) if (!since.has(w.sessionId)) since.set(w.sessionId, now);
        const key = open
          .map((w) => `${w.sessionId}=${Math.trunc(w.waiting)}`)
          .sort()
          .join(",");
        if (key === last) return;
        last = key;
        push(open.map((w) => sessionItem(w, since.get(w.sessionId) ?? now)));
      };
      const stopEvery = deps.every(() => void read(), HERMES_CARDS_POLL_MS);
      void read();
      return () => {
        stopped = true;
        stopEvery();
      };
    },
  };
}

export const hermesCardsSource: InboxSource = createHermesCardsSource({
  waiting: () => bridge.acp.hermesWaiting(),
  every: (cb, ms) => {
    const t = setInterval(cb, ms);
    return () => clearInterval(t);
  },
  now: () => Date.now(),
});
