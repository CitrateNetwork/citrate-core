// 0.6.3 (AI-6, owner D6) inbox source "agent-cards". Data source (Rule 7): core's open approval
// card list (`acp_permission_cards`, src-tauri/src/lanes/l1/acp_permission.rs `Cards`), read when
// core opens a card (`hic://approval-requested`) and every few seconds while the app runs, so an
// answered or closed card leaves the inbox. Each card is one sticky "waiting" item; the OS router
// (../osRouter.ts) turns a growing waiting set into one OS notification that opens the app.
//
// An agent's run waits on its card with no deadline, so a member who stepped away comes back to a
// run that is still waiting. The item carries no approve action: the answer is given on the card
// only, in the app.
import { bridge } from "../../bridge";
import type { ApprovalCardOpen } from "../../bridge/lanes/l1";
import type { InboxItem, InboxSource } from "../types";

export const AGENT_CARDS_SOURCE_ID = "agent-cards";
/** How often the card list is read again (core keeps it in memory; the read is cheap). */
export const AGENT_CARDS_POLL_MS = 5_000;
/** The plain source keys an item id may carry (core's card ids are hex digests). */
const PLAIN_KEY = /^[A-Za-z0-9_.:-]{1,100}$/;

export interface AgentCardsDeps {
  cards: () => Promise<ApprovalCardOpen[]>;
  onOpened: (cb: () => void) => Promise<() => void>;
  every: (cb: () => void, ms: number) => () => void;
}

/** The agent named by a card's session key (`<agent>:<session>`), for the title. */
function agentOf(c: ApprovalCardOpen): string {
  const agent = c.sessionId.split(":")[0] ?? "";
  return /^[a-z0-9-]{1,24}$/.test(agent) ? agent : "Your agent";
}

/** "14:05" in the member's locale: when a card with a deadline ends. */
function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

/** The inbox item for one open card. A card with a deadline (a connector call, which keeps the
 *  15 minute limit) says when it ends; a parked card has none. */
export function cardItem(c: ApprovalCardOpen, now: number): InboxItem {
  const who = agentOf(c);
  const ends = typeof c.expiresAtMs === "number" && Number.isFinite(c.expiresAtMs) ? c.expiresAtMs : null;
  return {
    id: `${AGENT_CARDS_SOURCE_ID}:${c.cardId}`,
    kind: "waiting",
    title: `${who} is waiting for your approval`.slice(0, 64),
    detail:
      ends !== null
        ? `Your agent's call waits for your answer until ${clock(ends)}. After that it is refused and nothing runs.`
        : c.route === "ceremony"
          ? "Your agent's run is paused until you open the request and decide. Nothing is signed until you do."
          : "Your agent's run is paused until you answer its approval card. Nothing runs until you answer.",
    at: typeof c.openedAtMs === "number" && Number.isFinite(c.openedAtMs) ? c.openedAtMs : now,
    route: "agent/chat",
    sourceId: AGENT_CARDS_SOURCE_ID,
    sticky: true,
    read: false,
  };
}

export function createAgentCardsSource(deps: AgentCardsDeps): InboxSource {
  return {
    id: AGENT_CARDS_SOURCE_ID,
    start(push) {
      let stopped = false;
      let last: string | null = null;
      const read = async () => {
        let cards: ApprovalCardOpen[];
        try {
          cards = await deps.cards();
        } catch {
          // No backend answer: keep what the inbox shows until the next read.
          return;
        }
        if (stopped) return;
        const open = cards.filter((c) => PLAIN_KEY.test(c.cardId));
        const key = open.map((c) => c.cardId).sort().join(",");
        if (key === last) return;
        last = key;
        const now = Date.now();
        push(open.map((c) => cardItem(c, now)));
      };
      let unlisten: (() => void) | null = null;
      void deps
        .onOpened(() => void read())
        .then((off) => {
          if (stopped) off();
          else unlisten = off;
        })
        .catch(() => undefined);
      const stopEvery = deps.every(() => void read(), AGENT_CARDS_POLL_MS);
      void read();
      return () => {
        stopped = true;
        stopEvery();
        unlisten?.();
      };
    },
  };
}

export const agentCardsSource: InboxSource = createAgentCardsSource({
  cards: () => bridge.acp.permissionCards(),
  onOpened: (cb) => bridge.acp.onApprovalRequested(cb),
  every: (cb, ms) => {
    const t = setInterval(cb, ms);
    return () => clearInterval(t);
  },
});
