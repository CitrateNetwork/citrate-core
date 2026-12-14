// =====================================================================
// citrate-core 0.6.0 (L8-WP18b): the inbox ping when a round this computer joined is accepted on
// chain (F-13, AR-E4.5). One non-sticky "done" item per round, deep-linking to Train together, with
// no action: an inbox item carries a route and nothing to press.
//
// Data sources (Rule 7): the joined rounds are this computer's consent file (fl_overview); each
// one's entry and chain record come from fl_round_detail (WP12b), which reads a round that left the
// signed list (it closed before the chain accepted it) from the entry core saw while it was
// listed. A consent core has no entry for is skipped.
//
// Like L3's setup source, only a change seen while the app runs is an item: the first read of a
// round is its baseline, so a launch never floods the inbox. A round counts as accepted only when
// the chain record says so; an unknown read neither pings nor resets the baseline. Polls every
// PING_POLL_MS; only joined rounds are read. Inbox only: an OS notification needs an L3 notify
// category for rounds (Rust notify applies quiet hours there); asked of L3 in the PR.
// L3 registers the source (src/notify/sources/index.ts is L3's; seam IR).
// =====================================================================
import { bridge } from "../bridge";
import type { RoundDetail } from "../bridge/lanes/l8";
import type { InboxItem, InboxSource } from "../notify/types";
import type { TrainTogetherCardIo } from "./trainTogetherCard";

export const TRAIN_TOGETHER_PINGS_ID = "train-together";
/** Ten minutes; a round's challenge window (3,600 blocks) is far longer. */
export const PING_POLL_MS = 10 * 60 * 1000;
/** Groups › Train together (the live view takes the round when WP12's view lands). */
const ROUTE = "groups/train";

export interface PingDeps {
  io: TrainTogetherCardIo;
  roundDetail: (roundId: string) => Promise<RoundDetail>;
  now: () => number;
  /** Run `fn` now and then every `ms`; returns a stop function. */
  every: (fn: () => Promise<void>, ms: number) => () => void;
}

const cut = (t: string, n: number) => (t.length <= n ? t : t.slice(0, n - 1).trimEnd() + "…");
const plain = (t: string) => t.replace(/[<>]/g, " ").replace(/\s+/g, " ").trim();

type Seen = "accepted" | "other";

function item(roundId: string, title: string, block: number, at: number): InboxItem {
  const t = plain(title);
  return {
    id: `${TRAIN_TOGETHER_PINGS_ID}:${roundId}:accepted`,
    kind: "done",
    title: cut(`Round accepted: ${t}`, 64),
    detail: cut(`"${t}" was accepted on chain at block ${block}. Open Train together to see it.`, 180),
    at,
    route: ROUTE,
    sourceId: TRAIN_TOGETHER_PINGS_ID,
    sticky: false,
    read: false,
  };
}

/** The round ids in this computer's consent file, or null when it cannot be read. */
async function consented(io: TrainTogetherCardIo): Promise<string[] | null> {
  try {
    const ov = await io.overview();
    if (ov.consentError || !Array.isArray(ov.consentedRounds)) return null;
    return ov.consentedRounds;
  } catch {
    return null;
  }
}

export function createTrainTogetherPings(deps: PingDeps): InboxSource {
  return {
    id: TRAIN_TOGETHER_PINGS_ID,
    start(push) {
      const seen = new Map<string, Seen>();
      const tick = async () => {
        const ids = await consented(deps.io);
        if (!ids) return;
        const items: InboxItem[] = [];
        for (const id of ids) {
          let d: RoundDetail;
          try {
            d = await deps.roundDetail(id);
          } catch {
            continue;
          }
          if ("unknown" in d.frl) continue;
          const now: Seen = d.frl.status === "accepted" ? "accepted" : "other";
          const before = seen.get(id);
          seen.set(id, now);
          if (before === "other" && now === "accepted") items.push(item(id, d.entry.title, d.frl.block, deps.now()));
        }
        if (items.length > 0) push(items);
      };
      return deps.every(tick, PING_POLL_MS);
    },
  };
}

/** The app's source: core's reads, polled on a timer. */
export const trainTogetherPingsSource: InboxSource = createTrainTogetherPings({
  io: { rounds: () => bridge.trainTogether.rounds(), overview: () => bridge.flRounds.overview() },
  roundDetail: (id) => bridge.trainTogether.roundDetail(id),
  now: () => Date.now(),
  every: (fn, ms) => {
    const run = () => void fn().catch(() => {});
    run();
    const h = setInterval(run, ms);
    return () => clearInterval(h);
  },
});
