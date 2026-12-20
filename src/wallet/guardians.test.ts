// GUARDIANS-064: the guardian setup's pure rules and the calls it makes to core.
import { describe, expect, it, vi } from "vitest";
import type { PqCallIo, PqCallReady } from "./pqCall";
import {
  WHAT_GUARDIANS_DO,
  cardHeadline,
  checkGuardian,
  defaultThreshold,
  draftProblem,
  loadGuardians,
  pendingLine,
  planLine,
  prepareGuardians,
  prepareStopRecovery,
  sentLine,
  type GuardiansStatus,
} from "./guardians";

const A = "0x" + "a1".repeat(20);
const B = "0x" + "b2".repeat(20);
const C = "0x" + "c3".repeat(20);
const ME = "0x" + "42".repeat(20);

function io(answer: unknown = {}): PqCallIo & { invoke: ReturnType<typeof vi.fn> } {
  return { mode: "tauri", invoke: vi.fn(async () => answer) } as PqCallIo & { invoke: ReturnType<typeof vi.fn> };
}

const status = (over: Partial<GuardiansStatus> = {}): GuardiansStatus => ({
  available: true,
  reason: null,
  account: ME,
  deployed: true,
  guardians: [],
  threshold: 0,
  recoveryDelaySecs: 0,
  pendingRecovery: null,
  summary: "No recovery guardians yet. Without them, losing this device means losing this account.",
  myGuardianAddress: ME,
  ...over,
});

describe("guardians: defaults and plain words", () => {
  it("defaults to any 2 of 3, both of 2, a majority of 4 or 5 (core's default_threshold)", () => {
    expect([0, 1, 2, 3, 4, 5].map(defaultThreshold)).toEqual([0, 0, 2, 2, 3, 3]);
  });

  it("says what guardians can and cannot do, and that it is optional", () => {
    expect(WHAT_GUARDIANS_DO).toMatch(/14 days/);
    expect(WHAT_GUARDIANS_DO).toMatch(/cannot spend/);
    expect(WHAT_GUARDIANS_DO).toMatch(/optional/);
    expect(planLine(3, 2)).toBe("Any 2 of your 3 guardians can help.");
    expect(planLine(2, 2)).toBe("Both of your 2 guardians are needed.");
    expect(planLine(4, 4)).toBe("All 4 of your guardians are needed.");
  });

  it("headline: core's summary once the account is readable, a plain reason before", () => {
    expect(cardHeadline(null)).toMatch(/Reading/);
    expect(cardHeadline(status({ available: false }))).toMatch(/not available/);
    expect(cardHeadline(status({ account: null }))).toMatch(/membership mint/);
    expect(cardHeadline(status({ summary: "2 of 3 guardians set." }))).toBe("2 of 3 guardians set.");
  });

  it("a waiting recovery names its date and asks the member to stop it if unexpected", () => {
    expect(pendingLine(2_000, 1_000)).toMatch(/can finish after .* If you did not ask your guardians for this, stop it\./);
    expect(pendingLine(1_000, 2_000)).toMatch(/can be finished now/);
  });
});

describe("guardians: drafts are checked before core is asked", () => {
  const d = (address: string, name = "") => ({ address, name });
  it("needs at least two, distinct, well-formed addresses that are not the member's own", () => {
    expect(draftProblem([d(A), d(""), d("")], ME)).toMatch(/at least 2/);
    expect(draftProblem([d(A), d("0x1234")], ME)).toMatch(/not an address/);
    expect(draftProblem([d(A), d(A.toUpperCase().replace("0X", "0x"))], ME)).toMatch(/twice/);
    expect(draftProblem([d(A), d(ME)], ME)).toMatch(/your own member account/);
    expect(draftProblem([d(A), d(B), d(C)], ME)).toBeNull();
    expect(draftProblem([d(A), d(B), d("")], ME)).toBeNull();
  });
});

describe("guardians: the calls to core", () => {
  it("reads status from pq_guardians_status, and nothing outside the desktop app", async () => {
    const t = io(status());
    await loadGuardians(t);
    expect(t.invoke).toHaveBeenCalledWith("pq_guardians_status");
    const sim = await loadGuardians({ mode: "sim", invoke: vi.fn() });
    expect(sim.available).toBe(false);
  });

  it("checks one address with pq_guardians_check (trimmed)", async () => {
    const t = io({ address: A, keyHash: "0x" + "22".repeat(32), cosigner: B });
    await checkGuardian(t, `  ${A} `);
    expect(t.invoke).toHaveBeenCalledWith("pq_guardians_check", { address: A });
  });

  it("prepares only the filled rows, with names, and the chosen threshold", async () => {
    const t = io({} as PqCallReady);
    await prepareGuardians(t, [{ address: A, name: " Ana " }, { address: "", name: "x" }, { address: B, name: "" }], 2);
    expect(t.invoke).toHaveBeenCalledWith("pq_guardians_prepare", {
      guardians: [
        { address: A, name: "Ana" },
        { address: B, name: "" },
      ],
      threshold: 2,
    });
  });

  it("stop recovery asks pq_guardians_stop_recovery_prepare; a refusal keeps core's sentence", async () => {
    const t = io();
    await prepareStopRecovery(t);
    expect(t.invoke).toHaveBeenCalledWith("pq_guardians_stop_recovery_prepare");
    const refusing: PqCallIo = { mode: "tauri", invoke: vi.fn(async () => Promise.reject({ message: "no recovery of your account is waiting", detail: null })) };
    await expect(prepareStopRecovery(refusing)).rejects.toThrow(/no recovery of your account is waiting/);
  });

  it("after sending, the line follows the call's outcome", () => {
    expect(sentLine(null, "0x" + "ab".repeat(32))).toMatch(/Waiting for the network/);
    expect(sentLine({ state: "included", success: true, transactionHash: "0x1", blockNumber: "0x2" }, "0x")).toMatch(/updated on the network/);
    expect(sentLine({ state: "included", success: false, transactionHash: "0x1", blockNumber: "0x2" }, "0x")).toMatch(/nothing changed/);
    expect(sentLine({ state: "refused", dropped: true, message: "gas", detail: null }, "0x")).toMatch(/refused it: gas/);
  });
});
