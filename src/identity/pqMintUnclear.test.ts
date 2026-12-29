// UI-RECONCILE-066 (#1989): an unclear send is "sent, outcome unknown", never a failure.
// Given Core answers the mint submit with `outcomeUnknown`, when the card follows it, then it asks
// for the receipt and, when the receipt cannot be read (Citrate's gate refuses an anonymous receipt
// read with -32001) or the send was unclear, it reads the chain (MemberSBTv2 through
// membership_standing). Once the token shows, the card says so, stops, and the member is never
// asked to check an operation hash by hand.
import { describe, expect, it } from "vitest";
import { CHAIN_POLL_MS, approvePqMint, checkSentMint, keepChecking, mintPollMs, statusLine, type PqMintReady, type PqMintStatus } from "./pqMint";
import type { StarkIo } from "./starkMembership";

const HASH = "0x" + "cd".repeat(32);
const GATE_REFUSAL = { message: "Core could not read the mint's status: Citrate's gate refused the request. This says nothing about the mint itself; Core will ask again.", detail: "bundler: -32001 unauthorized" };

function io(answers: Record<string, unknown>, throws: Record<string, unknown> = {}): { io: StarkIo; calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    io: {
      mode: "tauri",
      async invoke<T>(cmd: string): Promise<T> {
        calls.push(cmd);
        if (cmd in throws) throw throws[cmd];
        return answers[cmd] as T;
      },
      async listen() {
        return () => undefined;
      },
    },
  };
}

const READY: PqMintReady = {
  ceremony: {
    id: "c1", chainId: 40204, origin: "local-user", kind: "personal_sign", requiresRawAck: false,
    decoded: { action: "Sign 32 raw bytes (binary message)", cost: "no funds moved", destination: "local-user" },
  },
  account: "0x" + "11".repeat(20), deploying: false, mintContract: "0x" + "22".repeat(20),
  paymaster: "0x" + "33".repeat(20), userOpHash: HASH, maxCostWei: "100", proofBytes: 1200,
  proveMs: 90, expiresInSecs: 120,
};

describe("an unclear send", () => {
  it("approve returns the hash with outcomeUnknown instead of throwing", async () => {
    const { io: s } = io({ sign_approve: { sigHex: "0x" + "11".repeat(65) }, membership_pq_mint_submit: { userOpHash: HASH, validUntilSecs: 100, outcomeUnknown: true, detail: "bundler: unreachable" } });
    const sent = await approvePqMint(s, READY);
    expect(sent).toEqual({ userOpHash: HASH, validUntilSecs: 100, outcomeUnknown: true });
  });

  it("an older Core without the field reads as a clear send", async () => {
    const { io: s } = io({ sign_approve: { sigHex: "0x11" }, membership_pq_mint_submit: { userOpHash: HASH, validUntilSecs: 5 } });
    expect((await approvePqMint(s, READY)).outcomeUnknown).toBe(false);
  });

  it("a refused receipt read falls back to the chain, and a token on chain ends the wait", async () => {
    const { io: s } = io({}, { membership_pq_mint_status: GATE_REFUSAL });
    let chainReads = 0;
    const c = await checkSentMint(s, HASH, null, false, async () => {
      chainReads += 1;
      return true;
    });
    expect(chainReads).toBe(1);
    expect(c.minted).toBe(true);
    expect(c.receiptUnread).toBe(true);
    expect(c.status).toBeNull();
    expect(keepChecking(c.status, "waiting", 1000, 1010, c.minted)).toBe(false);
    const line = statusLine(c.status, HASH, "waiting", false, { minted: true });
    expect(line).toContain("member token is on the network");
    expect(line).not.toMatch(/check the status|-32001|unauthorized/);
  });

  it("an unclear send reads the chain even when the receipt says pending, and keeps checking while not minted", async () => {
    const pending: PqMintStatus = { state: "pending" };
    const { io: s } = io({ membership_pq_mint_status: pending });
    const c = await checkSentMint(s, HASH, null, true, async () => false);
    expect(c.minted).toBe(false);
    expect(c.status).toEqual(pending);
    expect(keepChecking(c.status, "waiting", 1000, 1010, c.minted)).toBe(true);
    const line = statusLine(null, HASH, "waiting", true, { unknown: true });
    expect(line).toContain("watching the network for your member token");
    expect(line).toContain("Core keeps checking");
    expect(line).not.toMatch(/failed|check the status|operation hash yourself/);
  });

  it("a clear send with a readable receipt does not read the chain", async () => {
    const { io: s } = io({ membership_pq_mint_status: { state: "pending" } });
    let chainReads = 0;
    await checkSentMint(s, HASH, null, false, async () => {
      chainReads += 1;
      return null;
    });
    expect(chainReads).toBe(0);
  });

  it("a failed chain read is unknown, never 'not minted', and the receipt refusal stays for the diagnostics", async () => {
    const { io: s } = io({}, { membership_pq_mint_status: GATE_REFUSAL });
    const c = await checkSentMint(s, HASH, null, true, async () => {
      throw new Error("rpc down");
    });
    expect(c.minted).toBeNull();
    expect(c.receiptError).toBe(GATE_REFUSAL);
    const line = statusLine(null, HASH, "waiting", true, { receiptUnread: true });
    expect(line).toContain("watching the network for your member token");
  });

  it("asks the chain on a slower clock than the receipt", () => {
    expect(mintPollMs({ unknown: false, receiptUnread: false })).toBe(4000);
    expect(mintPollMs({ unknown: true, receiptUnread: false })).toBe(CHAIN_POLL_MS);
    expect(mintPollMs({ unknown: false, receiptUnread: true })).toBe(CHAIN_POLL_MS);
    expect(CHAIN_POLL_MS).toBeGreaterThanOrEqual(10_000);
  });
});
