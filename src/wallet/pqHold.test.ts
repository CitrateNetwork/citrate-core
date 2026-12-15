// SEND-FIX2 (0.6.2): a hold on new sends belongs to one network and one account, has a stated
// end, and stops holding at that end. The reviewer's probe is here: a hold for a call sent in
// 1970 must not keep the form closed.
import { describe, it, expect } from "vitest";
import { PQ_HOLD_CHECK_MS, PQ_HOLD_LONGEST_MS, holdEndText, holdEndsAtMs, holdHere, holdInScope, holdLine, timeoutSentence, type PqHold } from "./pqHold";

const HASH = "0x" + "42".repeat(32);
const MEMBER = "0x" + "a1".repeat(20);
const NET = "0x" + "e3".repeat(32);
const NOW = 1_800_000_000_000;
const hold = (over: Partial<PqHold> = {}): PqHold => ({ hash: HASH, to: MEMBER, valueWei: "1", label: "send of 1 SALT", sentAtMs: NOW, fromCore: true, ...over });
const here = { net: NET, account: MEMBER };

describe("Feature: a hold always has an end", () => {
  it("core's figure is the end; without one it is the sponsor's longest approval after the send", () => {
    expect(holdEndsAtMs(hold({ endsAtMs: NOW + 9 * 60_000 }))).toBe(NOW + 9 * 60_000);
    expect(holdEndsAtMs(hold())).toBe(NOW + PQ_HOLD_LONGEST_MS);
    expect(holdEndsAtMs(hold({ endsAtMs: Number.NaN }))).toBe(NOW + PQ_HOLD_LONGEST_MS);
    expect(PQ_HOLD_LONGEST_MS).toBe(62 * 60_000);
  });

  it("Given the end has passed, then the form is no longer held (a call sent in 1970 holds nothing)", () => {
    const h = hold({ endsAtMs: NOW + 60_000 });
    expect(holdHere(h, here, NOW)).toBe(h);
    expect(holdHere(h, here, NOW + 59_999)).toBe(h);
    expect(holdHere(h, here, NOW + 60_000)).toBeNull();
    // The reviewer's probe: core keeps listing a record sent in 1970.
    expect(holdHere(hold({ sentAtMs: 0, fromCore: true }), here, NOW)).toBeNull();
    // A hold only this session knows of ends the same way.
    expect(holdHere(hold({ fromCore: false }), here, NOW + PQ_HOLD_LONGEST_MS)).toBeNull();
    expect(holdHere(null, here, NOW)).toBeNull();
  });

  it("the Wallet asks core often enough to see a hold end soon after it does", () => {
    expect(PQ_HOLD_CHECK_MS).toBeLessThanOrEqual(60_000);
    expect(PQ_HOLD_CHECK_MS).toBeGreaterThanOrEqual(10_000);
  });
});

describe("Feature: a hold belongs to one network and one account", () => {
  it("Given another network, then this network's form is not held", () => {
    const h = hold({ net: NET, account: MEMBER, endsAtMs: NOW + 60_000 });
    expect(holdInScope(h, here)).toBe(true);
    expect(holdHere(h, { net: "0x" + "bb".repeat(32), account: MEMBER }, NOW)).toBeNull();
  });

  it("Given another member account, then it is not held either; an unread account stays held", () => {
    const h = hold({ net: NET, account: MEMBER, endsAtMs: NOW + 60_000 });
    expect(holdHere(h, { net: NET, account: "0x" + "c2".repeat(20) }, NOW)).toBeNull();
    expect(holdHere(h, { net: NET, account: MEMBER.toUpperCase().replace("0X", "0x") }, NOW)).toBe(h);
    // Before the account is read on this network nothing is assumed: the hold stands.
    expect(holdHere(h, { net: NET, account: "" }, NOW)).toBe(h);
  });
});

describe("Feature: the Send card says when the wait ends and how to ask again", () => {
  it("names the operation, the reason, the end and Check again", () => {
    const line = holdLine(hold({ endsAtMs: NOW + 9 * 60_000 - 5_000 }), NOW);
    expect(line).toContain(HASH);
    expect(line).toContain("has no confirmed outcome yet");
    expect(line).toContain("nothing goes out twice");
    expect(line).toContain("The wait ends by ");
    expect(line).toContain("(about 9 min from now)");
    expect(line).toContain("can no longer be included");
    expect(line).toContain("Check again");
  });

  it("an accepted call is said to be waiting for a block, not to be unconfirmed", () => {
    const line = holdLine(hold({ accepted: true, endsAtMs: NOW + 30_000 }), NOW);
    expect(line).toContain("was accepted and is waiting for a block");
    expect(line).not.toContain("no confirmed outcome");
    expect(line).toContain("(about 1 min from now)");
  });

  it("says so when core could not reach the services on its last check", () => {
    expect(holdLine(hold({ checked: false }), NOW)).toContain("could not reach the bundler or the network");
    expect(holdLine(hold({ checked: true }), NOW)).not.toContain("could not reach");
  });

  it("the end is a clock time on this device plus the minutes left", () => {
    expect(holdEndText(hold({ endsAtMs: NOW + 3 * 60_000 }), NOW)).toMatch(/^by .+ at the latest \(about 3 min from now\)$/);
  });

  it("no em-dash in the hold copy", () => {
    for (const h of [hold(), hold({ accepted: true }), hold({ checked: false })]) expect(holdLine(h, NOW)).not.toContain("—");
  });
});

describe("Feature (S4): a webview deadline that ran out is said in plain words", () => {
  it("names no command and no milliseconds, and claims only what is true", () => {
    for (const cmd of ["pq_call_prepare", "pq_call_account", "sign_approve", undefined]) {
      const line = timeoutSentence(cmd);
      expect(line).not.toMatch(/pq_call|sign_approve|\d+ ?ms|timed out after/);
      expect(line).toContain("in time");
    }
    expect(timeoutSentence("pq_call_prepare")).toContain("Nothing was signed or sent");
    // A signing step that timed out may or may not have signed: nothing is claimed about it.
    expect(timeoutSentence("sign_approve")).not.toContain("Nothing was signed");
  });
});
