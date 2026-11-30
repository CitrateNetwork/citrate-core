// L8-WP18b: an inbox ping when a round this computer joined is accepted on chain (F-13): one
// non-sticky "done" item per round, only for a change seen while the app runs, deep-linking to
// Train together, never with an action. Data sources: the WP18a card read (this computer's
// consents matched to the signed list) and fl_round_detail's chain record. Core's answers are
// faked in their shape; the chain record is fl_round_detail's own Rust tests.
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RoundDetail, TogetherRounds } from "../bridge/lanes/l8";
import type { FlOverview } from "../bridge/domains/flRounds";
import type { InboxItem } from "../notify/types";

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

const round = (roundId: string, title: string) => ({ roundId, title, kind: "open" as const, groupHash: null, baseModelSha256: "a", startAdapterSha256: "b", dataClass: "text", loraRank: 8, minParticipants: 3, opensAt: 1, closesAt: 2, leaseHours: 4, frlClusterId: "0x" + "39".repeat(32), ordinal: 1, configHash: "c", terms: null });
const LIST: TogetherRounds = { state: "listed", operator: "Citrate", coordinatorUrl: "https://fl.citrate.ai", issuedAt: 1, rounds: [round("r1", "Lab notes"), round("r2", "Orchard")] };
type Frl = RoundDetail["frl"];
const detail = (roundId: string, frl: Frl): RoundDetail => ({ entry: round(roundId, roundId === "r1" ? "Lab notes" : "Orchard"), coordinator: { unknown: "x" }, frl, mine: [], listed: true });
const committed: Frl = { status: "committed", block: 10, deadlineBlock: 3610 };
const accepted: Frl = { status: "accepted", block: 3700, recordDigest: "0x" + "ee".repeat(32) };

async function harness(consented: string[]) {
  const { createTrainTogetherPings, TRAIN_TOGETHER_PINGS_ID } = await import("./trainTogetherPings");
  const { pushItems, inboxItems } = await import("../notify/inboxSlice");
  const frl: Record<string, Frl> = { r1: committed, r2: committed };
  const list = { ...(LIST as Extract<TogetherRounds, { state: "listed" }>), rounds: [...(LIST as Extract<TogetherRounds, { state: "listed" }>).rounds] };
  const roundDetail = vi.fn(async (id: string) => detail(id, frl[id]));
  let tick: (() => Promise<void>) | null = null;
  let now = 5_000;
  const src = createTrainTogetherPings({
    io: { rounds: async () => list, overview: async () => ({ consentedRounds: consented, consentError: null }) as unknown as FlOverview },
    roundDetail,
    now: () => now,
    every: (fn) => {
      tick = fn;
      return () => (tick = null);
    },
  });
  const pushed: InboxItem[][] = [];
  const stop = src.start((items) => (pushed.push(items), pushItems(TRAIN_TOGETHER_PINGS_ID, items)));
  const run = async () => {
    await vi.waitFor(() => expect(tick).not.toBeNull());
    await tick!();
  };
  return { src, frl, list, roundDetail, pushed, inboxItems, run, stop, at: (t: number) => (now = t) };
}

describe("Train together pings (L8-WP18b)", () => {
  it("ping_has_deep_link_no_action: a joined round accepted while the app runs is one done item", async () => {
    const h = await harness(["r1"]);
    await h.run(); // baseline: r1 committed
    h.frl.r1 = accepted;
    h.at(9_000);
    await h.run();
    const items = h.inboxItems();
    expect(items).toHaveLength(1);
    const i = items[0];
    expect(i).toMatchObject({ id: "train-together:r1:accepted", kind: "done", sticky: false, route: "groups/train", at: 9_000 });
    expect(i.title).toBe("Round accepted: Lab notes");
    expect(i.detail).toBe('"Lab notes" was accepted on chain at block 3700. Open Train together to see it.');
    // An inbox item carries a route and nothing to press: no action, no amount.
    expect(Object.keys(i).sort()).toEqual(["at", "detail", "id", "kind", "read", "route", "sourceId", "sticky", "title"]);
    expect(JSON.stringify(i)).not.toMatch(/salt|reward|paid|payout/i);
    // Later reads of the same accepted round add nothing new.
    await h.run();
    expect(h.inboxItems()).toHaveLength(1);
    h.stop();
  });

  it("a joined round that left the list before it was accepted still pings (#1409 review)", async () => {
    const h = await harness(["r1"]);
    await h.run(); // baseline while listed: committed
    h.list.rounds = [];
    h.frl.r1 = accepted;
    await h.run();
    expect(h.inboxItems().map((i) => i.id)).toEqual(["train-together:r1:accepted"]);
    expect(h.inboxItems()[0].title).toBe("Round accepted: Lab notes");
    h.stop();
  });

  it("a round already accepted when the app starts adds nothing (no flood on launch)", async () => {
    const h = await harness(["r1"]);
    h.frl.r1 = accepted;
    await h.run();
    await h.run();
    expect(h.inboxItems()).toHaveLength(0);
    h.stop();
  });

  it("only joined rounds are read, and rejected or unknown records never ping", async () => {
    const h = await harness(["r2"]);
    await h.run();
    expect(h.roundDetail).toHaveBeenCalledTimes(1);
    expect(h.roundDetail).toHaveBeenCalledWith("r2");
    h.frl.r2 = { status: "rejected", block: 3700 };
    await h.run();
    h.frl.r2 = { unknown: "The chain could not be read: busy" };
    await h.run();
    expect(h.inboxItems()).toHaveLength(0);
    h.stop();
  });

  it("an unknown read in between does not reset the baseline into a false ping", async () => {
    const h = await harness(["r1"]);
    h.frl.r1 = accepted;
    await h.run(); // accepted at launch
    h.frl.r1 = { unknown: "The chain could not be read: busy" };
    await h.run();
    h.frl.r1 = accepted;
    await h.run();
    expect(h.inboxItems()).toHaveLength(0);
    h.stop();
  });

  it("an unreadable consent file pings nothing and reads no round", async () => {
    const { createTrainTogetherPings } = await import("./trainTogetherPings");
    let tick: (() => Promise<void>) | null = null;
    const roundDetail = vi.fn();
    const push = vi.fn();
    createTrainTogetherPings({
      io: { rounds: async () => LIST, overview: async () => ({ consentedRounds: [], consentError: "fl_consent.json is not valid JSON" }) as unknown as FlOverview },
      roundDetail,
      now: () => 1,
      every: (fn) => ((tick = fn), () => (tick = null)),
    }).start(push);
    await vi.waitFor(() => expect(tick).not.toBeNull());
    await tick!();
    expect(roundDetail).not.toHaveBeenCalled();
    expect(push).not.toHaveBeenCalled();
  });

  it("polls no faster than every ten minutes", async () => {
    const { createTrainTogetherPings, PING_POLL_MS } = await import("./trainTogetherPings");
    expect(PING_POLL_MS).toBeGreaterThanOrEqual(10 * 60 * 1000);
    const every = vi.fn(() => () => {});
    createTrainTogetherPings({ io: { rounds: async () => LIST, overview: async () => ({ consentedRounds: [], consentError: null }) as unknown as FlOverview }, roundDetail: vi.fn(), now: () => 1, every }).start(() => {});
    expect(every).toHaveBeenCalledWith(expect.any(Function), PING_POLL_MS);
  });
});
