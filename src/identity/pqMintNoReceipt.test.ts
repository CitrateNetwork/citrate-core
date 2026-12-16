// 0.6.2: Citrate's bundler now says what it knows about a sent operation that has no receipt
// (no record of it, the last send was refused and it tries again, or the operation was dropped).
// The card says that in plain words, never reads "no record" as a failure or as a success, and an
// older bundler's plain "no receipt yet" still reads as before.
import { describe, expect, it } from "vitest";
import { STATUS_POLL_MAX_SECS, keepChecking, statusDetail, statusLine, type PqMintStatus } from "./pqMint";

const HASH = "0x" + "cd".repeat(32);
const DETAIL = "bundler: -32004 op_dropped: the EntryPoint refused the operation: AA33 reverted";

const NO_RECORD: PqMintStatus = { state: "noRecord", detail: "bundler: -32004 op_unknown: no record" };
const RETRYING: PqMintStatus = { state: "retrying", reason: "the network's entry point refused it", detail: DETAIL };
const DROPPED: PqMintStatus = { state: "dropped", reason: "the sponsor's approval for it ran out before it was included", detail: DETAIL };
const UNEXPLAINED: PqMintStatus = { state: "unexplained", detail: "bundler: -32004 op_parked: held" };
const INCLUDED: PqMintStatus = { state: "included", success: true, transactionHash: "0x" + "ee".repeat(32), blockNumber: "500" };

/** Nothing a service wrote reaches the member's line. */
const plain = (line: string) => {
  for (const raw of ["-32004", "op_unknown", "op_dropped", "bundle_refused", "op_parked", "AA33", "mempool"]) expect(line).not.toContain(raw);
};

describe("a sent mint the bundler has no record of", () => {
  it("says so plainly, keeps waiting, and claims neither a failure nor a mint", () => {
    const line = statusLine(NO_RECORD, HASH, "waiting", true);
    expect(line).toContain(HASH);
    expect(line).toContain("has no record of this operation");
    expect(line).toContain("Core keeps checking");
    expect(line).not.toMatch(/Minted|failed|refused|reverted|was not included/);
    plain(line);
    expect(keepChecking(NO_RECORD, "waiting", 1000, 1010)).toBe(true);
    expect(keepChecking(NO_RECORD, "late", 1000, 1400)).toBe(true);
  });

  it("stops at the same bounds as any other wait: fifteen minutes, or the end of the sponsor's approval", () => {
    expect(keepChecking(NO_RECORD, "late", 1000, 1000 + STATUS_POLL_MAX_SECS)).toBe(false);
    expect(keepChecking(NO_RECORD, "lapsed", 1000, 1100)).toBe(false);
    const stopped = statusLine(NO_RECORD, HASH, "late", false);
    expect(stopped).toContain("Core has stopped checking");
    const lapsed = statusLine(NO_RECORD, HASH, "lapsed", false);
    expect(lapsed).toContain("can no longer be included");
    expect(lapsed).toContain("prepare the mint again");
    plain(stopped);
    plain(lapsed);
  });
});

describe("a sent mint whose last send was refused", () => {
  it("gives the reason as a sentence and says the bundler tries again", () => {
    const line = statusLine(RETRYING, HASH, "waiting", true);
    expect(line).toContain("the network's entry point refused it");
    expect(line).toContain("tries again");
    expect(line).not.toMatch(/Minted|will not be included/);
    plain(line);
    expect(keepChecking(RETRYING, "waiting", 1000, 1010)).toBe(true);
  });
});

describe("a sent mint the bundler dropped", () => {
  it("is final: the reason as a sentence, no membership minted, and the card stops checking", () => {
    const line = statusLine(DROPPED, HASH, "waiting", false);
    expect(line).toContain(HASH);
    expect(line).toContain("the sponsor's approval for it ran out before it was included");
    expect(line).toContain("will not be included");
    expect(line).toContain("prepare the mint again");
    expect(line).not.toContain("Minted");
    plain(line);
    expect(keepChecking(DROPPED, "waiting", 1000, 1010)).toBe(false);
  });
});

describe("a reason word this version does not know", () => {
  it("gets a general sentence and keeps waiting", () => {
    const line = statusLine(UNEXPLAINED, HASH, "waiting", true);
    expect(line).toContain("not in a block");
    expect(line).toContain("Core keeps checking");
    expect(line).not.toMatch(/Minted|will not be included/);
    plain(line);
    expect(keepChecking(UNEXPLAINED, "waiting", 1000, 1010)).toBe(true);
  });
});

describe("both bundler versions", () => {
  it("an older bundler's plain pending reads as before", () => {
    expect(statusLine({ state: "pending" }, HASH)).toBe(`Sent (operation ${HASH}). Waiting for it to be included in a block.`);
    expect(keepChecking({ state: "pending" }, "waiting", 1000, 1010)).toBe(true);
    expect(keepChecking(null, "waiting", 1000, 1010)).toBe(true);
  });

  it("a receipt ends the wait whatever was said before", () => {
    expect(statusLine(INCLUDED, HASH, "late", true)).toContain("Minted in block 500");
    expect(keepChecking(INCLUDED, "waiting", 1000, 1010)).toBe(false);
  });

  it("only the new answers carry a detail for the diagnostics ring", () => {
    expect(statusDetail(NO_RECORD)).toBe("bundler: -32004 op_unknown: no record");
    expect(statusDetail(DROPPED)).toBe(DETAIL);
    expect(statusDetail({ state: "pending" })).toBeNull();
    expect(statusDetail(INCLUDED)).toBeNull();
    expect(statusDetail(null)).toBeNull();
  });
});
