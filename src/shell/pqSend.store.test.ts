// PQ-SEND PS-2 (0.6.1): where the network keeps value at member accounts (TOK1B), Send, contract
// calls (FL join/withdraw, the contract reader, Hermes proposals) and the balance go through the
// member's post-quantum account (pq_call_*), approved at the Signature Ceremony; nothing reaches
// signing.broadcast. A network without the account stack keeps the wallet transaction path.
import { describe, it, expect, vi, afterEach, beforeEach } from "vitest";
import { toFunctionSelector } from "viem";
import { store } from "./store";
import { bridge } from "../bridge";
import { NO_MEMBER_ACCOUNT, type PqCallIo, type PqCallReady } from "../wallet/pqCall";
import { clearUiErrors, getUiErrors } from "./errorRing";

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
    // Core's decode of the call (these fixtures are calls core understands).
    review: { action: data === "0x" ? `Send ${valueWei} wei to ${to}` : `Call ${data.slice(0, 10)} on ${to}`, destination: to, valueWei, selector: data === "0x" ? null : data.slice(0, 10), data, requiresRawAck: false, origin: "local-user" },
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
  store.setState({ walletReview: null, pqAddr: "", eoaLiquid: null, pqRoute: "none", pqUnresolved: null, sendNotice: null, activity: [] });
  clearUiErrors();
  // One follower per operation hash: a follower an earlier test left waiting must not stand in
  // for the one under test.
  (store as unknown as { pqFollowing?: Set<string> }).pqFollowing?.clear();
});
afterEach(() => {
  vi.restoreAllMocks();
  store.pqIo = savedIo;
  store.pqPollMs = 3000;
  store.pqPollTries = 20;
  store.pqUnconfirmedPollTries = 40;
  store.setState({ walletReview: null, pqAddr: "", eoaLiquid: null, pqRoute: "none", pqUnresolved: null, sendNotice: null });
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

// ------------------------------------------------------------------ SEND-FIX (0.6.2)

const WALLET_KEY = "0x" + "77".repeat(20);
const INCLUDED = { state: "included", success: true, transactionHash: "0x" + "cd".repeat(32), blockNumber: "42" };

/** A scripted core: each command answers from `on`, and every call is recorded. */
function scripted(on: Record<string, (args?: Record<string, unknown>) => unknown>): Fake {
  const calls: Fake["calls"] = [];
  const io: PqCallIo = {
    mode: "tauri",
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
      calls.push({ cmd, args });
      const f = on[cmd];
      return (f ? await f(args) : undefined) as T;
    },
  };
  return { io, calls };
}

const account = (over: Record<string, unknown> = {}) => ({ available: true, reason: null, address: MEMBER, deployed: true, balanceWei: "2500000000000000000", wallet: WALLET_KEY, unresolved: null, ...over });
const count = (f: Fake, cmd: string) => f.calls.filter((c) => c.cmd === cmd).length;
const settle = () => new Promise((res) => setTimeout(res, 20));

describe("Feature (SEND-FIX B1): with no member account the send says the real reason", () => {
  it("Given a member-account network and no member account, then Send names the mint, asks core to build nothing, and never mentions a balance", async () => {
    const f = scripted({ pq_call_account: () => account({ address: null, deployed: false, balanceWei: null }) });
    store.pqIo = async () => f.io;
    const eoa = vi.spyOn(bridge.wallet, "send");
    const toast = vi.spyOn(store, "toast");
    await store.walletSend(FRIEND, "1000000000000000000");
    expect(eoa).not.toHaveBeenCalled();
    expect(cmds(f)).not.toContain("pq_call_prepare");
    expect(store.state.walletReview).toBeNull();
    const text = store.state.sendNotice?.text ?? "";
    expect(text).toContain(NO_MEMBER_ACCOUNT);
    expect(text).toContain("Nothing was signed or sent.");
    expect(text).not.toMatch(/balance/i);
    expect(toast.mock.calls.at(-1)?.[0]).toBe(text);
    expect(store.state.pqRoute).toBe("no-account");
  });

  it("Given no member account, then the wallet read folds the route and keeps the wallet key out of the member balance", async () => {
    const f = scripted({ pq_call_account: () => account({ address: null, deployed: false, balanceWei: null }) });
    store.pqIo = async () => f.io;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    await store.refreshWallet();
    expect(store.state.pqRoute).toBe("no-account");
    expect(store.state.pqAddr).toBe("");
    expect(store.state.eoaLiquid).toBeNull();
  });

  it("Given a member account that is not on the network yet, then the route says so (Receive and Send read it)", async () => {
    const f = scripted({ pq_call_account: () => account({ deployed: false, balanceWei: "0" }) });
    store.pqIo = async () => f.io;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    await store.refreshWallet();
    expect(store.state.pqRoute).toBe("not-deployed");
    expect(store.state.pqAddr).toBe(MEMBER);
  });

  it("Given the account read fails, then the route is unread: nothing is assumed about gas or a receive address", async () => {
    const f = scripted({
      pq_call_account: () => {
        throw new Error("the keychain is not reachable");
      },
    });
    store.pqIo = async () => f.io;
    store.setState({ pqRoute: "ready" });
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    await store.refreshWallet();
    expect(store.state.pqRoute).toBe("unread");
  });

  it("Given a ready account and a network without member accounts, then the route is ready and none", async () => {
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 3, claimable: -1, address: WALLET_KEY });
    const ready1 = scripted({ pq_call_account: () => account() });
    store.pqIo = async () => ready1.io;
    await store.refreshWallet();
    expect(store.state.pqRoute).toBe("ready");
    const none = scripted({ pq_call_account: () => account({ available: false, address: null }) });
    store.pqIo = async () => none.io;
    await store.refreshWallet();
    expect(store.state.pqRoute).toBe("none");
  });
});

describe("Feature (SEND-FIX B8): a refusal is plain copy, with the service's code only under Details", () => {
  it("Given the sponsor refuses, then the notice is core's sentence, the code is its detail, and the toast carries no code", async () => {
    const f = scripted({
      pq_call_account: () => account(),
      pq_call_prepare: () => {
        throw { message: "Citrate's sponsor pays for this only for a member whose identity check (KYC) is current. Nothing was signed or sent.", detail: "sponsor: -32001 kyc_refused" };
      },
    });
    store.pqIo = async () => f.io;
    const toast = vi.spyOn(store, "toast");
    await store.walletSend(FRIEND, "1");
    const n = store.state.sendNotice;
    expect(n?.text).toBe("Send unavailable: Citrate's sponsor pays for this only for a member whose identity check (KYC) is current. Nothing was signed or sent.");
    expect(n?.detail).toBe("sponsor: -32001 kyc_refused");
    for (const [line] of toast.mock.calls) expect(String(line)).not.toMatch(/-32001|kyc_refused/);
    // The code is kept for a support report (local diagnostics ring), not lost.
    expect(getUiErrors().join(" ")).toContain("sponsor: -32001 kyc_refused");
  });

  it("Given a new attempt, then the earlier notice is cleared before anything is shown", async () => {
    store.setState({ sendNotice: { text: "old", detail: "old-code" } });
    const f = fakeIo();
    store.pqIo = async () => f.io;
    await store.walletSend(FRIEND, "1");
    expect(store.state.sendNotice).toBeNull();
    expect(store.state.walletReview?.kind).toBe("send");
  });

  it("Given the bundler answers with a refusal after signing, then the sentence is shown without its code", async () => {
    const f = scripted({
      pq_call_account: () => account(),
      pq_call_prepare: (a) => ready(String(a?.to), String(a?.valueWei), String(a?.data)),
      sign_approve: () => ({ sigHex: "0x" + "11".repeat(65) }),
      pq_call_submit: () => {
        throw { message: "The call was signed but not accepted: the account's signature did not verify. Nothing is on chain; you can start again.", detail: "bundler: -32507 AA24 signature error" };
      },
    });
    store.pqIo = async () => f.io;
    await store.walletSend(FRIEND, "1");
    await store.approveWalletReview();
    expect(store.state.walletReview).toBeNull();
    expect(store.state.sendNotice?.text).toMatch(/^Send SALT: The call was signed but not accepted/);
    expect(store.state.sendNotice?.text).not.toMatch(/-32507|AA24/);
    expect(store.state.sendNotice?.detail).toBe("bundler: -32507 AA24 signature error");
    expect(store.state.pqUnresolved).toBeNull();
    expect(store.state.activity[0]?.hash).not.toBe(HASH);
  });
});

describe("Feature (LASTWORK F-11): a send whose bundler answer is lost is followed, and cannot go out twice", () => {
  const NOTE = `The call was signed and sent, but Core could not read the bundler's answer. It may have been accepted. Core is checking operation ${HASH} and will show the outcome. Do not send it again until then.`;

  /** Core after a lost answer: the op is pending until `landed` is set. */
  function lostAnswer(state: { landed: boolean; coreRecord: boolean }) {
    return scripted({
      pq_call_account: () => account({ unresolved: state.coreRecord && !state.landed ? { userOpHash: HASH, to: FRIEND, valueWei: "1000000000000000000", transfer: true, sentAtSecs: 1_800_000_000 } : null }),
      pq_call_prepare: (a) => ready(String(a?.to), String(a?.valueWei), String(a?.data)),
      sign_approve: () => ({ sigHex: "0x" + "11".repeat(65) }),
      pq_call_submit: () => ({ userOpHash: HASH, confirmed: false, note: NOTE, detail: "bundler: unreachable: connection reset" }),
      pq_call_status: () => (state.landed ? INCLUDED : { state: "pending" }),
    });
  }

  it("Given the answer is lost, then the send is kept as unconfirmed (not failed, not cancelled), shown, and followed by its hash", async () => {
    const st = { landed: false, coreRecord: true };
    const f = lostAnswer(st);
    store.pqIo = async () => f.io;
    store.pqUnconfirmedPollTries = 3;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    vi.spyOn(store, "refreshActivity").mockResolvedValue();
    await store.walletSend(FRIEND, "1000000000000000000");
    await store.approveWalletReview();
    // Not closed as failed: no cancel, the review is gone, the hash is kept and shown.
    expect(cmds(f)).not.toContain("pq_call_cancel");
    expect(store.state.walletReview).toBeNull();
    expect(store.state.pqUnresolved?.hash).toBe(HASH);
    expect(store.state.activity[0]?.hash).toBe(HASH);
    expect(store.state.activity[0]?.kind).toBe("Send SALT · unconfirmed");
    expect(store.state.sendNotice?.text).toBe(NOTE);
    expect(store.state.sendNotice?.detail).toBe("bundler: unreachable: connection reset");
    // The hash is followed (bounded): the status command is asked for it.
    await settle();
    expect(count(f, "pq_call_status")).toBeGreaterThan(0);
    expect(f.calls.find((c) => c.cmd === "pq_call_status")?.args).toEqual({ userOpHash: HASH });
    expect(count(f, "pq_call_status")).toBeLessThanOrEqual(3);
  });

  it("Given the unconfirmed send then lands, then its real outcome replaces the notice and the hold ends", async () => {
    const st = { landed: false, coreRecord: true };
    const f = lostAnswer(st);
    store.pqIo = async () => f.io;
    store.pqPollMs = 5;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    vi.spyOn(store, "refreshActivity").mockResolvedValue();
    await store.walletSend(FRIEND, "1000000000000000000");
    await store.approveWalletReview();
    expect(store.state.pqUnresolved?.hash).toBe(HASH);
    st.landed = true;
    await new Promise((res) => setTimeout(res, 60));
    expect(store.state.pqUnresolved).toBeNull();
    expect(store.state.sendNotice?.text).toContain("included in block 42");
    expect(store.state.sendNotice?.detail).toBeNull();
  });

  it("Given a retry while the earlier send is unresolved, then nothing is signed or submitted again (it cannot send twice)", async () => {
    const st = { landed: false, coreRecord: false };
    const f = lostAnswer(st);
    store.pqIo = async () => f.io;
    store.pqUnconfirmedPollTries = 0;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    vi.spyOn(store, "refreshActivity").mockResolvedValue();
    await store.walletSend(FRIEND, "1000000000000000000");
    await store.approveWalletReview();
    await settle();
    expect(count(f, "pq_call_submit")).toBe(1);

    // The member tries the same send again, three times.
    for (let i = 0; i < 3; i++) {
      await store.walletSend(FRIEND, "1000000000000000000");
      expect(store.state.walletReview).toBeNull();
      expect(store.state.sendNotice?.text).toContain(HASH);
      expect(store.state.sendNotice?.text).toContain("nothing goes out twice");
    }
    expect(count(f, "pq_call_prepare")).toBe(1);
    expect(count(f, "sign_approve")).toBe(1);
    expect(count(f, "pq_call_submit")).toBe(1);
    // A contract call is held back by the same rule.
    await expect(store.proposeContractCall({ address: MARKET, calldata: "0x3ccfd60b", valueWei: "0", label: "withdraw()" })).rejects.toThrow(/nothing goes out twice/);
    expect(count(f, "pq_call_prepare")).toBe(1);
  });

  it("Given the earlier send did land, then the retry is stopped once with the real outcome, and only a deliberate new send goes on", async () => {
    const st = { landed: false, coreRecord: false };
    const f = lostAnswer(st);
    store.pqIo = async () => f.io;
    store.pqUnconfirmedPollTries = 0;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    vi.spyOn(store, "refreshActivity").mockResolvedValue();
    await store.walletSend(FRIEND, "1000000000000000000");
    await store.approveWalletReview();
    await settle();
    st.landed = true;

    await store.walletSend(FRIEND, "1000000000000000000");
    expect(store.state.walletReview).toBeNull();
    expect(store.state.sendNotice?.text).toContain("did go through");
    expect(store.state.sendNotice?.text).toContain("block 42");
    expect(store.state.sendNotice?.text).toContain("only if you mean to send a second time");
    expect(count(f, "pq_call_prepare")).toBe(1);
    expect(count(f, "pq_call_submit")).toBe(1);
    expect(store.state.pqUnresolved).toBeNull();

    // Told once. A send the member now starts on purpose is theirs to make.
    await store.walletSend(FRIEND, "1000000000000000000");
    expect(count(f, "pq_call_prepare")).toBe(2);
    expect(store.state.walletReview?.kind).toBe("send");
    expect(count(f, "pq_call_submit")).toBe(1);
  });

  it("Given core holds the record, then core decides whether a pending earlier send still blocks (it knows when it can no longer land)", async () => {
    const f = scripted({
      pq_call_account: () => account(),
      pq_call_status: () => ({ state: "pending" }),
      pq_call_prepare: () => {
        throw { message: `Your earlier send of 1 SALT to ${FRIEND} (operation ${HASH}) was sent, but Core has not seen its outcome yet, and it can still be included. Nothing new was signed or sent.`, detail: null };
      },
    });
    store.pqIo = async () => f.io;
    store.setState({ pqUnresolved: { hash: HASH, to: FRIEND, valueWei: "1000000000000000000", label: "send of 1 SALT", sentAtMs: Date.now(), fromCore: true } });
    await store.walletSend(FRIEND, "1000000000000000000");
    expect(count(f, "pq_call_prepare")).toBe(1);
    expect(store.state.walletReview).toBeNull();
    expect(store.state.sendNotice?.text).toContain("it can still be included");
    expect(cmds(f)).not.toContain("sign_approve");
  });

  it("Given a restart, then core's record is shown again, new sends are held, and the hash is followed", async () => {
    const st = { landed: false, coreRecord: true };
    const f = lostAnswer(st);
    store.pqIo = async () => f.io;
    store.pqUnconfirmedPollTries = 2;
    vi.spyOn(bridge.wallet, "balances").mockResolvedValue({ liquid: 0, claimable: -1, address: WALLET_KEY });
    vi.spyOn(store, "refreshActivity").mockResolvedValue();
    // A fresh session: nothing in state, the record only in core.
    expect(store.state.pqUnresolved).toBeNull();
    await store.refreshWallet();
    expect(store.state.pqUnresolved).toMatchObject({ hash: HASH, to: FRIEND, fromCore: true, label: "send of 1 SALT" });
    await settle();
    expect(f.calls.find((c) => c.cmd === "pq_call_status")?.args).toEqual({ userOpHash: HASH });
    // Core settles it (lapsed or included): the next read clears the hold.
    st.coreRecord = false;
    await store.refreshWallet();
    expect(store.state.pqUnresolved).toBeNull();
  });

  it("Given an agent's contract call loses its answer, then the agent is told the outcome is unknown, never that it failed or succeeded", async () => {
    const st = { landed: false, coreRecord: false };
    const f = lostAnswer(st);
    store.pqIo = async () => f.io;
    store.pqUnconfirmedPollTries = 0;
    await store.proposeContractCall({ address: MARKET, calldata: "0x3ccfd60b", valueWei: "0", label: "withdraw()" });
    const seen: unknown[][] = [];
    const r = store.state.walletReview;
    if (!r) throw new Error("no review");
    store.setState({ walletReview: { ...r, onResolved: (...a: unknown[]) => void seen.push(a) } });
    await store.approveWalletReview();
    expect(seen).toHaveLength(1);
    expect(seen[0]?.[0]).toBe(false);
    expect(seen[0]?.[2]).toMatchObject({ kind: "outcome-unknown", txHash: null });
  });
});

// 0.6.2 hardening: a member-account contract call is reviewed decoded, or raw with the
// acknowledgement; the review names who asked.
describe("Feature: a member-account contract call is reviewed decoded, or raw with the acknowledgement", () => {
  // A function core's decoder does not know; the label's selector matches the calldata.
  const RAW = toFunctionSelector("run()") + "ab".repeat(8);
  const rawReady = (a?: Record<string, unknown>): PqCallReady => ({
    ...ready(String(a?.to), String(a?.valueWei), String(a?.data)),
    review: { action: "Unrecognized", destination: String(a?.to), valueWei: String(a?.valueWei), selector: String(a?.data).slice(0, 10), data: String(a?.data), requiresRawAck: true, origin: typeof a?.origin === "string" ? a.origin : "local-user" },
  });

  it("Given core could not decode the call, then Approve does nothing until the raw acknowledgement is given", async () => {
    const f = scripted({
      pq_call_account: () => account(),
      pq_call_prepare: (a) => rawReady(a),
      sign_approve: () => ({ sigHex: "0x" + "11".repeat(65) }),
      pq_call_submit: () => ({ userOpHash: HASH }),
      // The store follows the sent call to its outcome.
      pq_call_status: () => ({ state: "included", success: true, transactionHash: "0x" + "cd".repeat(32), blockNumber: "42" }),
    });
    store.pqIo = async () => f.io;
    vi.spyOn(store, "refreshWallet").mockResolvedValue();
    vi.spyOn(store, "refreshActivity").mockResolvedValue();
    await store.proposeContractCall({ address: MARKET, calldata: RAW, valueWei: "0", label: "run()", origin: "agent:hermes" });
    const r = store.state.walletReview;
    expect(r?.view.requiresRawAck).toBe(true);
    expect(r?.view.origin).toBe("agent:hermes");
    expect(r?.spendSummary).toMatch(/cannot decode this call/i);
    expect(r?.spendSummary).toContain(RAW);
    expect(f.calls.find((c) => c.cmd === "pq_call_prepare")?.args).toEqual({ to: MARKET, valueWei: "0", data: RAW, origin: "agent:hermes" });
    // No acknowledgement: nothing is signed, nothing is submitted, the review stays open.
    await store.approveWalletReview();
    expect(count(f, "sign_approve")).toBe(0);
    expect(count(f, "pq_call_submit")).toBe(0);
    expect(store.state.walletReview).not.toBeNull();
    // With it, core's submit receives the acknowledgement.
    await store.approveWalletReview(true);
    expect(f.calls.find((c) => c.cmd === "pq_call_submit")?.args).toEqual({ ceremonyId: "cer-pq-1", sigHex: "0x" + "11".repeat(65), rawAck: true });
  });

  it("Given a call from the member's own button, then no origin is named to core (core reads it as the member)", async () => {
    const f = scripted({ pq_call_account: () => account(), pq_call_prepare: (a) => rawReady(a) });
    store.pqIo = async () => f.io;
    await store.proposeContractCall({ address: MARKET, calldata: RAW, valueWei: "0", label: "run()" });
    expect(f.calls.find((c) => c.cmd === "pq_call_prepare")?.args).toEqual({ to: MARKET, valueWei: "0", data: RAW });
    expect(store.state.walletReview?.view.origin).toBe("local-user");
  });
});
