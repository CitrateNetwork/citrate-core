// Join-8 — the Activate-validator step in the store: resume after quit, the skip path, the
// S6 → S7 hand-off, and NO SILENT SIGNING (Rule 3: activation only OPENS the Signature Ceremony;
// the member approves it there).
import { describe, it, expect, vi, beforeEach } from "vitest";
import type { ActivationStatusView } from "../bridge/domains";

const WEI_32K = (32000n * 10n ** 18n).toString();
const WALLET = "0x1111111111111111111111111111111111111111";

function readyStatus(over: Partial<ActivationStatusView> = {}): ActivationStatusView {
  return {
    bondAddress: "0x2222222222222222222222222222222222222222",
    bondDeployed: true,
    bondActivated: false,
    principalWei: WEI_32K,
    unlockBlock: 16_200_000,
    unlockTimestamp: 1_822_000_000,
    bondUnlocked: false, // still locked: activation is offered only inside the lock (chain#331)
    memberTokenId: "4",
    membershipActive: true,
    validatorPubkey: "0x" + "07".repeat(32),
    pubkeySource: "node",
    nodeKeyReady: true,
    nodePubkey: "0x" + "07".repeat(32),
    bondPubkey: null,
    registryStatus: 0,
    registryBondedWei: null,
    registryEscrowWei: null,
    exitOutcome: null,
    activationEpoch: 0,
    registryActive: false,
    currentEpoch: 500,
    epochBlocks: 1000,
    headBlock: 500_000,
    blockTimeMs: 2000,
    localBlock: 499_999,
    localSyncing: false, localHighest: null, localPeers: 4,
    tx: null,
    ...over,
  };
}

const chain = { current: readyStatus() };
const activationStatusMock = vi.fn(async (_member: string, _tx?: string | null) => chain.current);
const registerValidatorMock = vi.fn(async () => ({
  id: "cer_1",
  decoded: { action: "MemberBond.activate", cost: "gas only" },
}));
const armMiningMock = vi.fn(async () => false);
const broadcastMock = vi.fn(async () => ({ txHash: "0xfeed" }));
// Join-8: S7 signs first (prepare returns the hash, nothing sent), records the hash, then sends.
const prepareMock = vi.fn(async () => ({ txHash: "0xfeed" }));
const sendPreparedMock = vi.fn(async (): Promise<{ txHash: string; blockNumber: number | null }> => ({ txHash: "0xfeed", blockNumber: 501 }));
const approveMock = vi.fn(async () => ({}));
const rejectMock = vi.fn(async (_id: string) => {});
const activationForgetMock = vi.fn(async (_hash: string) => true);

vi.mock("../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    node: {
      activationStatus: (m: string, tx?: string | null) => activationStatusMock(m, tx),
      registerValidator: () => registerValidatorMock(),
      activationForget: (h: string) => activationForgetMock(h),
      armMining: () => armMiningMock(),
      status: async () => ({ state: "running", height: 1, peers: 1, syncPct: 100 }),
      logs: async () => [],
    },
    signing: {
      broadcast: () => broadcastMock(),
      approve: () => approveMock(),
      prepare: () => prepareMock(),
      sendPrepared: () => sendPreparedMock(),
      reject: (id: string) => rejectMock(id),
    },
    membership: { grantStatus: async () => ({}) },
    auth: { status: async () => ({ signedIn: false }) },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    agentHarness: { recordDecision: async () => ({}) },
  },
}));
vi.mock("../bridge/mode", () => ({ BRIDGE_MODE: "tauri", assertSimAllowed: () => {} }));

import { Store } from "./store";
import { PERSIST_KEYS, STORAGE_KEY } from "./state";
import { activationPhase } from "../onboarding/activateValidator";
import { SignedTxExpired } from "../bridge/types";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

async function flush(): Promise<void> {
  for (let i = 0; i < 6; i++) await Promise.resolve();
}
function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}
const never = () => new Promise<void>(() => {});
function persisted(): Record<string, unknown> {
  return JSON.parse(localStorage.getItem(STORAGE_KEY) || "{}");
}

function memberStore(): Store {
  const store = new Store();
  store.setState({ stage: "s7", hasGrant: true, walletAddr: WALLET, custodyAddr: WALLET, signedIn: true, walletFromClaim: true });
  return store;
}

beforeEach(() => {
  chain.current = readyStatus();
  // Reset (not just clear): a once-queued value a test didn't consume must not leak into the next.
  activationStatusMock.mockReset();
  activationStatusMock.mockImplementation(async () => chain.current);
  registerValidatorMock.mockClear();
  armMiningMock.mockReset();
  activationForgetMock.mockReset();
  activationForgetMock.mockImplementation(async () => true);
  armMiningMock.mockImplementation(async () => false);
  broadcastMock.mockClear();
  prepareMock.mockClear();
  sendPreparedMock.mockClear();
  approveMock.mockClear();
  try {
    localStorage.clear();
  } catch {
    /* jsdom */
  }
});

describe("S6 → S7 hand-off", () => {
  it("a member continues from node ignition into Activate validator", () => {
    const store = memberStore();
    store.setState({ stage: "s6" });
    store.onS6Continue();
    expect(store.state.stage).toBe("s7");
  });
  it("a non-member (no grant) enters the app; there is no bond to activate", () => {
    const store = memberStore();
    store.setState({ stage: "s6", hasGrant: false });
    store.onS6Continue();
    expect(store.state.stage).toBe("done");
  });
});

describe("resume after quit", () => {
  it("persists the step; the sent activation's record is not in localStorage", () => {
    expect(PERSIST_KEYS).toContain("stage");
    // validatorSkipped had a writer and no reader (#442): it is gone, not persisted.
    expect(PERSIST_KEYS as string[]).not.toContain("validatorSkipped");
    // The activation record is #347's fsync'd submitted-tx record in Rust, never localStorage.
    expect(PERSIST_KEYS).not.toContain("s7TxHash");
    expect(PERSIST_KEYS).not.toContain("s7TxAt");
    expect(PERSIST_KEYS).not.toContain("activation"); // chain is the truth, re-read on launch
  });
  it("re-reads the chain with the persisted tx hash, so a sent activation shows as Pending", async () => {
    const store = memberStore();
    store.setState({ s7TxHash: "0xabc" });
    chain.current = readyStatus({ tx: { hash: "0xabc", included: false, blockNumber: null, success: null } });
    await store.refreshActivation();
    expect(activationStatusMock).toHaveBeenCalledWith(WALLET, "0xabc");
    expect(store.state.activation?.tx?.included).toBe(false);
  });
  it("a failed read keeps the last honest status and records the reason (unknown is not zero)", async () => {
    const store = memberStore();
    await store.refreshActivation();
    activationStatusMock.mockRejectedValueOnce(new Error("rpc down"));
    await store.refreshActivation();
    expect(store.state.activation?.bondDeployed).toBe(true);
    expect(store.state.activationError).toContain("rpc down");
  });
  it("forgets the tx hash only once a read OBSERVED that tx's receipt and the bond activated", async () => {
    const store = memberStore();
    store.setState({ s7TxHash: "0xabc" });
    chain.current = readyStatus({ bondActivated: true, registryStatus: 1, tx: { hash: "0xabc", included: true, blockNumber: 501, success: true } });
    await store.refreshActivation();
    expect(store.state.s7TxHash).toBeNull();
  });
  it("keeps a recorded pending tx when the response did not observe its receipt", async () => {
    const store = memberStore();
    store.setState({ s7TxHash: "0xabc" });
    chain.current = readyStatus({ bondActivated: true, registryStatus: 1, tx: null });
    await store.refreshActivation();
    expect(store.state.s7TxHash).toBe("0xabc");
    chain.current = readyStatus({ bondActivated: true, registryStatus: 1, tx: { hash: "0xother", included: true, blockNumber: 501, success: true } });
    await store.refreshActivation();
    expect(store.state.s7TxHash).toBe("0xabc");
  });
});

describe("skip path: Explore free", () => {
  it("enters the app without activating and without changing the member's tier", () => {
    const store = memberStore();
    const tier = store.state.tier;
    store.onS7Skip();
    expect(store.state.stage).toBe("done");
    expect("validatorSkipped" in store.state).toBe(false); // no write-only state
    expect(store.state.tier).toBe(tier);
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
  });
});

describe("no silent signing", () => {
  it("Activate only OPENS the Signature Ceremony; nothing is approved or broadcast", async () => {
    const store = memberStore();
    await store.refreshActivation();
    // The producer is already armed in this session, so activation goes straight to the ceremony.
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    const opened = await store.requestValidatorActivation();
    expect(opened).toBe(true);
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
    expect(store.state.walletReview?.kind).toBe("stake");
    expect(store.state.walletReview?.view.id).toBe("cer_1");
    expect(broadcastMock).not.toHaveBeenCalled();
    expect(approveMock).not.toHaveBeenCalled();
    expect(prepareMock).not.toHaveBeenCalled();
    expect(sendPreparedMock).not.toHaveBeenCalled();
  });

  it("labels the review with the bond's principal as read, not a hard-coded 32,000", async () => {
    chain.current = readyStatus({ principalWei: (10000n * 10n ** 18n).toString() });
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    expect(store.state.walletReview?.label).toContain("10,000 SALT");
    expect(store.state.walletReview?.label).not.toContain("32,000");
  });

  it("shows the tx hash as Pending BEFORE the send starts (the send writes the durable record)", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    let shownAtSend: unknown = "unset";
    sendPreparedMock.mockImplementationOnce(async () => {
      shownAtSend = store.state.s7TxHash;
      return { txHash: "0xfeed", blockNumber: 501 };
    });
    await store.approveWalletReview(false);
    expect(prepareMock).toHaveBeenCalledTimes(1);
    expect(sendPreparedMock).toHaveBeenCalledTimes(1);
    expect(broadcastMock).not.toHaveBeenCalled(); // the one-call path would poll before returning the hash
    expect(shownAtSend).toBe("0xfeed");
  });

  it("QUIT DURING RECEIPT POLLING: the send never returns, the relaunch resumes to Pending from the record", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    // sign_send_prepared records durably, sends, then polls for the receipt; the member quits.
    sendPreparedMock.mockImplementationOnce(() => new Promise(() => {}));
    void store.approveWalletReview(false);
    await flush();
    expect(sendPreparedMock).toHaveBeenCalledTimes(1);
    store.save();
    await new Promise((res) => setTimeout(res, 450));
    expect(persisted().stage).toBe("s7");

    const reopened = new Store();
    reopened.setState({ hasGrant: true, walletAddr: WALLET, custodyAddr: WALLET, signedIn: true, walletFromClaim: true });
    // L3-WP01b: a member saved on s7 now lands in the app ("done"); the Node page and
    // requestValidatorActivation read the activation, so the record still resumes Pending there.
    expect(reopened.state.stage).toBe("done");
    // The Rust record (written before the send) names the tx; the read returns it.
    chain.current = readyStatus({
      recordedTx: { hash: "0xfeed", atMs: Date.now() },
      tx: { hash: "0xfeed", included: false, blockNumber: null, success: null },
    } as Partial<ActivationStatusView>);
    await reopened.refreshActivation();
    expect(reopened.state.s7TxHash).toBe("0xfeed");
    expect(activationPhase(reopened.state.activation, true, reopened.state.s7TxHash)).toBe("pending");
    (reopened as unknown as { validatorArmed: boolean }).validatorArmed = true;
    const calls = registerValidatorMock.mock.calls.length;
    expect(await reopened.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock.mock.calls.length).toBe(calls);
  });

  it("the node's returned hash must equal the hash S7 saved, or the send is reported as failed", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    const resolved = vi.fn();
    const r = store.state.walletReview;
    if (r) store.setState({ walletReview: { ...r, onResolved: resolved } });
    sendPreparedMock.mockResolvedValueOnce({ txHash: "0xother", blockNumber: 501 });
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash).toBe("0xfeed"); // the signed tx stays recorded; the chain decides
    expect(resolved).not.toHaveBeenCalledWith(true, expect.anything());
    expect(String(store.state.toast ?? "")).toMatch(/different transaction hash/i);
  });

  it("a matching returned hash resolves with exactly the saved hash", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    const resolved = vi.fn();
    const r = store.state.walletReview;
    if (r) store.setState({ walletReview: { ...r, onResolved: resolved } });
    await store.approveWalletReview(false);
    expect(resolved).toHaveBeenCalledWith(true, store.state.s7TxHash ?? "0xfeed");
    expect(resolved).toHaveBeenCalledWith(true, "0xfeed");
  });

  it("localStorage failing does not touch the send: the record is written in Rust", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    const setItem = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("quota exceeded", "QuotaExceededError");
    });
    try {
      await store.approveWalletReview(false);
    } finally {
      setItem.mockRestore();
    }
    expect(sendPreparedMock).toHaveBeenCalledTimes(1);
    expect(store.state.s7TxHash).toBe("0xfeed");
  });

  it("a failed send keeps the recorded hash (the chain decides) and reports the failure", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    sendPreparedMock.mockRejectedValueOnce(new Error("rpc timeout"));
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
    expect(store.state.walletReview).toBeNull();
  });

  it("an unconfirmed tx can be forgotten only after it has gone unseen for a while", () => {
    const store = memberStore();
    store.recordActivationTx("0xfeed");
    expect(typeof store.state.s7TxAt).toBe("number");
    expect(store.canForgetActivationTx(Date.now())).toBe(false);
    store.setState({ activation: readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } }) });
    expect(store.canForgetActivationTx(Date.now() + 11 * 60_000)).toBe(true);
    store.setState({ activation: readyStatus({ tx: { hash: "0xfeed", included: true, blockNumber: 501, success: true } }) });
    expect(store.canForgetActivationTx(Date.now() + 11 * 60_000)).toBe(false);
  });

  it("a pending tx blocks a fresh activation even if a read lacking it says the gate is met", async () => {
    const store = memberStore();
    store.setState({ s7TxHash: "0xfeed" });
    chain.current = readyStatus({ tx: null });
    await store.refreshActivation();
    expect(activationPhase(store.state.activation, true, store.state.s7TxHash)).toBe("pending");
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("fails closed when the gate is not met: no ceremony is built", async () => {
    chain.current = readyStatus({ membershipActive: false });
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    const opened = await store.requestValidatorActivation();
    expect(opened).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
  });

  // L3-WP01b (lead decision 2026-11-30, owner-delegated): a 0.5.9 member saved on s6/s7 now lands
  // in the app on "done", so the auto-arm cannot depend on the stage. It runs on ANY stage once its
  // own eligibility holds (granted, wallet linked, bond locked and not activated, node synced), and
  // it still only ARMS the producer: no ceremony, no review.
  it("L3-WP01b: the producer is armed on any stage once eligibility holds, never a review", async () => {
    for (const stage of ["s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "done"] as const) {
      armMiningMock.mockClear();
      const store = memberStore();
      store.setState({ stage, node: "synced", bondedStake: 0, validatorActivation: null, bondActivated: false, bondUnlocked: false });
      vi.spyOn(store, "walletIsLinked").mockReturnValue(true);
      (store as unknown as { maybeAutoBond: () => void }).maybeAutoBond();
      await flush();
      expect(armMiningMock, stage).toHaveBeenCalledTimes(1);
      expect(registerValidatorMock, stage).not.toHaveBeenCalled();
      expect(store.state.walletReview, stage).toBeNull();
    }
  });

  it("L3-WP01b: on 'done' the auto-arm still fails closed without its own eligibility", async () => {
    const eligible = { stage: "done", node: "synced", bondedStake: 0, validatorActivation: null, bondActivated: false, bondUnlocked: false, hasGrant: true } as const;
    for (const [why, over, linked] of [
      ["no grant", { hasGrant: false }, true],
      ["wallet not linked", {}, false],
      ["bond already activated", { bondActivated: true }, true],
      ["activated() unread", { bondActivated: null }, true],
      ["bond unlocked", { bondUnlocked: true }, true],
      ["node not synced", { node: "syncing" }, true],
    ] as const) {
      armMiningMock.mockClear();
      const store = memberStore();
      store.setState({ ...eligible, ...over });
      vi.spyOn(store, "walletIsLinked").mockReturnValue(linked);
      (store as unknown as { maybeAutoBond: () => void }).maybeAutoBond();
      await flush();
      expect(armMiningMock, why).not.toHaveBeenCalled();
    }
  });

  it("node ignition no longer opens the activation review on its own", () => {
    const store = memberStore();
    store.setState({ stage: "s6", node: "synced" });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    (store as unknown as { maybeAutoBond: () => void }).maybeAutoBond();
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
  });
});

describe("out-of-order activation reads", () => {
  it("a slower, older response never overwrites a newer one", async () => {
    const store = memberStore();
    const older = deferred<ActivationStatusView>();
    const newer = deferred<ActivationStatusView>();
    activationStatusMock.mockImplementationOnce(() => older.promise).mockImplementationOnce(() => newer.promise);
    const r1 = store.refreshActivation();
    const r2 = store.refreshActivation();
    newer.resolve(readyStatus({ bondActivated: true, registryStatus: 1, registryActive: true, activationEpoch: 502 }));
    await r2;
    older.resolve(readyStatus({ bondActivated: false }));
    await r1;
    expect(store.state.activation?.bondActivated).toBe(true);
  });

  it("a stale failure does not mark the newer read as failed", async () => {
    const store = memberStore();
    const older = deferred<ActivationStatusView>();
    activationStatusMock.mockImplementationOnce(() => older.promise);
    const r1 = store.refreshActivation();
    await store.refreshActivation();
    older.reject(new Error("timeout"));
    await r1;
    expect(store.state.activationError).toBeNull();
    expect(store.state.activation?.bondDeployed).toBe(true);
  });

  it("a read sent before the tx was recorded cannot clear or bypass it", async () => {
    const store = memberStore();
    const inflight = deferred<ActivationStatusView>();
    activationStatusMock.mockImplementationOnce(() => inflight.promise);
    const r1 = store.refreshActivation();
    // The broadcast is accepted while that read is in flight.
    store.recordActivationTx("0xfeed");
    inflight.resolve(readyStatus({ bondActivated: true, registryStatus: 1, tx: null }));
    await r1;
    expect(store.state.s7TxHash).toBe("0xfeed");
    expect(store.state.activation).toBeNull(); // the stale read was ignored
  });
});

describe("single-flight periodic reads (a slow read is still applied)", () => {
  it("a periodic read does not start while one is in flight, and the slow one lands", async () => {
    const store = memberStore();
    const slow = deferred<ActivationStatusView>();
    activationStatusMock.mockImplementationOnce(() => slow.promise);
    const first = store.refreshActivation("poll");
    // Three more 15 s ticks while the backend is still reading (~16 RPCs, 6 s timeouts each).
    await store.refreshActivation("poll");
    await store.refreshActivation("poll");
    await store.refreshActivation("poll");
    expect(activationStatusMock).toHaveBeenCalledTimes(1);
    slow.resolve(readyStatus({ bondActivated: true, registryStatus: 1, registryActive: true, activationEpoch: 502 }));
    await first;
    expect(store.state.activation?.bondActivated).toBe(true);
    // Once it lands, the next tick reads again.
    await store.refreshActivation("poll");
    expect(activationStatusMock).toHaveBeenCalledTimes(2);
  });

  it("an explicit event still supersedes an in-flight read", async () => {
    const store = memberStore();
    const slow = deferred<ActivationStatusView>();
    activationStatusMock.mockImplementationOnce(() => slow.promise);
    const first = store.refreshActivation("poll");
    await store.refreshActivation(); // mount / hand-off / broadcast
    expect(activationStatusMock).toHaveBeenCalledTimes(2);
    slow.resolve(readyStatus({ bondActivated: false, membershipActive: false }));
    await first;
    expect(store.state.activation?.membershipActive).toBe(true);
  });
});

describe("follow-up: a signed tx that expired before it was sent", () => {
  it("clears the saved hash with a truthful message (nothing was sent)", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    sendPreparedMock.mockRejectedValueOnce(new SignedTxExpired("ceremony: the signed transaction expired before it was sent; nothing was sent"));
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash).toBeNull();
    expect(store.state.s7TxAt).toBeNull();
    expect(persisted().s7TxHash).toBeUndefined(); // never in localStorage (the record is in Rust)
    expect(String(store.state.toast ?? "")).toMatch(/nothing was sent/i);
    expect(String(store.state.toast ?? "")).not.toMatch(/not settled/i);
  });

  it("B-1: a node error after the send that QUOTES the expiry sentence keeps the saved hash", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    // DGX's probe: the text is node-supplied; only the structured error type means "not sent".
    sendPreparedMock.mockRejectedValueOnce(
      new Error("ceremony: broadcast failed: rpc error -32000: ceremony: the signed transaction expired before it was sent; nothing was sent"),
    );
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
    expect(store.state.s7TxHash).toBe("0xfeed");
    expect(String(store.state.toast ?? "")).not.toMatch(/You can try again/i);
    expect(String(store.state.toast ?? "")).toMatch(/outcome unknown/i); // #347 wording: it may have been sent
  });

  it("any other send failure still keeps the saved hash (it may have been sent)", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    sendPreparedMock.mockRejectedValueOnce(new Error("ceremony: broadcast failed: timeout"));
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
  });
});

describe("follow-up: Try again after a revert resets the read generation", () => {
  it("a read in flight from before Try again cannot bring the reverted tx back", async () => {
    const store = memberStore();
    store.recordActivationTx("0xabc");
    const failed = { hash: "0xabc", included: true, blockNumber: 501, success: false };
    chain.current = readyStatus({ tx: failed });
    await store.refreshActivation();
    expect(activationPhase(store.state.activation, true, store.state.s7TxHash)).toBe("failed");
    // A slow read (asked with the reverted tx) is still in flight when the member retries.
    const stale = deferred<ActivationStatusView>();
    activationStatusMock.mockImplementationOnce(() => stale.promise);
    const r = store.refreshActivation();
    await store.onS7RetryAfterRevert();
    stale.resolve(readyStatus({ tx: failed }));
    await r;
    expect(store.state.activation?.tx ?? null).toBeNull();
    expect(activationPhase(store.state.activation, true, store.state.s7TxHash)).not.toBe("failed");
    expect(activationForgetMock).toHaveBeenCalledWith("0xabc"); // forgotten in the durable record
    // The superseded read must not leave the single-flight flag set: the next tick reads again.
    const calls = activationStatusMock.mock.calls.length;
    await store.refreshActivation("poll");
    expect(activationStatusMock.mock.calls.length).toBe(calls + 1);
  });

  it("Forget re-reads the chain at once (the step does not wait for the next tick)", async () => {
    const store = memberStore();
    store.recordActivationTx("0xfeed");
    chain.current = readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } });
    await store.refreshActivation();
    store.setState({ s7TxAt: Date.now() - 11 * 60_000 });
    const calls = activationStatusMock.mock.calls.length;
    store.onS7ForgetTx();
    await flush();
    expect(store.state.s7TxHash).toBeNull();
    expect(activationStatusMock.mock.calls.length).toBe(calls + 1);
    expect(activationStatusMock).toHaveBeenLastCalledWith(WALLET, null);
  });
});

describe("Node surface: arming comes before the key prerequisite", () => {
  it("a finished member with no key and an unarmed producer gets the producer armed, not a refusal", async () => {
    const store = memberStore();
    store.setState({ stage: "done", activation: null });
    chain.current = readyStatus({ nodeKeyReady: false, nodePubkey: null, validatorPubkey: null });
    armMiningMock.mockResolvedValueOnce(true);
    expect(await store.requestValidatorActivation()).toBe(false); // the key lands after the respawn
    expect(armMiningMock).toHaveBeenCalledTimes(1);
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(String(store.state.toast ?? "")).toMatch(/armed/i);
    // The key has landed: the next click opens the ceremony.
    chain.current = readyStatus();
    expect(await store.requestValidatorActivation()).toBe(true);
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
    expect(store.state.walletReview?.kind).toBe("stake");
  });

  it("arming that the node declines (not caught up, no coinbase) is reported, and no ceremony opens", async () => {
    const store = memberStore();
    store.setState({ stage: "done", activation: null });
    chain.current = readyStatus({ nodeKeyReady: false, nodePubkey: null, validatorPubkey: null });
    armMiningMock.mockResolvedValueOnce(false);
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(armMiningMock).toHaveBeenCalledTimes(1);
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
  });

  it("never arms for a member who fails any other prerequisite", async () => {
    const store = memberStore();
    store.setState({ stage: "done", activation: null });
    chain.current = readyStatus({ nodeKeyReady: false, nodePubkey: null, validatorPubkey: null, membershipActive: false });
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(armMiningMock).not.toHaveBeenCalled();
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });
});

describe("Node surface: every request reads the chain again", () => {
  it("a blocked first read does not stick: once the chain is ready, the next click opens the ceremony", async () => {
    const store = memberStore();
    store.setState({ stage: "done", activation: null });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    chain.current = readyStatus({ membershipActive: false });
    expect(await store.requestValidatorActivation()).toBe(false);
    chain.current = readyStatus();
    expect(await store.requestValidatorActivation()).toBe(true);
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
  });

  it("a ready read cached earlier does not open the ceremony when the fresh read fails (fail closed)", async () => {
    const store = memberStore();
    await store.refreshActivation(); // ready
    store.setState({ stage: "done" });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    activationStatusMock.mockRejectedValueOnce(new Error("rpc timeout"));
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
  });

  it("a ready read cached earlier does not open the ceremony when the chain has changed since", async () => {
    const store = memberStore();
    await store.refreshActivation(); // ready
    store.setState({ stage: "done" });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    chain.current = readyStatus({ membershipActive: false }); // membership lapsed meanwhile
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });
});

describe("follow-up: the Node surface's Activate is guarded like S7", () => {
  it("refuses while an activation tx is recorded", async () => {
    const store = memberStore();
    store.setState({ stage: "done" });
    store.recordActivationTx("0xfeed");
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("reads the chain first and refuses when the gate is not met", async () => {
    const store = memberStore();
    store.setState({ stage: "done", activation: null });
    chain.current = readyStatus({ membershipActive: false });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(activationStatusMock).toHaveBeenCalled();
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("when allowed, it saves the hash before sending, exactly as S7 does", async () => {
    const store = memberStore();
    store.setState({ stage: "done", activation: null });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(true);
    let onDiskAtSend: unknown = "unset";
    sendPreparedMock.mockImplementationOnce(async () => {
      onDiskAtSend = store.state.s7TxHash;
      return { txHash: "0xfeed", blockNumber: 501 };
    });
    await store.approveWalletReview(false);
    expect(prepareMock).toHaveBeenCalledTimes(1);
    expect(onDiskAtSend).toBe("0xfeed");
  });
});

/** Surface files (non-test .ts/.tsx under src/, except the store) that bypass the guarded
 *  activation entry: a direct activateValidator / registerValidator call in any spelling. */
function guardOffenders(sources: [string, string][]): string[] {
  const bypass = [
    /\.activateValidator\b/, // method access, called or not (`store.activateValidator`)
    /\.registerValidator\s*\(/, // the bridge call itself
    /\[\s*["'`](activate|register)Validator["'`]\s*\]/, // bracket access
  ];
  return sources.filter(([rel, src]) => rel !== "shell/store.ts" && bypass.some((re) => re.test(src))).map(([rel]) => rel);
}

/** Store lines that decide a ceremony outcome by matching its prose (a regex literal or a
 *  string search over ceremony text). Outcomes must come from a structured error type. */
function proseDecisions(src: string): string[] {
  const prose = /(ceremony:|nothing was sent|expired before it was sent|broadcast failed)/;
  return src
    .split("\n")
    // Comments are prose about the code, not decisions: `//`, `/* … */`, `/** … */` and ` * ` lines.
    .filter((l) => !/^\s*(\/\/|\/\*|\*)/.test(l))
    .filter((l) => prose.test(l) && (/\/[^/\n]*(ceremony:|nothing was sent|expired before it was sent|broadcast failed)[^/\n]*\/[a-z]*/.test(l) || /\.(includes|startsWith|endsWith|match|search|indexOf)\(/.test(l)));
}

describe("follow-up tripwires", () => {
  const root = join(__dirname, "..");
  const files: string[] = [];
  const walk = (d: string) => {
    for (const f of readdirSync(d)) {
      const p = join(d, f);
      if (statSync(p).isDirectory()) walk(p);
      else if (/\.(ts|tsx)$/.test(f) && !/\.test\.(ts|tsx)$/.test(f)) files.push(p);
    }
  };
  walk(root);
  const rel = (p: string) => p.slice(root.length + 1);

  it("only the store calls activateValidator (every surface goes through the guarded entry)", () => {
    const offenders = files.filter((f) => rel(f) !== "shell/store.ts" && /\.activateValidator\(/.test(readFileSync(f, "utf8")));
    expect(offenders.map(rel)).toEqual([]);
  });

  it("N-4: no surface reaches registerValidator or activateValidator in any spelling", () => {
    const sources: [string, string][] = files.filter((f) => !rel(f).startsWith("bridge/")).map((f) => [rel(f), readFileSync(f, "utf8")]);
    expect(guardOffenders(sources)).toEqual([]);
    // Fixtures: each bypass spelling is flagged.
    expect(guardOffenders([["surfaces/X.tsx", "void bridge.node.registerValidator();"]])).toEqual(["surfaces/X.tsx"]);
    expect(guardOffenders([["surfaces/X.tsx", 'void (store as any)["activateValidator"]();']])).toEqual(["surfaces/X.tsx"]);
    expect(guardOffenders([["surfaces/X.tsx", 'void bridge.node["registerValidator"]();']])).toEqual(["surfaces/X.tsx"]);
    expect(guardOffenders([["shell/store.ts", "bridge.node.registerValidator();"]])).toEqual([]);
  });

  it("B-1 tripwire: the store never decides a ceremony outcome by matching its prose", () => {
    const store = readFileSync(join(root, "shell/store.ts"), "utf8");
    expect(proseDecisions(store)).toEqual([]);
    // A doc comment that mentions the words is not a decision (main's #453 has one in store.ts).
    expect(proseDecisions("/** K2: nothing was sent to the gateway. */")).toEqual([]);
    expect(proseDecisions("if (/nothing was sent/.test(msg)) clear();")).toHaveLength(1);
    expect(proseDecisions('if (msg.includes("ceremony: broadcast failed")) x();')).toHaveLength(1);
    expect(proseDecisions("if (err instanceof SignedTxExpired) clear();")).toHaveLength(0);
  });

  it("only the store writes s7TxHash (no surface resets it around the read generation)", () => {
    // L0-WP06: the AppState field and its default (null) live in shell/state/core.ts.
    const offenders = files.filter((f) => !["shell/store.ts", "shell/state/core.ts"].includes(rel(f)) && /s7TxHash\s*:/.test(readFileSync(f, "utf8")));
    expect(offenders.map(rel)).toEqual([]);
  });
});

describe("a recorded activation guards every entry, not only S7", () => {
  it("pending activation → Explore free → Node's Activate opens no second ceremony", async () => {
    const store = memberStore();
    store.recordActivationTx("0xfeed");
    chain.current = readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } });
    store.onS7Skip();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
    expect(store.state.s7TxHash).toBe("0xfeed");
    // It reconciled the recorded tx with the chain (asked with that hash) before refusing.
    expect(activationStatusMock).toHaveBeenLastCalledWith(WALLET, "0xfeed");
  });

  it("once the chain shows the recorded tx included and the bond activated, Node still opens nothing", async () => {
    const store = memberStore();
    store.recordActivationTx("0xfeed");
    store.onS7Skip();
    chain.current = readyStatus({ bondActivated: true, registryStatus: 1, tx: { hash: "0xfeed", included: true, blockNumber: 501, success: true } });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(store.state.s7TxHash).toBeNull(); // reconciled
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });
});

describe("tripwire: the recorded-tx guard lives in the shared entry", () => {
  it("activateValidator checks s7TxHash before it can build a ceremony", async () => {
    const { readFileSync } = await import("node:fs");
    const { join } = await import("node:path");
    const src = readFileSync(join(__dirname, "store.ts"), "utf8");
    const start = src.search(/async activateValidator\(/);
    expect(start).toBeGreaterThan(-1);
    const body = src.slice(start);
    const guard = body.indexOf("this.state.s7TxHash");
    const build = body.indexOf("bridge.node.registerValidator");
    expect(guard).toBeGreaterThan(-1);
    expect(build).toBeGreaterThan(-1);
    expect(guard).toBeLessThan(build);
    // The reconciling read is unconditional and comes before any ceremony is built: after a
    // restart nothing is in memory, and only that read brings back a recorded send. Here the one
    // caller of the private activateValidator, requestValidatorActivation, makes that read first.
    expect(src).toMatch(/private async activateValidator\(/);
    const entry = src.slice(src.search(/async requestValidatorActivation\(/));
    const read = entry.indexOf("await this.refreshActivation()");
    const call = entry.indexOf("this.activateValidator(");
    expect(read).toBeGreaterThan(-1);
    expect(read).toBeLessThan(call);
    expect(entry.slice(0, read)).not.toMatch(/if \(this\.state\.s7TxHash\)/);
  });
});

describe("Node surface: a recorded activation can be recovered from Node", () => {
  function doneStore(): Store {
    const store = memberStore();
    store.setState({ stage: "done", activation: null });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    return store;
  }

  it("a failed send keeps the hash; once it has gone unseen past the forget window, Node offers activation again", async () => {
    const store = doneStore();
    expect(await store.requestValidatorActivation()).toBe(true);
    sendPreparedMock.mockRejectedValueOnce(new Error("ceremony: broadcast failed: timeout"));
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
    chain.current = readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } });
    registerValidatorMock.mockClear();
    expect(await store.requestValidatorActivation()).toBe(false); // still inside the window
    expect(registerValidatorMock).not.toHaveBeenCalled();
    store.setState({ s7TxAt: Date.now() - 11 * 60_000 });
    expect(await store.requestValidatorActivation()).toBe(true);
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
  });

  it("restart with a recorded hash the chain shows REVERTED: Node clears it and offers activation again", async () => {
    const reopened = new Store();
    reopened.setState({ hasGrant: true, walletAddr: WALLET, custodyAddr: WALLET, signedIn: true, walletFromClaim: true, stage: "done" });
    (reopened as unknown as { validatorArmed: boolean }).validatorArmed = true;
    // The durable record (Rust) names the reverted send; the read returns it with its receipt.
    chain.current = readyStatus({
      recordedTx: { hash: "0xdead", atMs: Date.now() },
      tx: { hash: "0xdead", included: true, blockNumber: 501, success: false },
    } as Partial<ActivationStatusView>);
    expect(await reopened.requestValidatorActivation()).toBe(true);
    expect(activationForgetMock).toHaveBeenCalledWith("0xdead"); // forgotten durably before retrying
    expect(reopened.state.s7TxHash).toBeNull();
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
  });

  it("restart with a recorded hash still pending (inside the window): refused, the guard holds", async () => {
    const store = doneStore();
    store.recordActivationTx("0xfeed");
    chain.current = readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } });
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("included and successful but the bond read not yet activated: refused (no retry on a mined tx)", async () => {
    const store = doneStore();
    store.recordActivationTx("0xfeed");
    store.setState({ s7TxAt: Date.now() - 11 * 60_000 });
    chain.current = readyStatus({ tx: { hash: "0xfeed", included: true, blockNumber: 501, success: true } });
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("a failed read never clears a recorded hash, even past the window (fail closed)", async () => {
    const store = doneStore();
    store.recordActivationTx("0xfeed");
    store.setState({
      s7TxAt: Date.now() - 11 * 60_000,
      activation: readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } }),
    });
    activationStatusMock.mockRejectedValueOnce(new Error("rpc timeout"));
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("a revert reported for a DIFFERENT hash than the recorded one does not clear it", async () => {
    const store = doneStore();
    store.recordActivationTx("0xfeed");
    chain.current = readyStatus({ tx: { hash: "0xother", included: true, blockNumber: 501, success: false } });
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
  });
});

describe("the activation record is the durable Rust record (#347), not localStorage", () => {
  it("a relaunch with storage cleared resumes to Pending from the recorded send", async () => {
    const at = Date.now() - 60_000;
    try {
      localStorage.clear();
    } catch {
      /* jsdom */
    }
    const reopened = memberStore();
    expect(reopened.state.s7TxHash ?? null).toBeNull();
    chain.current = readyStatus({
      recordedTx: { hash: "0xfeed", atMs: at },
      tx: { hash: "0xfeed", included: false, blockNumber: null, success: null },
    } as Partial<ActivationStatusView>);
    await reopened.refreshActivation();
    expect(reopened.state.s7TxHash).toBe("0xfeed");
    expect(reopened.state.s7TxAt).toBe(at);
    expect(activationPhase(reopened.state.activation, true, reopened.state.s7TxHash)).toBe("pending");
    (reopened as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await reopened.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("a recorded send the chain shows mined with the bond activated is not brought back", async () => {
    const store = memberStore();
    chain.current = readyStatus({
      bondActivated: true,
      registryStatus: 1,
      recordedTx: { hash: "0xfeed", atMs: Date.now() },
      tx: { hash: "0xfeed", included: true, blockNumber: 501, success: true },
    } as Partial<ActivationStatusView>);
    await store.refreshActivation();
    expect(store.state.s7TxHash ?? null).toBeNull();
  });

  it("the activation hash is not written to localStorage", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash).toBe("0xfeed");
    (store as unknown as { writePersisted(): void }).writePersisted();
    expect(persisted().s7TxHash).toBeUndefined();
    expect(persisted().s7TxAt).toBeUndefined();
  });

  it("a send the backend refused before submission (no durable record) leaves nothing recorded", async () => {
    const store = memberStore();
    await store.refreshActivation();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    await store.requestValidatorActivation();
    sendPreparedMock.mockRejectedValueOnce(
      new Error("not submitted: ceremony: broadcast failed: the submission could not be recorded durably, so nothing was sent: disk full"),
    );
    await store.approveWalletReview(false);
    expect(store.state.s7TxHash ?? null).toBeNull(); // nothing was sent: activation is offered again
    expect(String(store.state.toast ?? "")).toMatch(/not sent/i);
  });

  it("Forget writes the durable record first; if that write fails, the hash is kept", async () => {
    const store = memberStore();
    store.recordActivationTx("0xfeed");
    store.setState({
      s7TxAt: Date.now() - 11 * 60_000,
      activation: readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } }),
    });
    activationForgetMock.mockRejectedValueOnce(new Error("could not write submitted-tx.json"));
    await store.onS7ForgetTx();
    expect(activationForgetMock).toHaveBeenCalledWith("0xfeed");
    expect(store.state.s7TxHash).toBe("0xfeed");
    await store.onS7ForgetTx();
    expect(store.state.s7TxHash ?? null).toBeNull();
  });
});

describe("Try again after a revert", () => {
  it("forgets the reverted send in the durable record, so a later read does not bring it back", async () => {
    const store = memberStore();
    store.recordActivationTx("0xdead");
    const reverted = { hash: "0xdead", included: true, blockNumber: 501, success: false };
    chain.current = readyStatus({ tx: reverted, recordedTx: { hash: "0xdead", atMs: Date.now() } } as Partial<ActivationStatusView>);
    await store.refreshActivation();
    expect(activationPhase(store.state.activation, true, store.state.s7TxHash)).toBe("failed");
    await store.onS7RetryAfterRevert();
    expect(activationForgetMock).toHaveBeenCalledWith("0xdead");
    expect(store.state.s7TxHash ?? null).toBeNull();
    chain.current = readyStatus({ recordedTx: null } as Partial<ActivationStatusView>); // forgotten in the record
    await store.refreshActivation();
    expect(store.state.s7TxHash ?? null).toBeNull();
    expect(activationPhase(store.state.activation, true, store.state.s7TxHash)).not.toBe("failed");
  });

  it("does nothing for a tx that has not reverted", async () => {
    const store = memberStore();
    store.recordActivationTx("0xfeed");
    chain.current = readyStatus({ tx: { hash: "0xfeed", included: false, blockNumber: null, success: null } });
    await store.refreshActivation();
    await store.onS7RetryAfterRevert();
    expect(activationForgetMock).not.toHaveBeenCalled();
    expect(store.state.s7TxHash).toBe("0xfeed");
  });
});

describe("Node's Activate reconciles the durable record on every entry (Codex P2 at f98f8ae)", () => {
  function exploredFree(): Store {
    const store = new Store();
    store.setState({ stage: "done", hasGrant: true, walletAddr: WALLET, custodyAddr: WALLET, signedIn: true, walletFromClaim: true });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    return store;
  }

  it("restart after Explore free with a pending recorded send: Node opens no second ceremony, without a prior read", async () => {
    const store = exploredFree();
    expect(store.state.s7TxHash ?? null).toBeNull(); // nothing in memory after the restart
    chain.current = readyStatus({
      recordedTx: { hash: "0xfeed", atMs: Date.now() },
      tx: { hash: "0xfeed", included: false, blockNumber: null, success: null },
    } as Partial<ActivationStatusView>);
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(activationStatusMock).toHaveBeenCalled();
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.s7TxHash).toBe("0xfeed");
  });

  it("if that reconciling read fails, Node opens nothing (a record may exist: fail closed)", async () => {
    const store = exploredFree();
    activationStatusMock.mockRejectedValueOnce(new Error("rpc timeout"));
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
  });

  it("with no recorded send and a fresh read, Node still opens the ceremony", async () => {
    const store = exploredFree();
    chain.current = readyStatus({ recordedTx: null } as Partial<ActivationStatusView>);
    expect(await store.requestValidatorActivation()).toBe(true);
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
  });
});

describe("#405: the fresh read re-runs the FULL gate before any ceremony is built", () => {
  const blocked: [string, Partial<ActivationStatusView>][] = [
    ["membership lapsed", { membershipActive: false }],
    ["membership unread", { membershipActive: null }],
    ["local node still syncing", { localSyncing: true }],
    ["local node out of band (behind)", { localBlock: 400_000 }],
    ["local node out of band (ahead)", { localBlock: 600_000 }],
    ["local height unread", { localBlock: null }],
    ["bond not deployed", { bondDeployed: false }],
    ["bond unread", { bondDeployed: null }],
    ["key already registered", { registryStatus: 1 }],
  ];
  for (const [name, over] of blocked) {
    it(`a ${name} on the fresh read builds no ceremony, even after an earlier ready read`, async () => {
      const store = memberStore();
      await store.refreshActivation(); // the earlier read: ready
      (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
      chain.current = readyStatus(over);
      expect(await store.requestValidatorActivation()).toBe(false);
      expect(registerValidatorMock).not.toHaveBeenCalled();
      expect(store.state.walletReview).toBeNull();
    });
  }

  it("a ready fresh read still builds the ceremony", async () => {
    const store = memberStore();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(true);
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
  });

  it("no key yet and the producer unarmed: it arms (signs nothing) and builds no ceremony", async () => {
    const store = memberStore();
    chain.current = readyStatus({ nodeKeyReady: false, nodePubkey: null, validatorPubkey: null });
    armMiningMock.mockResolvedValueOnce(true);
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(armMiningMock).toHaveBeenCalledTimes(1);
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("no key yet but already armed: it waits for the key and builds no ceremony", async () => {
    const store = memberStore();
    chain.current = readyStatus({ nodeKeyReady: false, nodePubkey: null, validatorPubkey: null });
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(registerValidatorMock).not.toHaveBeenCalled();
  });

  it("a key-less node whose other checks fail is never armed", async () => {
    const store = memberStore();
    chain.current = readyStatus({ nodeKeyReady: false, nodePubkey: null, validatorPubkey: null, membershipActive: false });
    expect(await store.requestValidatorActivation()).toBe(false);
    expect(armMiningMock).not.toHaveBeenCalled();
  });
});

describe("tripwire (#405): no ceremony build after a fresh read without a gate re-check", () => {
  it("activateValidator runs activationGate on the fresh read before registerValidator", async () => {
    const { readFileSync } = await import("node:fs");
    const { join } = await import("node:path");
    const src = readFileSync(join(__dirname, "store.ts"), "utf8");
    // On this branch the one entry is requestValidatorActivation (activateValidator is private):
    // its fresh read, then the gate on that read, then the arm/build call.
    expect(src).toMatch(/private async activateValidator\(/);
    const start = src.search(/async requestValidatorActivation\(/);
    const body = src.slice(start, src.indexOf("\n  }\n", start));
    const read = body.indexOf("await this.refreshActivation()");
    const gate = body.indexOf("activationGate(this.state.activation");
    const arm = body.indexOf("this.armProducer()");
    const build = body.indexOf("this.activateValidator(");
    expect(read).toBeGreaterThan(-1);
    expect(gate).toBeGreaterThan(read);
    expect(gate).toBeLessThan(arm);
    expect(gate).toBeLessThan(build);
    expect(src.match(/this\.activateValidator\(/g)?.length).toBe(1); // no other entry builds a ceremony
  });
});

// Port of #366 "activateValidator itself refuses an unlocked bond: no arming, no ceremony" (review on
// #554). Today's 40204 MemberBond.activate() has no activation-window check, so the app gate is the
// only guard (owner decision 2026-10-19: activation only inside the lock). Since #378 the one entry
// (S7 and the Node button) is requestValidatorActivation; activateValidator is private and is
// reached only through it (tripwire above). That entry must refuse an open or unread lock, with
// every other condition met, before it arms or builds a ceremony.
describe("activation only inside the lock: the activation entry refuses", () => {
  for (const [label, bondUnlocked] of [
    ["an unlocked bond", true],
    ["an unread lock", null],
  ] as const) {
    for (const armed of [false, true]) {
      it(`${label} (producer ${armed ? "armed" : "not armed"}): no arming, no ceremony`, async () => {
        chain.current = readyStatus({ bondUnlocked });
        const store = memberStore();
        (store as unknown as { validatorArmed: boolean }).validatorArmed = armed;
        expect(await store.requestValidatorActivation()).toBe(false);
        expect(armMiningMock).not.toHaveBeenCalled();
        expect(registerValidatorMock).not.toHaveBeenCalled();
        expect(store.state.walletReview).toBeNull();
        expect(String(store.getSnapshot().toast)).toMatch(bondUnlocked ? /Unlocked · not activated/ : /MemberBond\.isUnlocked/);
      });
    }
  }

  it("the same read with the lock still running opens the ceremony (the refusal is the lock alone)", async () => {
    chain.current = readyStatus({ bondUnlocked: false });
    const store = memberStore();
    (store as unknown as { validatorArmed: boolean }).validatorArmed = true;
    expect(await store.requestValidatorActivation()).toBe(true);
    expect(registerValidatorMock).toHaveBeenCalledTimes(1);
  });
});
