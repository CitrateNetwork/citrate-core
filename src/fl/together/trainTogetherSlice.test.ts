// L8-WP11a: the Train together read, a registered L8 slice. Its values come only from the two
// reads (fl_together_rounds, fl_payouts_status); a failed read keeps its reason (Rule 1, Rule 7).
import { beforeEach, describe, expect, it } from "vitest";
import { registeredSlices } from "../../shell/slices/registry";
import { Unavailable } from "../../bridge/types";
import { DARK, entry, listed } from "../fixtures/trainTogether";
import {
  TRAIN_TOGETHER_SLICE_ID,
  orderedRounds,
  publicRound,
  readTrainTogether,
  refreshTrainTogether,
  trainTogetherSlice,
  type TrainTogetherReads,
} from "./trainTogetherSlice";

const reads = (patch: Partial<TrainTogetherReads> = {}): TrainTogetherReads => ({
  rounds: () => Promise.resolve(listed([entry()])),
  payouts: () => Promise.resolve(DARK),
  ...patch,
});

beforeEach(() => trainTogetherSlice.set({ rounds: { status: "notRead" }, payouts: { status: "notRead" } }));

describe("l8.trainTogether slice", () => {
  it("is registered once by L8, in memory only", () => {
    const regs = registeredSlices().filter((r) => r.id === TRAIN_TOGETHER_SLICE_ID);
    expect(regs).toHaveLength(1);
    expect(regs[0].lane).toBe("L8");
    expect(regs[0].persist).toBeUndefined();
    expect(regs[0].slice).toBe(trainTogetherSlice);
  });

  it("starts not read, with no invented value", () => {
    trainTogetherSlice.set({ rounds: { status: "notRead" }, payouts: { status: "notRead" } });
    expect(trainTogetherSlice.get()).toEqual({ rounds: { status: "notRead" }, payouts: { status: "notRead" } });
  });

  it("refresh folds both answers in as read", async () => {
    await refreshTrainTogether(reads());
    expect(trainTogetherSlice.get()).toEqual({ rounds: { status: "ready", value: listed([entry()]) }, payouts: { status: "ready", value: DARK } });
  });

  it("is loading while a read is in flight", async () => {
    let done!: (v: ReturnType<typeof listed>) => void;
    const p = refreshTrainTogether(reads({ rounds: () => new Promise((r) => (done = r)) }));
    expect(trainTogetherSlice.get().rounds).toEqual({ status: "loading" });
    done(listed([]));
    await p;
    expect(trainTogetherSlice.get().rounds.status).toBe("ready");
  });

  it("a failed rounds read keeps the Unavailable reason, without the em dash", async () => {
    await refreshTrainTogether(reads({ rounds: () => Promise.reject(new Unavailable("trainTogether", "rounds", "the browser preview cannot read it")) }));
    const r = trainTogetherSlice.get().rounds;
    expect(r).toEqual({ status: "failed", reason: "the browser preview cannot read it" });
    expect(trainTogetherSlice.get().payouts.status).toBe("ready");
  });

  it("a failed payouts read is its own answer and does not touch the rounds", async () => {
    await refreshTrainTogether(reads({ payouts: () => Promise.reject(new Error("the payouts gate is read by the desktop app")) }));
    expect(trainTogetherSlice.get().payouts).toEqual({ status: "failed", reason: "the payouts gate is read by the desktop app" });
    expect(trainTogetherSlice.get().rounds.status).toBe("ready");
  });

  it("only the newest refresh lands", async () => {
    let first!: (v: ReturnType<typeof listed>) => void;
    const a = refreshTrainTogether(reads({ rounds: () => new Promise((r) => (first = r)) }));
    const b = refreshTrainTogether(reads({ rounds: () => Promise.resolve(listed([entry({ roundId: "newer" })])) }));
    await b;
    first(listed([entry({ roundId: "older" })]));
    await a;
    const r = trainTogetherSlice.get().rounds;
    expect(r.status === "ready" && r.value.state === "listed" && r.value.rounds[0].roundId).toBe("newer");
  });

  it("the default reads in the browser preview fail with the preview's reason", async () => {
    await refreshTrainTogether();
    const r = trainTogetherSlice.get().rounds;
    expect(r.status).toBe("failed");
    expect(r.status === "failed" && r.reason).toMatch(/browser preview cannot read or verify/);
    expect(trainTogetherSlice.get().payouts.status).toBe("failed");
  });
});

describe("round order and the public round", () => {
  const coop = entry({ roundId: "c", kind: "cooperative" });
  const group = entry({ roundId: "g", kind: "group", groupHash: "0x" + "1".repeat(64) });
  const open = entry({ roundId: "o" });

  it("lists the public (open) round first, keeping the rest in order", () => {
    expect(orderedRounds([coop, group, open]).map((r) => r.roundId)).toEqual(["o", "c", "g"]);
  });

  it("the public round is the first open round, or none", () => {
    expect(publicRound(listed([coop, open]))?.roundId).toBe("o");
    expect(publicRound(listed([coop, group]))).toBeNull();
    expect(publicRound({ state: "notPublished", reason: "r" })).toBeNull();
  });
});

describe("readTrainTogether (what a card reads from the slice snapshot)", () => {
  it("returns the slice state when it has both reads", () => {
    const s = { rounds: { status: "notRead" }, payouts: { status: "notRead" } };
    expect(readTrainTogether({ [TRAIN_TOGETHER_SLICE_ID]: s })).toEqual(s);
  });

  it("returns null when the slice is missing or malformed", () => {
    expect(readTrainTogether({})).toBeNull();
    expect(readTrainTogether({ [TRAIN_TOGETHER_SLICE_ID]: { rounds: 1 } })).toBeNull();
  });
});
