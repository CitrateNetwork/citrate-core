// L8-WP11a: setup card "train-together". Its progress reads the l8.trainTogether slice only
// (pure): todo when the public round is listed, unavailable with the plain reason otherwise.
import { describe, expect, it } from "vitest";
import { createSetupRegistry } from "../../setup/registry";
import type { AppState } from "../../shell/state";
import { PAYOUT_STATES, ROUND_STATES } from "../fixtures/trainTogether";
import { TRAIN_TOGETHER_ROUTE, trainTogetherCard } from "./trainTogetherCard";
import { TRAIN_TOGETHER_SLICE_ID, type TrainTogetherState } from "./trainTogetherSlice";

const ctx = (rounds: TrainTogetherState["rounds"], payouts = PAYOUT_STATES.dark) => ({
  // The card must not read AppState: an empty object proves it.
  s: {} as AppState,
  slices: { [TRAIN_TOGETHER_SLICE_ID]: { rounds, payouts } },
  now: 1,
});
const progress = (name: keyof typeof ROUND_STATES) => trainTogetherCard.progress(ctx(ROUND_STATES[name]));

describe("train-together card", () => {
  it("is L8's card in the train setup and passes the setup registry's checks", () => {
    expect(trainTogetherCard).toMatchObject({ id: "train-together", setup: "train", ownerLane: "L8" });
    expect(() => createSetupRegistry().register(trainTogetherCard)).not.toThrow();
  });

  it("todo when the public round is listed, with or without terms", () => {
    for (const n of ["openNoTerms", "openTerms"] as const) {
      const p = progress(n);
      expect(p.status).toBe("todo");
      expect(p.detail).toMatch(/public round is listed/);
      expect(p.pct).toBeNull();
    }
  });

  it("never done: joining a round is a later receipt (WP18)", () => {
    for (const n of Object.keys(ROUND_STATES)) expect(progress(n).status).not.toBe("done");
  });

  it.each([
    ["notPublished", /coordinator for this network is not published yet/],
    ["networkNotReady", /network is not ready yet/],
    ["unreachable", /coordinator did not answer/],
    ["notTrusted", /not signed by Citrate's key for this network/],
    ["noOpenRound", /No public round is open on this network yet/],
    ["notRead", /has not been read yet/],
    ["loading", /has not been read yet/],
    ["failed", /could not be read: the browser preview cannot read or verify/],
  ] as const)("unavailable with the plain reason: %s", (name, re) => {
    const p = progress(name);
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(re);
  });

  it("unavailable when the slice is missing", () => {
    const p = trainTogetherCard.progress({ s: {} as AppState, slices: {}, now: 1 });
    expect(p.status).toBe("unavailable");
  });

  it("names its data source", () => {
    expect(progress("openNoTerms").source).toMatch(/fl_together_rounds/);
  });

  it("routes to the Train together view", () => {
    expect(trainTogetherCard.action).toEqual({ kind: "route", label: "Open Train together", route: TRAIN_TOGETHER_ROUTE });
    expect(TRAIN_TOGETHER_ROUTE).toBe("groups/train-together");
  });
});
