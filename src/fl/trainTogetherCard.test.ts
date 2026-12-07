// L8-WP18a: the "train-together" setup card (L3's checklist, AR-E4.5). It is done only when this
// device holds a round consent (the worker's consent file, fl_overview) for a round the
// coordinator lists now (fl_together_rounds). Core's answers are faked in their shape; the consent
// file and the signed list are core's own tests (fl_rounds.rs, fl_together.rs).
import { describe, expect, it, vi } from "vitest";
import type { RoundDetail, TogetherRounds } from "../bridge/lanes/l8";
import type { FlOverview } from "../bridge/domains/flRounds";
import { createSetupRegistry } from "../setup/registry";
import { cardProgress } from "../setup/progress";
import type { CardContext } from "../setup/types";
import type { AppState } from "../shell/state";
import {
  TRAIN_TOGETHER_CARD_SLICE_ID,
  TRAIN_TOGETHER_CARD_SOURCE,
  readTrainTogetherCard,
  trainTogetherCard,
  type TrainTogetherCardState,
} from "./trainTogetherCard";

const round = (roundId: string, title = "Public round 1") => ({ roundId, title, kind: "open" as const, groupHash: null, baseModelSha256: "a", startAdapterSha256: "b", dataClass: "text", loraRank: 8, minParticipants: 3, opensAt: 1, closesAt: 2, leaseHours: 4, frlClusterId: "0x" + "39".repeat(32), ordinal: 1, configHash: "c", terms: null });
const listed = (...rounds: ReturnType<typeof round>[]): TogetherRounds => ({ state: "listed", operator: "Citrate", coordinatorUrl: "https://fl.citrate.ai", issuedAt: 1, rounds });
const overview = (consentedRounds: string[], consentError: string | null = null) => ({ consentedRounds, consentError }) as unknown as FlOverview;

const ctx = (card: TrainTogetherCardState | undefined): CardContext => ({ s: {} as AppState, slices: card ? { [TRAIN_TOGETHER_CARD_SLICE_ID]: card } : {}, now: 10 });
async function progressFor(rounds: () => Promise<TogetherRounds>, ov: () => Promise<FlOverview>) {
  return cardProgress(trainTogetherCard, ctx(await readTrainTogetherCard({ rounds, overview: ov }, 5)));
}

describe("Train together setup card (L8-WP18a)", () => {
  it("done_only_on_receipt: done only when a listed round is in this device's consent file", async () => {
    const done = await progressFor(async () => listed(round("r1"), round("r2", "Lab notes")), async () => overview(["r2"]));
    expect(done.status).toBe("done");
    expect(done.detail).toBe('You joined "Lab notes".');
    expect(done.source).toBe(TRAIN_TOGETHER_CARD_SOURCE);

    // A consent for a round the coordinator no longer lists is not a join of a listed round.
    const stale = await progressFor(async () => listed(round("r1")), async () => overview(["old-round"]));
    expect(stale.status).toBe("todo");
    expect(stale.detail).toBe("1 round is open to join.");

    // Listed rounds and no consent: to do.
    const none = await progressFor(async () => listed(round("r1"), round("r2")), async () => overview([]));
    expect(none).toMatchObject({ status: "todo", detail: "2 rounds are open to join." });
  });

  it("a joined round that closed (left the list) keeps the card done, from core's seen entry", async () => {
    const roundDetail = vi.fn(async (id: string) => {
      if (id !== "r9") throw new Error("That round is not in the coordinator's list.");
      return { entry: round("r9", "Closed round"), coordinator: { unknown: "x" }, frl: { status: "committed", block: 1, deadlineBlock: 3601 }, mine: [], listed: false } as RoundDetail;
    });
    const s = await readTrainTogetherCard({ rounds: async () => listed(round("r1")), overview: async () => overview(["r9", "junk"]), roundDetail }, 5);
    expect(cardProgress(trainTogetherCard, ctx(s))).toMatchObject({ status: "done", detail: 'You joined "Closed round".' });
    expect(roundDetail).toHaveBeenCalledWith("r9");
    expect(roundDetail).not.toHaveBeenCalledWith("r1");
    // Even with no round listed now.
    const t = await readTrainTogetherCard({ rounds: async () => ({ state: "notPublished", reason: "no coordinator" }), overview: async () => overview(["r9"]), roundDetail }, 5);
    expect(cardProgress(trainTogetherCard, ctx(t)).status).toBe("done");
  });

  it("consents that cannot be matched to the list are never done", async () => {
    const p = await progressFor(async () => Promise.reject(new Error("the coordinator did not answer")), async () => overview(["r1"]));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toBe("The round list could not be read (the coordinator did not answer), so this step cannot be checked.");
  });

  it("an unreadable consent file is unavailable with core's reason, never to do or done", async () => {
    const p = await progressFor(async () => listed(round("r1")), async () => overview([], "fl_consent.json is not valid JSON"));
    expect(p).toMatchObject({ status: "unavailable", detail: "This computer's round consents could not be read (fl_consent.json is not valid JSON)." });
    const q = await progressFor(async () => listed(round("r1")), async () => Promise.reject(new Error("internal: managed state unavailable")));
    expect(q).toMatchObject({ status: "unavailable", detail: "This computer's round consents could not be read (internal: managed state unavailable)." });
  });

  it("no round to join says core's reason", async () => {
    const p = await progressFor(async () => ({ state: "notPublished", reason: "this network's profile names no coordinator yet" }), async () => overview([]));
    expect(p).toMatchObject({ status: "unavailable", detail: "No round is open to join: this network's profile names no coordinator yet." });
    const e = await progressFor(async () => listed(), async () => overview([]));
    expect(e).toMatchObject({ status: "unavailable", detail: "No round is open to join: the coordinator lists no round right now." });
  });

  it("not read yet is said as such", () => {
    expect(cardProgress(trainTogetherCard, ctx(undefined))).toMatchObject({ status: "todo", detail: "Not checked yet. Open Train together to check." });
  });

  it("reads both sources once each and never writes", async () => {
    const rounds = vi.fn(async () => listed(round("r1")));
    const ov = vi.fn(async () => overview([]));
    const s = await readTrainTogetherCard({ rounds, overview: ov }, 7);
    expect(rounds).toHaveBeenCalledTimes(1);
    expect(ov).toHaveBeenCalledTimes(1);
    expect(s.readAt).toBe(7);
  });

  it("registers in L3's checklist under the copy rules, owned by L8, routed to Train together", () => {
    const r = createSetupRegistry();
    r.register(trainTogetherCard);
    const c = r.get("train-together")!;
    expect(c.ownerLane).toBe("L8");
    expect(c.setup).toBe("train");
    expect(c.action).toEqual({ kind: "route", label: "Open Train together", route: "groups/train" });
  });
});
