// PQ-SEND PS-2: the member-account call's wire calls and the lines the member approves.
import { describe, it, expect } from "vitest";
import { approvePqCall, callStatusLine, callSummary, cancelPqCall, loadPqCallAccount, preparePqCall, saltFromWei, saltText, type PqCallIo, type PqCallReady } from "./pqCall";

const r: PqCallReady = {
  ceremony: { id: "c1" } as never,
  account: "0x" + "a1".repeat(20),
  to: "0x" + "f1".repeat(20),
  valueWei: "1500000000000000000",
  data: "0x",
  deploying: false,
  paymaster: "0x" + "9a".repeat(20),
  maxCostWei: "1",
  userOpHash: "0x" + "42".repeat(32),
  expiresInSecs: 540,
};

function io(mode: "sim" | "tauri" = "tauri") {
  const calls: [string, Record<string, unknown> | undefined][] = [];
  const x: PqCallIo = {
    mode,
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>) => {
      calls.push([cmd, args]);
      if (cmd === "sign_approve") return { sigHex: "0xabc" } as T;
      if (cmd === "pq_call_submit") return { userOpHash: r.userOpHash } as T;
      return undefined as T;
    },
  };
  return { x, calls };
}

describe("amounts", () => {
  it("SALT text is exact (no float rounding) and SALT numbers come only from wei strings", () => {
    expect(saltText("1500000000000000000")).toBe("1.5");
    expect(saltText("1")).toBe("0.000000000000000001");
    expect(saltText("2000000000000000000")).toBe("2");
    expect(saltFromWei("2500000000000000000")).toBe(2.5);
    expect(saltFromWei(null)).toBeNull();
    expect(saltFromWei("1e18")).toBeNull();
  });
});

describe("what the member approves", () => {
  it("a plain send names the amount, both addresses, the sponsor and the hash", () => {
    const lines = callSummary(r, "Send SALT").join(" ");
    expect(lines).toContain(`Send 1.5 SALT from your member account ${r.account} to ${r.to}`);
    expect(lines).toContain(r.paymaster);
    expect(lines).toContain(r.userOpHash);
    expect(lines).not.toContain("creates your member account");
  });

  it("a contract call names the target, the selector, the value and a first-op deploy", () => {
    const lines = callSummary({ ...r, data: "0xb46d20fa" + "00".repeat(96), valueWei: "1000", deploying: true }, "Contract call · join").join(" ");
    expect(lines).toContain("calldata 0xb46d20fa, 100 bytes");
    expect(lines).toContain("It sends 0.000000000000001 SALT with the call.");
    expect(lines).toContain("creates your member account");
    expect(callSummary({ ...r, data: "0x3ccfd60b", valueWei: "0" }, "withdraw").join(" ")).toContain("It moves no SALT.");
  });

  it("the copy claims no wallet kind the app does not have (core#425 tripwire words)", () => {
    const text = [callSummary(r, "Send SALT"), callSummary({ ...r, data: "0x3ccfd60b" }, "x"), callStatusLine("Send", null, r.userOpHash)].flat().join(" ");
    expect(text).not.toMatch(/smart[ -]?(wallet|account)|ERC-?4337|\bUserOps?\b|counterfactual|deploys? lazily/i);
  });
});

describe("wire calls", () => {
  it("prepare sends exactly to, valueWei and data; approve signs in the ceremony then submits", async () => {
    const { x, calls } = io();
    await preparePqCall(x, r.to, r.valueWei, "0x");
    expect(calls[0]).toEqual(["pq_call_prepare", { to: r.to, valueWei: r.valueWei, data: "0x" }]);
    expect(await approvePqCall(x, r, false)).toBe(r.userOpHash);
    expect(calls.slice(1)).toEqual([
      ["sign_approve", { id: "c1", rawAck: false }],
      ["pq_call_submit", { ceremonyId: "c1", sigHex: "0xabc" }],
    ]);
  });

  it("cancel rejects the ceremony and drops the prepared call", async () => {
    const { x, calls } = io();
    await cancelPqCall(x, r);
    expect(calls.map((c) => c[0])).toEqual(["sign_reject", "pq_call_cancel"]);
  });

  it("the web preview has no member account and cannot prepare", async () => {
    const { x, calls } = io("sim");
    expect((await loadPqCallAccount(x)).available).toBe(false);
    await expect(preparePqCall(x, r.to, "1", "0x")).rejects.toThrow(/desktop app/);
    expect(calls).toEqual([]);
  });

  it("status lines say pending, included, or included but reverted", () => {
    expect(callStatusLine("Send", { state: "pending" }, "0xh")).toContain("Waiting");
    expect(callStatusLine("Send", { state: "included", success: true, transactionHash: "0xt", blockNumber: "9" }, "0xh")).toContain("included in block 9");
    expect(callStatusLine("Send", { state: "included", success: false, transactionHash: "0xt", blockNumber: "9" }, "0xh")).toContain("reverted");
  });
});
