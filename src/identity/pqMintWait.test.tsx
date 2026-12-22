// 0.6.2 (devnet proof 2026-12-14): the membership card says what is known about a sent mint that
// is not in a block (how long, until when it can still be included, that no reason was reported),
// and a refusal reads as a sentence with the service's code kept for diagnostics only.
import { beforeEach, describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { StarkMembershipView, type StarkMembershipViewProps } from "./StarkMembershipCard";
import { INCLUSION_SLACK_SECS, LATE_AFTER_SECS, approvePqMint, mintFailure, mintWait, statusLine, type PqMintReady } from "./pqMint";
import { clearUiErrors, getUiErrors } from "../shell/errorRing";

const HASH = "0x" + "cd".repeat(32);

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
  userOpHash: HASH,
  proofBytes: 627_634,
  proveMs: 180,
  expiresInSecs: 540,
};

describe("mintFailure", () => {
  beforeEach(() => clearUiErrors());

  it("shows core's sentence and keeps the service's code in the diagnostics ring only", () => {
    const text = mintFailure({
      message: "the call would fail on the network (the sponsor simulated it), so the sponsor did not pay for it. Nothing was signed or sent.",
      detail: "sponsor: -32001 mint_would_revert",
    });
    expect(text).toBe("the call would fail on the network (the sponsor simulated it), so the sponsor did not pay for it. Nothing was signed or sent.");
    expect(text).not.toContain("-32001");
    expect(text).not.toContain("mint_would_revert");
    expect(getUiErrors()).toEqual(["membership mint: sponsor: -32001 mint_would_revert"]);
  });

  it("passes a plain error or string through and records nothing", () => {
    expect(mintFailure(new Error("wallet locked"))).toBe("wallet locked");
    expect(mintFailure("this mint is no longer pending")).toBe("this mint is no longer pending");
    expect(getUiErrors()).toEqual([]);
  });

  it("never shows an object as text", () => {
    expect(mintFailure({ message: "Citrate's bundler could not be reached. Nothing was signed or sent.", detail: null })).not.toContain("[object");
    expect(mintFailure({ code: 7 })).not.toContain("[object");
  });
});

describe("mintWait", () => {
  const sentAt = 1_800_000_000;
  const validUntil = sentAt + 480;

  it("is waiting at first, late after five minutes, lapsed once the sponsor's approval has ended", () => {
    expect(mintWait(sentAt, validUntil, sentAt + 10)).toBe("waiting");
    expect(mintWait(sentAt, validUntil, sentAt + LATE_AFTER_SECS)).toBe("waiting");
    expect(mintWait(sentAt, validUntil, sentAt + LATE_AFTER_SECS + 1)).toBe("late");
    expect(mintWait(sentAt, validUntil, validUntil + INCLUSION_SLACK_SECS)).toBe("late");
    expect(mintWait(sentAt, validUntil, validUntil + INCLUSION_SLACK_SECS + 1)).toBe("lapsed");
  });

  it("never says lapsed when the approval's end was not read", () => {
    expect(mintWait(sentAt, 0, sentAt + 86_400)).toBe("late");
  });
});

describe("statusLine for a mint that is not in a block", () => {
  it("says how long, that no reason was reported, and that it can still be included", () => {
    const line = statusLine({ state: "pending" }, HASH, "late", true);
    expect(line).toContain(HASH);
    expect(line).toContain("not in a block");
    expect(line).toContain("has not reported a reason");
    expect(line).toContain("can still be included");
    expect(line).toContain("Core keeps checking");
    expect(statusLine({ state: "pending" }, HASH, "late", false)).toContain("Core has stopped checking");
  });

  it("says when it can no longer be included, without claiming an outcome it has not seen", () => {
    const line = statusLine({ state: "pending" }, HASH, "lapsed", false);
    expect(line).toContain("can no longer be included");
    expect(line).toContain("has not reported a reason");
    expect(line).toContain("prepare the mint again");
    expect(line).not.toContain("Waiting");
    expect(line).not.toContain("failed");
  });

  it("keeps the first minutes and an included mint as they were", () => {
    expect(statusLine({ state: "pending" }, HASH)).toBe(`Sent (operation ${HASH}). Waiting for it to be included in a block.`);
    expect(statusLine({ state: "included", success: true, transactionHash: "0xt", blockNumber: "9" }, HASH, "lapsed", false)).toBe(
      "Minted in block 9 (transaction 0xt).",
    );
  });
});

describe("approvePqMint", () => {
  it("returns the sponsor approval's end with the hash", async () => {
    const io = {
      mode: "tauri" as const,
      invoke: async <T,>(cmd: string): Promise<T> =>
        (cmd === "sign_approve" ? { sigHex: "ab".repeat(65) } : { userOpHash: HASH, validUntilSecs: 1_800_000_480 }) as T,
      listen: async () => () => {},
    };
    await expect(approvePqMint(io, READY)).resolves.toEqual({ userOpHash: HASH, validUntilSecs: 1_800_000_480, outcomeUnknown: false });
  });
});

describe("the membership card after sending", () => {
  const base: StarkMembershipViewProps = {
    identity: { commitment: "0x" + "ab".repeat(48) },
    error: null,
    busy: false,
    stage: null,
    account: { address: "0x" + "11".repeat(20), guardians: 0 },
    ready: null,
    binding: null,
    sent: null,
    registration: null,
    pollGaveUp: false,
    registrationFailed: false,
    attestor: "",
    onAttestor: () => {},
    onCreate: () => {},
    onRegister: () => {},
    onCheckAgain: () => {},
    onMint: () => {},
    onApprove: () => {},
    onCancel: () => {},
  };

  it("shows the late and the lapsed lines in the status row", () => {
    const late = renderToStaticMarkup(<StarkMembershipView {...base} sent={{ hash: HASH, status: { state: "pending" }, wait: "late", checking: true }} />);
    expect(late).toContain("has not reported a reason");
    const lapsed = renderToStaticMarkup(<StarkMembershipView {...base} sent={{ hash: HASH, status: { state: "pending" }, wait: "lapsed", checking: false }} />);
    expect(lapsed).toContain("can no longer be included");
  });
});
