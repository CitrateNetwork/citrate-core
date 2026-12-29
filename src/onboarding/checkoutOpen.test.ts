// CORE-ONBOARD-064: R10 (no checkout core-membership would refuse) and R6 (S3 settles on the
// TOK1B node bond).
import { afterEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../bridge";
import { CHECKOUT_CLOSED_TEXT, checkoutClosed } from "./checkoutOpen";
import { readHeldNodeBond, settlesOnNodeBond } from "./nodeBondSettle";
import type { NodeGrantIo, NodeGrantStatus } from "../wallet/nodeGrant";

afterEach(() => vi.restoreAllMocks());

const health = (checkoutOpen: boolean | null) => ({ signerReady: null, signerState: null, checkoutOpen });

describe("checkoutClosed (R10)", () => {
  it("is true only when core-membership reports the checkout closed", async () => {
    const spy = vi.spyOn(bridge.membership, "signerHealth");
    spy.mockResolvedValueOnce(health(false));
    expect(await checkoutClosed()).toBe(true);
    spy.mockResolvedValueOnce(health(true));
    expect(await checkoutClosed()).toBe(false);
    spy.mockResolvedValueOnce(health(null));
    expect(await checkoutClosed(), "an older deploy says nothing").toBe(false);
    spy.mockRejectedValueOnce(new Error("unreachable"));
    expect(await checkoutClosed(), "a failed read says nothing").toBe(false);
  });

  it("the closed sentence charges nothing, promises nothing, and has no em-dash", () => {
    expect(CHECKOUT_CLOSED_TEXT).toContain("Nothing was charged");
    expect(CHECKOUT_CLOSED_TEXT).not.toContain("—");
    expect(CHECKOUT_CLOSED_TEXT.toLowerCase()).not.toMatch(/reward|earn|profit|return/);
  });
});

const STATUS: NodeGrantStatus = {
  available: true,
  reason: null,
  pool: "0xb5033704675414a784e0b82a4d8dba7e18b635cb",
  tokenId: "3",
  memberStatus: 1,
  bondStatus: "active",
  grantedWei: "200000000000000000000",
  ownStakeWei: "0",
  unbondAt: 0,
  bondOwner: "0x2222222222222222222222222222222222222222",
  bondRequirementWei: "200000000000000000000",
};

function grantIo(answer: NodeGrantStatus | Error): NodeGrantIo & { calls: unknown[] } {
  const calls: unknown[] = [];
  return {
    mode: "tauri",
    calls,
    async invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
      calls.push([cmd, args]);
      if (answer instanceof Error) throw answer;
      return answer as unknown as T;
    },
  };
}

describe("readHeldNodeBond (R6)", () => {
  it("the shipped book is a NodeGrantPool network", () => {
    expect(settlesOnNodeBond()).toBe(true);
  });

  it("reads the post-quantum account's bond and returns it only when it holds granted SALT", async () => {
    const io = grantIo(STATUS);
    expect(await readHeldNodeBond("0x2222222222222222222222222222222222222222", io)).toEqual(STATUS);
    expect(io.calls).toEqual([["membership_node_grant_status", { account: "0x2222222222222222222222222222222222222222" }]]);
    expect(await readHeldNodeBond("0x22", grantIo({ ...STATUS, bondStatus: "unbonding" }))).not.toBeNull();
    for (const bondStatus of ["none", "exited"] as const) {
      expect(await readHeldNodeBond("0x22", grantIo({ ...STATUS, bondStatus, grantedWei: "0" })), bondStatus).toBeNull();
    }
    expect(await readHeldNodeBond("0x22", grantIo({ ...STATUS, tokenId: null }))).toBeNull();
    expect(await readHeldNodeBond("0x22", grantIo({ ...STATUS, available: false, reason: "no pool" }))).toBeNull();
  });

  it("no account or a failed read is not a bond", async () => {
    const io = grantIo(STATUS);
    expect(await readHeldNodeBond("", io)).toBeNull();
    expect(io.calls).toEqual([]);
    expect(await readHeldNodeBond("0x22", grantIo(new Error("node grant: the network read failed: timeout")))).toBeNull();
  });
});
