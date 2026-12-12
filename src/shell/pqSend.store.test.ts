// PQ-SEND PS-2 (0.6.1): where the network keeps value at member accounts (TOK1B), Send, contract
// calls (FL join/withdraw, the contract reader, Hermes proposals) and the balance go through the
// member's post-quantum account (pq_call_*), approved at the Signature Ceremony; nothing reaches
// signing.broadcast. A network without the account stack keeps the wallet transaction path.
import { describe, it, expect, vi, afterEach, beforeEach } from "vitest";
import { store } from "./store";
import { bridge } from "../bridge";
import type { PqCallIo, PqCallReady } from "../wallet/pqCall";

const MEMBER = "0x" + "a1".repeat(20);
const FRIEND = "0x" + "f1".repeat(20);
const MARKET = "0x" + "3e".repeat(20);
const HASH = "0x" + "42".repeat(32);
const ceremony = { id: "cer-pq-1", origin: "local-user", kind: "personal_sign", chainId: 40204, decoded: { action: "sign message", cost: "", destination: "" }, requiresRawAck: false };

function ready(to: string, valueWei: string, data: string): PqCallReady {
  return {
    ceremony: ceremony as never,
    account: MEMBER,
    to,
    valueWei,
    data,
    deploying: false,
    paymaster: "0x" + "9a".repeat(20),
    maxCostWei: "1000",
    userOpHash: HASH,
    expiresInSecs: 540,
  };
}

interface Fake {
  io: PqCallIo;
  calls: { cmd: string; args?: Record<string, unknown> }[];
}

function fakeIo(opts: { available?: boolean; accountFails?: boolean; submitFails?: string; balanceWei?: string } = {}): Fake {
  const calls: Fake["calls"] = [];
  const io: PqCallIo = {
    mode: "tauri",
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
      calls.push({ cmd, args });
      switch (cmd) {
        case "pq_call_account":
          if (opts.accountFails) throw new Error("the keychain is not reachable");
          return {
            available: opts.available ?? true,
            reason: null,
            address: (opts.available ?? true) ? MEMBER : null,
            deployed: true,
            balanceWei: opts.balanceWei ?? "2500000000000000000",
            wallet: "0x" + "77".repeat(20),
          } as T;
        case "pq_call_prepare":
          return ready(String(args?.to), String(args?.valueWei), String(args?.data)) as T;
        case "sign_approve":
          return { sigHex: "0x" + "11".repeat(65) } as T;
        case "pq_call_submit":
          if (opts.submitFails) throw new Error(opts.submitFails);
          return { userOpHash: HASH } as T;
        case "pq_call_status":
          return { state: "included", success: true, transactionHash: "0x" + "cd".repeat(32), blockNumber: "42" } as T;
        default:
          return undefined as T;
      }
    },
  };
  return { io, calls };
}

let savedIo: typeof store.pqIo;
beforeEach(() => {
  savedIo = store.pqIo;
  store.pqPollMs = 0;
  store.setState({ walletReview: null, pqAddr: "", eoaLiquid: null });
});
afterEach(() => {
  vi.restoreAllMocks();
  store.pqIo = savedIo;
  store.pqPollMs = 3000;
  store.setState({ walletReview: null, pqAddr: "", eoaLiquid: null });
});

const cmds = (f: Fake) => f.calls.map((c) => c.cmd);

describe("Feature: Send goes from the member account on a TOK1B network", () => {
  it("Given the network has member accounts, then Send prepares execute(to, value, '') and stops at the review", async () => {
    const f = fakeIo();
    store.pqIo = async () => f.io;
    const eoa = vi.spyOn(bridge.wallet, "send");
    await store.walletSend(FRIEND, "1500000000000000000");
    expect(eoa).not.toHaveBeenCalled();
    const prep = f.calls.find((c) => c.cmd === "pq_call_prepare");
    expect(prep?.args).toEqual({ to: FRIEND, valueWei: "1500000000000000000", data: "0x" });
    const r = store.state.walletReview;
    expect(r?.kind).toBe("send");
    expect(r?.pq?.userOpHash).toBe(HASH);
    expect(r?.spendSummary).toContain("Send 1.5 SALT from your member account");
    expect(cmds(f)).not.toContain("sign_approve");
    expect(cmds(f)).not.toContain("pq_call_submit");
  });

  it("Given the member account cannot be read, then Send refuses and never falls back to a wallet transaction", async () => {
    const f = fakeIo({ accountFails: true });
    store.pqIo = async () => f.io;
    const eoa = vi.spyOn(bridge.wallet, "send");
    const toast = vi.spyOn(store, "toast");
    await store.walletSend(FRIEND, "1");
    expect(eoa).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
    expect(toast.mock.calls.at(-1)?.[0]).toMatch(/Send unavailable: .*keychain/);
  });

  it("Given a network without member accounts, then Send keeps the wallet transaction path", async () => {
    const f = fakeIo({ available: false });
    store.pqIo = async () => f.io;
    const eoa = vi.spyOn(bridge.wallet, "send").mockResolvedValue(ceremony as never);
    await store.walletSend(FRIEND, "1");
    expect(eoa).toHaveBeenCalledWith(FRIEND, "1");
    expect(cmds(f)).not.toContain("pq_call_prepare");
    expect(store.state.walletReview?.pq).toBeUndefined();
  });
});

describe("Feature: contract calls (FL join and withdraw) go from the member account", () => {
  it("Given an FL join with its bond, then it is prepared from the member account and proposeWrite is not used", async () => {
    const f = fakeIo();
    store.pqIo = async () => f.io;
    const eoa = vi.spyOn(bridge.contracts, "proposeWrite");
    // join(uint256,uint128,bytes32[]) = 0xb46d20fa
    await store.proposeContractCall({ address: MARKET, calldata: "0xb46d20fa" + "00".repeat(96), valueWei: "1000", label: "join(uint256,uint128,bytes32[])" });
    expect(eoa).not.toHaveBeenCalled();
    expect(f.calls.find((c) => c.cmd === "pq_call_prepare")?.args).toEqual({ to: MARKET, valueWei: "1000", data: "0xb46d20fa" + "00".repeat(96) });
    const r = store.state.walletReview;
    expect(r?.kind).toBe("contract-call");
    expect(r?.pq).toBeDefined();
  });

  it("Given core refuses the call (no code at the recipient), then the reason reaches the caller and no review opens", async () => {
    const f = fakeIo();
    f.io.invoke = (async (cmd: string) => {
      if (cmd === "pq_call_account") return { available: true, reason: null, address: MEMBER, deployed: true, balanceWei: "0", wallet: null };
      throw new Error("0xf1 has no code on this network. Nothing was signed or sent.");
    }) as PqCallIo["invoke"];
    store.pqIo = async () => f.io;
    await expect(store.proposeContractCall({ address: MARKET, calldata: "0x3ccfd60b", valueWei: "0", label: "withdraw()" })).rejects.toThrow(/has no code/);
    expect(store.state.walletReview).toBeNull();
  });
});

describe("Feature: approving and declining a member-account call", () => {
  it("Given approval, then the wallet signs in the ceremony, core submits, and signing.broadcast is never used", async () => {
    const f = fakeIo();
    store.pqIo = async () => f.io;
    const broadcast = vi.spyOn(bridge.signing, "broadcast");
    vi.spyOn(store, "refreshWallet").mockResolvedValue();
    vi.spyOn(store, "refreshActivity").mockResolvedValue();
    await store.walletSend(FRIEND, "1000000000000000000");
    await store.approveWalletReview();
    expect(broadcast).not.toHaveBeenCalled();
    const i = cmds(f).indexOf("sign_approve");
    expect(i).toBeGreaterThan(-1);
    expect(cmds(f)[i + 1]).toBe("pq_call_submit");
    expect(f.calls[i + 1]?.args).toEqual({ ceremonyId: "cer-pq-1", sigHex: "0x" + "11".repeat(65) });
    expect(store.state.walletReview).toBeNull();
    expect(store.state.activity[0]?.hash).toBe(HASH);
    expect(store.state.activity[0]?.amount).toContain("1 SALT");
  });

  it("Given the bundler refuses, then the call is cancelled and core's sentence is shown", async () => {
    const f = fakeIo({ submitFails: "The call was signed but not accepted: the sponsor refused. Nothing is on chain; you can start again." });
    store.pqIo = async () => f.io;
    const toast = vi.spyOn(store, "toast");
    await store.walletSend(FRIEND, "1");
    await store.approveWalletReview();
    expect(cmds(f)).toContain("pq_call_cancel");
    expect(store.state.walletReview).toBeNull();
    expect(toast.mock.calls.at(-1)?.[0]).toMatch(/Nothing is on chain/);
  });

  it("Given the member declines, then the ceremony is rejected, the prepared call dropped, and nothing submitted", async () => {
    const f = fakeIo();
    store.pqIo = async () => f.io;
    const reject = vi.spyOn(bridge.signing, "reject");
    await store.walletSend(FRIEND, "1");
    await store.rejectWalletReview();
    expect(cmds(f)).toEqual(expect.arrayContaining(["sign_reject", "pq_call_cancel"]));
    expect(cmds(f)).not.toContain("pq_call_submit");
    expect(reject).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
  });
});

describe("Feature: the wallet balance is the member account's", () => {
  it("Given a member account, then liquid is its balance and the wallet key's is kept beside it", async () => {
    const f = fakeIo({ balanceWei: "2500000000000000000" });
    store.pqIo = async () => f.io;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: "0x" + "77".repeat(20) });
    await store.refreshWallet();
    expect(store.state.liquid).toBe(2.5);
    expect(store.state.eoaLiquid).toBe(0);
    expect(store.state.pqAddr).toBe(MEMBER);
  });

  it("Given no member account stack, then liquid stays the wallet key's balance", async () => {
    const f = fakeIo({ available: false });
    store.pqIo = async () => f.io;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 3, claimable: -1, address: "0x" + "77".repeat(20) });
    await store.refreshWallet();
    expect(store.state.liquid).toBe(3);
    expect(store.state.pqAddr).toBe("");
    expect(store.state.eoaLiquid).toBeNull();
  });
});
