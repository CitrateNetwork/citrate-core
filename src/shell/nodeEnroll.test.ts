import { describe, expect, it } from "vitest";
import { enrollOfferKey, enrollProgress, enrollReviewLabel, mayArm, nextEnrollCall, readEnrollStatus, type EnrollStatus } from "./nodeEnroll";

const base: EnrollStatus = {
  state: "register-node",
  sentence: "Ready to produce: approve once to register this node as your producer (step 1 of 2).",
  step: "registerNode",
  holder: "0x" + "a1".repeat(20),
  tokenId: "0x" + "00".repeat(31) + "05",
  edKey: "0x" + "33".repeat(32),
  nodeId: "0x" + "98".repeat(32),
  verifierDeployed: true,
};

describe("L0-WP36 node enrollment (app side)", () => {
  it("offers each approval once per token, node and step", () => {
    expect(enrollOfferKey(base)).toBe(`${base.tokenId}:${base.nodeId}:registerNode`);
    expect(enrollOfferKey({ ...base, state: "bind-keys", step: "bindKeys" })).toBe(`${base.tokenId}:${base.nodeId}:bindKeys`);
    expect(enrollOfferKey({ ...base, state: "enrolled", step: null })).toBeNull();
    expect(enrollOfferKey({ ...base, tokenId: null })).toBeNull();
  });

  it("arms only an enrolled node", () => {
    expect(mayArm({ ...base, state: "enrolled", step: null })).toBe(true);
    for (const state of ["register-node", "bind-keys", "no-member-token", "token-not-live", "keys-on-another-node"] as const) {
      expect(mayArm({ ...base, state })).toBe(false);
    }
    expect(mayArm(null)).toBe(false);
  });

  it("maps states to progress words (token, enrolling, enrolled)", () => {
    expect(enrollProgress(null)).toBe("unknown");
    expect(enrollProgress({ ...base, state: "no-member-token" })).toBe("no-token");
    expect(enrollProgress({ ...base, state: "network-not-open" })).toBe("enrolling");
    expect(enrollProgress({ ...base, state: "enrolled" })).toBe("enrolled");
    expect(enrollProgress({ ...base, state: "keys-on-another-node" })).toBe("blocked");
  });

  it("labels the two registry calls", () => {
    expect(enrollReviewLabel("registerNode")).toMatch(/register this node/);
    expect(enrollReviewLabel("bindKeys")).toMatch(/bind this node's keys/);
  });

  it("calls the two core commands by name, with no arguments", async () => {
    const seen: Array<[string, unknown]> = [];
    const io = {
      invoke: async <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
        seen.push([cmd, args]);
        return (cmd === "node_enroll_status" ? base : { step: "registerNode", to: "0x00", valueWei: "0", data: "0xb8cdbcfe" }) as T;
      },
    };
    await readEnrollStatus(io);
    const call = await nextEnrollCall(io);
    expect(seen).toEqual([
      ["node_enroll_status", undefined],
      ["node_enroll_next_call", undefined],
    ]);
    expect(call.valueWei).toBe("0");
  });
});
