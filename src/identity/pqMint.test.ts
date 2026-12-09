import { describe, expect, it } from "vitest";
import { STARK_PROGRESS_EVENT, type StarkIo, type StarkStage } from "./starkMembership";
import {
  NO_GUARDIANS_WARNING,
  approvePqMint,
  cancelPqMint,
  mintSummary,
  preparePqMint,
  statusLine,
  type PqMintReady,
} from "./pqMint";

const ATTESTOR = "0x" + "ab".repeat(20);

const READY: PqMintReady = {
  ceremony: {
    id: "7",
    origin: "local-user",
    kind: "personal_sign",
    chainId: 40204,
    decoded: { action: "Sign 32 raw bytes (binary message)", cost: "no funds moved", destination: "local-user" },
    requiresRawAck: false,
  },
  account: "0x" + "11".repeat(20),
  deploying: true,
  mintContract: "0x" + "b7".repeat(20),
  paymaster: "0x" + "9a".repeat(20),
  maxCostWei: "1000",
  userOpHash: "0x" + "cd".repeat(32),
  proofBytes: 627_634,
  proveMs: 180,
  expiresInSecs: 600,
};

function fakeIo(answers: Record<string, unknown>, mode: "tauri" | "sim" = "tauri") {
  const calls: { cmd: string; args?: Record<string, unknown> }[] = [];
  const state = { unlistened: 0 };
  const io: StarkIo = {
    mode,
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args });
      const a = answers[cmd];
      if (a instanceof Error) throw a;
      return a as T;
    },
    listen: async (event: string, _cb: (s: StarkStage) => void) => {
      expect(event).toBe(STARK_PROGRESS_EVENT);
      return () => {
        state.unlistened++;
      };
    },
  };
  return { io, calls, state };
}

describe("mintSummary", () => {
  it("says what the operation does, who pays and what is signed", () => {
    const s = mintSummary(READY).join("\n");
    expect(s).toContain(READY.account);
    expect(s).toContain(READY.mintContract);
    expect(s).toContain(`paymaster ${READY.paymaster}`);
    expect(s).toContain("You pay nothing");
    expect(s).toContain("creates your post-quantum account");
    expect(s).toContain(READY.userOpHash);
    expect(s).toContain("613 KB");
  });

  it("does not claim a deployment for a deployed account", () => {
    expect(mintSummary({ ...READY, deploying: false }).join("\n")).not.toContain("creates your post-quantum account");
  });

  it("warns plainly that there is no recovery without guardians", () => {
    expect(NO_GUARDIANS_WARNING).toContain("cannot be recovered");
  });
});

describe("the mint calls", () => {
  it("refuses outside the desktop app and a malformed attestor, before calling core", async () => {
    const sim = fakeIo({}, "sim");
    await expect(preparePqMint(sim.io, ATTESTOR, () => {})).rejects.toThrow("desktop app");
    const t = fakeIo({});
    await expect(preparePqMint(t.io, "0x12", () => {})).rejects.toThrow("attestor");
    expect(t.calls).toEqual([]);
  });

  it("prepares through core and always unlistens", async () => {
    const ok = fakeIo({ membership_pq_mint_prepare: READY });
    await expect(preparePqMint(ok.io, ` ${ATTESTOR} `, () => {})).resolves.toEqual(READY);
    expect(ok.calls).toEqual([{ cmd: "membership_pq_mint_prepare", args: { attestor: ATTESTOR } }]);
    expect(ok.state.unlistened).toBe(1);

    const bad = fakeIo({ membership_pq_mint_prepare: new Error("the sponsor refused") });
    await expect(preparePqMint(bad.io, ATTESTOR, () => {})).rejects.toThrow("the sponsor refused");
    expect(bad.state.unlistened).toBe(1);
  });

  it("approves the ceremony first, then hands its signature to core to finish and send", async () => {
    const f = fakeIo({
      sign_approve: { sigHex: "ab".repeat(65), kind: "personal_sign" },
      membership_pq_mint_submit: { userOpHash: READY.userOpHash },
    });
    await expect(approvePqMint(f.io, READY)).resolves.toBe(READY.userOpHash);
    expect(f.calls).toEqual([
      { cmd: "sign_approve", args: { id: "7", rawAck: false } },
      { cmd: "membership_pq_mint_submit", args: { ceremonyId: "7", sigHex: "ab".repeat(65) } },
    ]);
  });

  it("sends nothing when the ceremony approval fails", async () => {
    const f = fakeIo({ sign_approve: new Error("wallet locked") });
    await expect(approvePqMint(f.io, READY)).rejects.toThrow("wallet locked");
    expect(f.calls.map((c) => c.cmd)).toEqual(["sign_approve"]);
  });

  it("cancel rejects the ceremony and drops the prepared mint, even if the reject fails", async () => {
    const f = fakeIo({ sign_reject: new Error("already gone"), membership_pq_mint_cancel: null });
    await expect(cancelPqMint(f.io, READY)).rejects.toThrow("already gone");
    expect(f.calls.map((c) => c.cmd)).toEqual(["sign_reject", "membership_pq_mint_cancel"]);
  });
});

describe("statusLine", () => {
  it("is honest about pending, minted and reverted", () => {
    expect(statusLine(null, "0xh")).toContain("Waiting");
    expect(statusLine({ state: "pending" }, "0xh")).toContain("Waiting");
    expect(statusLine({ state: "included", success: true, transactionHash: "0xt", blockNumber: "9" }, "0xh")).toBe(
      "Minted in block 9 (transaction 0xt).",
    );
    expect(statusLine({ state: "included", success: false, transactionHash: "0xt", blockNumber: "9" }, "0xh")).toContain(
      "no membership was minted",
    );
  });
});
