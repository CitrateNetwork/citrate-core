// PQ-SEND PS-2: the member-account call's wire calls and the lines the member approves.
import { describe, it, expect } from "vitest";
import {
  ACCOUNT_NOT_ON_NETWORK,
  NO_MEMBER_ACCOUNT,
  PqCallError,
  approvePqCall,
  callStatusLine,
  callSummary,
  cancelPqCall,
  loadPqCallAccount,
  payerBalance,
  pqRouteOf,
  preparePqCall,
  receiveView,
  reviewView,
  routeShown,
  saltFromWei,
  saltText,
  sendBlocker,
  sendHint,
  toPqCallError,
  unconfirmedLine,
  type CallReview,
  type PqCallAccount,
  type PqCallIo,
  type PqCallReady,
  type PqRoute,
} from "./pqCall";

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
    expect(await approvePqCall(x, r, false)).toEqual({ userOpHash: r.userOpHash, confirmed: true, note: null, detail: null });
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

// ------------------------------------------------------------------ SEND-FIX (0.6.2)

const MEMBER = "0x" + "a1".repeat(20);
const KEY = "0x" + "77".repeat(20);
const acct = (over: Partial<PqCallAccount>): PqCallAccount => ({ available: true, reason: null, address: MEMBER, deployed: true, balanceWei: "0", wallet: KEY, ...over });
const ROUTES: PqRoute[] = ["unread", "none", "no-account", "not-deployed", "ready"];

describe("SEND-FIX: how the network sends for this device", () => {
  it("one account read gives the route; a failed read assumes nothing", () => {
    expect(pqRouteOf(null)).toBe("unread");
    expect(pqRouteOf(acct({ available: false, address: null }))).toBe("none");
    expect(pqRouteOf(acct({ address: null, deployed: false }))).toBe("no-account");
    expect(pqRouteOf(acct({ deployed: false }))).toBe("not-deployed");
    expect(pqRouteOf(acct({}))).toBe("ready");
  });

  it("the route is used only once the wallet has been read on this network", () => {
    for (const r of ROUTES) {
      expect(routeShown(r, false)).toBe("unread");
      expect(routeShown(r, true)).toBe(r);
    }
  });
});

describe("SEND-FIX B1: the send form says the real reason", () => {
  it("with no member account it says so and names the mint, never a balance", () => {
    const why = sendBlocker("no-account", null);
    expect(why).toBe(NO_MEMBER_ACCOUNT);
    expect(why).toContain("does not have one yet");
    expect(why).toContain("Mint your membership first");
    expect(why).not.toMatch(/balance/i);
  });

  it("an account that is not on the network yet holds nothing to send", () => {
    expect(sendBlocker("not-deployed", null)).toBe(ACCOUNT_NOT_ON_NETWORK);
  });

  it("nothing blocks a ready account, a wallet-key network or an unread route (core decides)", () => {
    for (const r of ["ready", "none", "unread"] as const) expect(sendBlocker(r, null)).toBeNull();
  });

  it("the amount is compared with the balance of the account that will pay, or not at all", () => {
    expect(payerBalance("ready", 2.5)).toBe(2.5);
    expect(payerBalance("none", 3)).toBe(3);
    // No payer is known here: the wallet key's figure must not stand in for it.
    for (const r of ["no-account", "not-deployed", "unread"] as const) expect(payerBalance(r, 9)).toBeNull();
  });
});

describe("SEND-FIX B2: the hint never says an EOA pays gas on a member-account network", () => {
  it("only a network without member accounts says gas is paid from this wallet", () => {
    expect(sendHint("none")).toBe("gas is paid from this wallet");
    for (const r of ["ready", "no-account", "not-deployed", "unread"] as const) {
      expect(sendHint(r)).not.toMatch(/paid from this wallet/);
    }
  });

  it("on a member-account network it says the fee is sponsored for members", () => {
    for (const r of ["ready", "no-account", "not-deployed"] as const) expect(sendHint(r)).toContain("sponsored for members");
  });
});

describe("SEND-FIX B3: Receive shows an address only when it can receive", () => {
  it("a member account on the network is shown as the member account", () => {
    expect(receiveView("ready", MEMBER, KEY)).toEqual({ kind: "address", label: "Your member account", address: MEMBER });
  });

  it("a network without member accounts shows the wallet key", () => {
    expect(receiveView("none", "", KEY)).toEqual({ kind: "address", label: "Wallet key on this device", address: KEY });
    expect(receiveView("none", "", "")).toEqual({ kind: "unread" });
  });

  it("the wallet key on a member-account network is not offered: not ready, with the reason", () => {
    const v = receiveView("no-account", "", KEY);
    expect(v.kind).toBe("not-ready");
    expect(JSON.stringify(v)).not.toContain(KEY);
    expect(v.kind === "not-ready" && v.reason).toContain("no member account yet");
    expect(v.kind === "not-ready" && v.reason).toContain("The wallet key cannot receive SALT here");
  });

  it("a member account that is not on the network yet is not offered either", () => {
    const v = receiveView("not-deployed", MEMBER, KEY);
    expect(v.kind).toBe("not-ready");
    expect(JSON.stringify(v)).not.toContain(MEMBER);
    expect(JSON.stringify(v)).not.toContain(KEY);
    expect(v.kind === "not-ready" && v.reason).toContain("not on the network yet");
  });

  it("an unread route offers no address", () => {
    expect(receiveView("unread", MEMBER, KEY)).toEqual({ kind: "unread" });
  });
});

describe("SEND-FIX B8: a refusal is plain copy; the code travels beside it", () => {
  it("core's { message, detail } becomes an error whose message has no code", () => {
    const e = toPqCallError({ message: "Citrate's sponsor pays for this only for a member whose identity check (KYC) is current. Nothing was signed or sent.", detail: "sponsor: -32001 kyc_refused" });
    expect(e).toBeInstanceOf(PqCallError);
    expect(e.message).not.toMatch(/-32001|kyc_refused/);
    expect(e.detail).toBe("sponsor: -32001 kyc_refused");
  });

  it("an Error or a string keeps its text and has no detail", () => {
    expect(toPqCallError(new Error("the keychain is not reachable")).message).toBe("the keychain is not reachable");
    expect(toPqCallError("plain").message).toBe("plain");
    expect(toPqCallError("plain").detail).toBeNull();
    expect(toPqCallError({ message: "m", detail: null }).detail).toBeNull();
  });

  it("a refused prepare rejects with that error, never a bare object", async () => {
    const x: PqCallIo = {
      mode: "tauri",
      invoke: async () => {
        throw { message: "the sponsor does not pay for this kind of call. Nothing was signed or sent.", detail: "sponsor: -32001 call_not_allowed" };
      },
    };
    const err = await preparePqCall(x, r.to, "1", "0x").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(PqCallError);
    expect(String((err as Error).message)).toContain("does not pay for this kind of call");
    expect((err as PqCallError).detail).toBe("sponsor: -32001 call_not_allowed");
  });
});

describe("LASTWORK F-11: a send with no bundler answer is not a failed send", () => {
  const submitIo = (submit: () => Promise<unknown>): PqCallIo => ({
    mode: "tauri",
    invoke: async <T,>(cmd: string) => {
      if (cmd === "sign_approve") return { sigHex: "0xabc" } as T;
      if (cmd === "pq_call_submit") return (await submit()) as T;
      return undefined as T;
    },
  });

  it("an accepted send is confirmed", async () => {
    const sent = await approvePqCall(submitIo(async () => ({ userOpHash: r.userOpHash, confirmed: true, note: null, detail: null })), r, false);
    expect(sent).toEqual({ userOpHash: r.userOpHash, confirmed: true, note: null, detail: null });
  });

  it("core's unconfirmed answer is passed on with its hash, sentence and detail", async () => {
    const note = `The call was signed and sent, but Core could not read the bundler's answer. Core is checking operation ${r.userOpHash}.`;
    const sent = await approvePqCall(submitIo(async () => ({ userOpHash: r.userOpHash, confirmed: false, note, detail: "bundler: unreachable: reset" })), r, false);
    expect(sent.confirmed).toBe(false);
    expect(sent.userOpHash).toBe(r.userOpHash);
    expect(sent.note).toBe(note);
    expect(sent.detail).toBe("bundler: unreachable: reset");
  });

  it("a submit that outlives the webview deadline is unconfirmed under the approved hash, not failed", async () => {
    const timeout = Object.assign(new Error('command "pq_call_submit" timed out after 90000ms'), { name: "InvokeTimeout" });
    const sent = await approvePqCall(
      submitIo(async () => {
        throw timeout;
      }),
      r,
      false,
    );
    expect(sent.confirmed).toBe(false);
    expect(sent.userOpHash).toBe(r.userOpHash);
    expect(sent.note).toContain("Do not send it again");
  });

  it("a refusal the bundler answered rejects: nothing went out", async () => {
    const err = await approvePqCall(
      submitIo(async () => {
        throw { message: "The call was signed but not accepted: the bundler refused the operation. Nothing is on chain; you can start again.", detail: "bundler: -32500 AA23 reverted" };
      }),
      r,
      false,
    ).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(PqCallError);
    expect((err as PqCallError).detail).toBe("bundler: -32500 AA23 reverted");
  });

  it("the unconfirmed line names the hash and tells the member not to send again", () => {
    const line = unconfirmedLine("Send SALT", r.userOpHash);
    expect(line).toContain(r.userOpHash);
    expect(line).toContain("not confirmed yet");
    expect(line).toContain("Do not send it again");
  });

  it("an earlier unresolved send blocks the form with its hash", () => {
    const why = sendBlocker("ready", { hash: r.userOpHash });
    expect(why).toContain(r.userOpHash);
    expect(why).toContain("nothing goes out twice");
  });
});

describe("SEND-FIX copy rules", () => {
  it("no em-dash and no reward or promise words in any new line", () => {
    const lines = [
      NO_MEMBER_ACCOUNT,
      ACCOUNT_NOT_ON_NETWORK,
      unconfirmedLine("Send SALT", r.userOpHash),
      ...ROUTES.map(sendHint),
      ...ROUTES.map((x) => JSON.stringify(receiveView(x, MEMBER, KEY))),
      ...ROUTES.map((x) => sendBlocker(x, { hash: r.userOpHash }) ?? ""),
    ];
    for (const l of lines) {
      expect(l).not.toContain("\u2014");
      expect(l).not.toMatch(/\b(reward|rewards|earn|earning|bonus|airdrop|yield|free)\b/i);
    }
  });
});

// ------------------------------------------------------------------ SEND-FIX2 (0.6.2)

describe("SEND-FIX2: a refused bundle has its own status line", () => {
  it("dropped says refused, the reason, that nothing moved, and never that it is waiting", () => {
    const line = callStatusLine("Send SALT", { state: "refused", dropped: true, message: "the sponsor's approval had expired", detail: "bundler: -32004 op_dropped: AA32" }, "0xh");
    expect(line).toContain("was refused by the network and the bundler dropped it: the sponsor's approval had expired.");
    expect(line).toContain("nothing moved");
    expect(line).toContain("You can start again");
    expect(line).not.toContain("Waiting");
    expect(line).not.toMatch(/AA32|-32004|op_dropped/);
  });

  it("a used operation number says an operation was included, never dropped and never that nothing moved", () => {
    const line = callStatusLine("Send SALT", { state: "nonceUsed" }, "0xh");
    expect(line).toContain("was included");
    expect(line).toContain("0xh");
    expect(line).toContain("send again only if you mean to send a second time");
    expect(line).not.toMatch(/dropped|nothing moved|start again|Waiting/i);
    expect(line).not.toContain("\u2014");
  });

  it("not dropped says the bundler will try again and not to send it again", () => {
    const line = callStatusLine("Send SALT", { state: "refused", dropped: false, message: "the bundle ran out of gas", detail: null }, "0xh");
    expect(line).toContain("was refused by the network on its last try (the bundle ran out of gas)");
    expect(line).toContain("will try again");
    expect(line).toContain("Do not send it again");
  });
});

describe("SEND-FIX2 S4: a webview deadline is plain copy with the raw text as detail", () => {
  it("an InvokeTimeout becomes a sentence without the command's name or the milliseconds", () => {
    const raw = 'command "pq_call_prepare" timed out after 360000ms';
    const e = toPqCallError(Object.assign(new Error(raw), { name: "InvokeTimeout", command: "pq_call_prepare", ms: 360000 }));
    expect(e).toBeInstanceOf(PqCallError);
    expect(e.message).toContain("did not finish preparing this call in time");
    expect(e.message).not.toMatch(/pq_call_prepare|360000|timed out after/);
    expect(e.detail).toBe(raw);
  });

  it("a prepare that times out rejects with that sentence", async () => {
    const io: PqCallIo = {
      mode: "tauri",
      invoke: async () => {
        throw Object.assign(new Error('command "pq_call_prepare" timed out after 360000ms'), { name: "InvokeTimeout", command: "pq_call_prepare" });
      },
    };
    const err = await preparePqCall(io, MEMBER, "1", "0x").catch((e: unknown) => e);
    expect((err as PqCallError).message).toContain("Nothing was signed or sent");
    expect((err as PqCallError).message).not.toContain("pq_call_prepare");
  });
});

// 0.6.2 hardening: the member-account call review is core's decode of the call, or the raw
// call with the acknowledgement rule.
describe("the call review (decoded, or raw with the acknowledgement)", () => {
  const token = "0x" + "33".repeat(20);
  const decoded: CallReview = { action: `Transfer 1000 to 0x${"44".repeat(20)} via token ${token} (transfer calldata)`, destination: token, valueWei: "0", selector: "0xa9059cbb", data: "0xa9059cbb" + "00".repeat(64), requiresRawAck: false, origin: "local-user" };
  const rawData = "0xdeadbeef" + "ab".repeat(40);
  const raw: CallReview = { action: "Unrecognized", destination: token, valueWei: "7", selector: "0xdeadbeef", data: rawData, requiresRawAck: true, origin: "agent:hermes" };
  const call = (review: CallReview | undefined): PqCallReady => ({ ...r, to: token, valueWei: review?.valueWei ?? "0", data: review?.data ?? "0xdeadbeef", review });

  it("a decoded call's review view carries core's action, target, value and who asked", () => {
    const v = reviewView(call(decoded));
    expect(v.requiresRawAck).toBe(false);
    expect(v.decoded.action).toBe(decoded.action);
    expect(v.decoded.destination).toBe(token);
    expect(v.decoded.cost).toContain("0 SALT");
    expect(v.origin).toBe("local-user");
    expect(v.id).toBe("c1");
  });

  it("a call core could not decode needs the raw acknowledgement and names the agent that asked", () => {
    const v = reviewView(call(raw));
    expect(v.requiresRawAck).toBe(true);
    expect(v.origin).toBe("agent:hermes");
    expect(v.decoded.action).toBe("Unrecognized");
  });

  it("a contract call whose answer carries no review is treated as raw, never as decoded", () => {
    const v = reviewView(call(undefined));
    expect(v.requiresRawAck).toBe(true);
    // A plain send needs no decode: it is its recipient and amount.
    expect(reviewView(r).requiresRawAck).toBe(false);
  });

  it("the summary of a raw call says it cannot be decoded and shows the target, value, selector and every byte", () => {
    const text = callSummary(call(raw), "Contract call · run()").join(" ");
    expect(text).toMatch(/cannot decode this call/i);
    expect(text).toContain("raw data");
    expect(text).toContain(token);
    expect(text).toContain("0xdeadbeef");
    expect(text).toContain(rawData);
    expect(text).toContain("7");
    expect(text).toContain("agent:hermes");
    // The name the requester gave the call is theirs, not core's reading of the bytes.
    expect(text).toMatch(/the requester calls it/i);
    expect(text).not.toMatch(/calldata 0xdeadbeef, \d+ bytes\)\./);
  });

  it("the summary of a decoded call is core's decode", () => {
    const text = callSummary(call(decoded), "Contract call · transfer(address,uint256)").join(" ");
    expect(text).toContain(decoded.action);
    expect(text).not.toMatch(/cannot decode/i);
  });

  it("approve passes the acknowledgement to core's submit, and prepare passes who asked", async () => {
    const { x, calls } = io();
    await approvePqCall(x, call(raw), true);
    expect(calls).toEqual([
      ["sign_approve", { id: "c1", rawAck: true }],
      ["pq_call_submit", { ceremonyId: "c1", sigHex: "0xabc", rawAck: true }],
    ]);
    const p = io();
    await preparePqCall(p.x, token, "0", rawData, "agent:hermes");
    expect(p.calls[0]).toEqual(["pq_call_prepare", { to: token, valueWei: "0", data: rawData, origin: "agent:hermes" }]);
  });
});
