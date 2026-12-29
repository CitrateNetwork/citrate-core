// UI-02. Exercise the actual corner card and mint ceremony adapters. Synthetic IPC only.
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";
import type { StarkIo } from "../identity/starkMembership";
import type { PqMintReady } from "../identity/pqMint";
import type { HookState } from "./onboardingHooks";
import type { ProgressIo, ProgressReads } from "./OnboardingProgress";
import type { NodeGrantStatus } from "../wallet/nodeGrant";
import { memberTokenHook, resetMemberTokenSession, startMemberTokenAuto } from "../identity/memberTokenAuto";
import { MINT_PENDING_KEY, checkingManualMint, pendingMint, sendReviewedMint } from "../identity/mintRecovery";
import { setSetupBadgeExpanded } from "./setupBadgePref";
import { SetupBadge } from "./SetupBadge";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const account = "0x" + "17".repeat(20);
const attestor = "0x" + "22".repeat(20);
const ready: PqMintReady = {
  account, ceremony: { id: "one", origin: "local-user", kind: "personal_sign", chainId: 40204, decoded: { action: "mint", cost: "sponsored", destination: account }, requiresRawAck: false },
  deploying: false, mintContract: "0x" + "6c".repeat(20), paymaster: "0x" + "77".repeat(20),
  maxCostWei: "1", userOpHash: "0x" + "98".repeat(32), proofBytes: 210, proveMs: 4, expiresInSecs: 120,
};
const grant: NodeGrantStatus = {
  available: true, reason: null, pool: "0x" + "01".repeat(20), tokenId: null, memberStatus: 0,
  bondStatus: "none", grantedWei: "0", ownStakeWei: "0", unbondAt: 0, bondOwner: null, bondRequirementWei: "10",
};
let reads: ProgressReads;
const run = vi.fn();
const progress: ProgressIo = { read: async () => reads, run };
const go = vi.fn();
const store = { go } as unknown as Store;
const called = vi.fn();
const native: StarkIo = { mode: "tauri", invoke: async (cmd, args) => called(cmd, args), listen: async () => () => {} };
vi.mock("../identity/starkMembership", async (orig) => ({
  ...(await orig<typeof import("../identity/starkMembership")>()),
  defaultStarkIo: async () => native,
}));

let root: Root;
let el: HTMLElement;
let overCap: boolean;
let sentAnswer: () => unknown;
let receipt: unknown;
let relay: string;
let signAnswer: () => unknown;
const count = (cmd: string) => called.mock.calls.filter(([c]) => c === cmd).length;
const element = (id: string) => el.querySelector<HTMLButtonElement>('[data-testid="' + id + '"]');
const state = (step: string) => el.querySelector('[data-step="' + step + '"]')?.getAttribute("data-state");

async function render(identity = "member-a", addr = account) {
  const s = { ...freshState("p1"), signedIn: true, s2: "verified" as const, authSub: identity, pqAddr: addr };
  await act(async () => root.render(<SetupBadge mode="tauri" store={store} io={progress} s={s} />));
}

async function click(id: string, double = false) {
  const control = element(id);
  expect(control, id).toBeTruthy();
  expect(control?.disabled, id).toBe(false);
  await act(async () => {
    control!.click();
    if (double) control!.click();
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  localStorage.clear();
  setSetupBadgeExpanded(true);
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
  overCap = false;
  receipt = { state: "pending" };
  relay = "minting";
  signAnswer = () => ({ sigHex: "synthetic-signature" });
  sentAnswer = () => ({ userOpHash: ready.userOpHash, validUntilSecs: Math.floor(Date.now() / 1000) + 500 });
  reads = {
    checkoutOpen: true, order: { kind: "order", orderState: "paid", issuanceState: null, detail: null },
    standing: {
      applies: true, copy: { code: "not_minted", text: "Verified", next: null, ok: false }, detail: null,
      facts: { signedIn: true, kyc: "verified", account: "bound", memberKey: true, commitment: "committed", deployed: false, minted: false },
    },
    bond: { kind: "read", status: grant }, enrollHook: null,
    tokenHook: { phase: "needs-approval", mintReview: true, text: "Review the mint." },
  };
  called.mockImplementation((cmd: string) => {
    switch (cmd) {
      case "membership_stark_identity": return { commitment: "0x1234" };
      case "membership_stark_registration": return { state: "committed", kycStatus: "verified", mintReady: true, message: "Registered.", attestor };
      case "membership_pq_account": return { address: account, guardians: 0 };
      case "membership_pq_bind_prepare": return { bound: true, account };
      case "membership_standing": return reads.standing;
      case "membership_node_grant_status": return reads.bond.kind === "read" ? reads.bond.status : null;
      case "membership_pq_mint_prepare":
        if (overCap) throw { message: "Estimate exceeds the gas cap.", detail: "sponsor_private_code" };
        return ready;
      case "sign_approve": return signAnswer();
      case "sign_reject": case "membership_pq_mint_cancel": return;
      case "membership_pq_mint_submit": return sentAnswer();
      case "membership_pq_mint_status": return receipt;
      case "membership_auto_step": return { phase: relay, account, nextCheckSecs: 30 };
      default: throw new Error("Unexpected call " + cmd);
    }
  });
});

afterEach(() => {
  resetMemberTokenSession();
  act(() => root.unmount());
  el.remove();
  setSetupBadgeExpanded(false);
  localStorage.clear();
  vi.useRealTimers();
});

describe("UI-02 · review a membership without leaving setup", () => {
  it("prepares once, requires explicit approval, restores pending after folding and waits separately for the bond", async () => {
    await render();
    expect(state("id-verified")).toBe("done");
    expect(state("member-token")).toBe("action");
    expect(element("stark-attestor")).toBeNull();
    expect(element("setup-review-link")?.closest("[data-step]")?.getAttribute("data-step")).toBe("member-token");
    await click("setup-review-link");
    expect(document.activeElement?.getAttribute("aria-label")).toBe("Review membership");
    expect(document.activeElement?.closest("[data-step]")?.getAttribute("data-step")).toBe("node-bond");
    await click("stark-mint", true);
    expect(count("membership_pq_mint_prepare")).toBe(1);
    expect(called).toHaveBeenCalledWith("membership_pq_mint_prepare", { attestor });
    expect(element("pq-confirm")?.textContent).toContain("40204");
    expect(element("pq-confirm")?.textContent).toContain(account);
    expect(count("sign_approve")).toBe(0);
    await click("pq-approve", true);
    expect(count("sign_approve")).toBe(1);
    expect(count("membership_pq_mint_submit")).toBe(1);
    expect(element("stark-mint")).toBeNull();
    expect(localStorage.getItem(MINT_PENDING_KEY)).not.toContain("synthetic-signature");
    await click("setup-badge-hide");
    await click("setup-badge");
    expect(element("pq-status")?.textContent).toContain(ready.userOpHash);
    expect(element("stark-mint")).toBeNull();
    expect(state("node-bond")).toBe("waiting");
    reads = { ...reads, bond: { kind: "read", status: { ...grant, tokenId: "8", memberStatus: 1 } } };
    await click("setup-badge-refresh");
    expect(state("member-token")).toBe("done");
    expect(state("node-bond")).toBe("running");
    reads = { ...reads, bond: { kind: "read", status: { ...grant, tokenId: "8", memberStatus: 1, bondStatus: "active", grantedWei: "10", bondOwner: account } } };
    await click("setup-badge-refresh");
    expect(state("node-bond")).toBe("done");
    expect(go).not.toHaveBeenCalled();
    expect(run).not.toHaveBeenCalled();
  });

  it("keeps paid and verified progress after a gas refusal, then cancellation signs nothing", async () => {
    overCap = true;
    reads.tokenHook = { phase: "failed", text: "The relay refused this mint." };
    await render();
    await click("stark-mint");
    expect(element("stark-error")?.textContent).toContain("gas cap");
    expect(el.textContent).not.toContain("sponsor_private_code");
    expect(state("paid")).toBe("done");
    expect(state("id-verified")).toBe("done");
    overCap = false;
    await click("stark-mint");
    await click("pq-cancel");
    expect(count("sign_reject")).toBe(1);
    expect(count("membership_pq_mint_cancel")).toBe(1);
    expect(count("sign_approve")).toBe(0);
    expect(element("pq-confirm")).toBeNull();
    expect(go).not.toHaveBeenCalled();
  });

  it("scope changes unmount the old ceremony, and never prepare for an unexpected account", async () => {
    await render();
    await click("stark-mint");
    expect(element("pq-confirm")).toBeTruthy();
    await render("member-b", "0x" + "2d".repeat(20));
    expect(element("pq-confirm")).toBeNull();
    await click("stark-mint");
    expect(element("stark-error")?.textContent).toContain("account changed");
    expect(count("membership_pq_mint_prepare")).toBe(1);
    expect(count("sign_approve")).toBe(0);
  });

  it("reconciles a token minted while the confirmation was open before any signature", async () => {
    await render();
    await click("stark-mint");
    reads = { ...reads, standing: { ...reads.standing!, facts: { ...reads.standing!.facts, minted: true } } };
    await click("pq-approve");
    expect(state("member-token")).toBe("done");
    expect(count("sign_approve")).toBe(0);
    expect(count("membership_pq_mint_submit")).toBe(0);
  });

  it("sends the explicit link decision to the displayed ceremony and provides a cancel choice", async () => {
    const approval: HookState = { phase: "needs-approval", bindId: "link-8", text: "Link this account?", actionLabel: "Approve link" };
    reads.tokenHook = approval;
    await render();
    expect(element("onboarding-action-member-token")?.textContent).toBe("Approve link");
    const cancel = [...el.querySelectorAll("button")].find((b) => b.textContent === "Cancel");
    await act(async () => cancel!.click());
    expect(run).toHaveBeenCalledWith("member-token", { id: "link-8", approve: false });
    await click("onboarding-action-member-token", true);
    expect(run).toHaveBeenCalledWith("member-token", { id: "link-8", approve: true });
    expect(run).toHaveBeenCalledTimes(2);
  });
});

describe("UI-02 · interrupted and overlapping sends", () => {
  const send = () => sendReviewedMint(native, ready, () => true);

  it("keeps an uncertain send across restart and pauses the relay until the chain answers", async () => {
    sentAnswer = () => { throw new Error("Lost IPC reply"); };
    expect((await send()).outcomeUnknown).toBe(true);
    resetMemberTokenSession();
    startMemberTokenAuto({ io: native });
    await vi.advanceTimersByTimeAsync(0);
    expect(await memberTokenHook.read()).toMatchObject({ phase: "running", manualPending: true });
    expect(count("membership_auto_step")).toBe(0);
    expect(pendingMint(attestor)).toBeUndefined();
    reads.tokenHook = await memberTokenHook.read();
    await render();
    expect(element("pq-status")?.textContent).toContain(ready.userOpHash);
    await expect(send()).rejects.toThrow("already pending");
    expect(count("sign_approve")).toBe(1);
    receipt = { state: "included", success: true };
    expect(await checkingManualMint(native)).toBe(true);
    reads.standing!.facts.minted = true;
    expect(await checkingManualMint(native)).toBe(false);
    expect(pendingMint(account)).toBeUndefined();
  });

  it("does not overlap a relay that is awaiting inclusion even when the chain says none", async () => {
    startMemberTokenAuto({ io: native });
    await vi.advanceTimersByTimeAsync(0);
    expect(count("membership_auto_step")).toBe(1);
    await expect(send()).rejects.toThrow("already making");
    expect(count("sign_approve")).toBe(0);
  });

  it("clears stale live progress synchronously on an identity or member-account change", async () => {
    const { Store } = await import("../shell/store");
    const session = new Store();
    session.setState({ signedIn: true, authSub: "user-a", pqAddr: account });
    for (const change of [{ authSub: "user-b" }, { pqAddr: attestor }, { signedIn: false }]) {
      relay = "live";
      startMemberTokenAuto({ io: native });
      await vi.advanceTimersByTimeAsync(0);
      expect((await memberTokenHook.read()).phase).toBe("done");
      session.setState(change);
      expect((await memberTokenHook.read()).phase).toBe("idle");
    }
  });

  it("does not release an earlier member's operation on a late reply after switching accounts", async () => {
    await send();
    const checking = checkingManualMint(native);
    resetMemberTokenSession();
    reads.standing!.facts.minted = true;
    await checking;
    expect(pendingMint(account)?.hash).toBe(ready.userOpHash);
  });

  it("refuses the second in-flight approval and stops before submission after a session change", async () => {
    signAnswer = () => { resetMemberTokenSession(); return { sigHex: "test" }; };
    const first = send();
    await expect(send()).rejects.toThrow("already checking");
    await expect(first).rejects.toThrow("closed");
    expect(count("sign_approve")).toBe(1);
    expect(count("membership_pq_mint_submit")).toBe(0);
    expect(pendingMint(account)).toBeUndefined();
  });

  it.each([{ state: "dropped" }, { state: "included", success: false }])("rechecks before retrying a failed receipt ($state)", async (r) => {
    await send();
    receipt = r;
    reads.standing!.facts.minted = null;
    expect(await checkingManualMint(native)).toBe(true);
    reads.standing!.facts.minted = false;
    expect(await checkingManualMint(native)).toBe(false);
    reads.bond = { kind: "read", status: { ...grant, bondStatus: "active" } };
    await expect(send()).rejects.toThrow("token or bond");
    expect(count("sign_approve")).toBe(1);
  });

  it("makes a fresh review available after a definitive refusal", async () => {
    sentAnswer = () => { throw { message: "Over gas cap.", detail: "service_code" }; };
    await render();
    await click("stark-mint");
    await click("pq-approve");
    expect(element("stark-error")?.textContent).toContain("Over gas cap.");
    expect(pendingMint(account)).toBeUndefined();
    await click("stark-mint");
    expect(count("membership_pq_mint_prepare")).toBe(2);
    expect(count("sign_approve")).toBe(1);
    expect(state("id-verified")).toBe("done");
  });

  it("never treats clock expiry alone as a release while a receipt is pending or retrying", async () => {
    await send();
    vi.setSystemTime(Date.now() + 7200000);
    for (const state of ["pending", "retrying", "unexplained"]) {
      receipt = { state };
      expect(await checkingManualMint(native)).toBe(true);
    }
    receipt = { state: "noRecord" };
    reads.bond = { kind: "read", status: { ...grant, tokenId: "8", memberStatus: 1 } };
    expect(await checkingManualMint(native)).toBe(true);
    reads.bond = { kind: "read", status: grant };
    expect(await checkingManualMint(native)).toBe(false);
    expect(pendingMint(account)).toBeUndefined();
  });

  it("rejects a prepared request for a different network before approving", async () => {
    const stale = { ...ready, ceremony: { ...ready.ceremony, chainId: 1 } };
    await expect(sendReviewedMint(native, stale, () => true)).rejects.toThrow("network");
    expect(count("sign_approve")).toBe(0);
  });

  it("keeps a rejected approval unsigned, clears the review and allows a fresh preparation", async () => {
    signAnswer = () => { throw new Error("Member declined."); };
    await render();
    await click("stark-mint");
    await click("pq-approve");
    expect(element("stark-error")?.textContent).toContain("Member declined.");
    expect(pendingMint(account)).toBeUndefined();
    expect(count("membership_pq_mint_submit")).toBe(0);
    await click("stark-mint");
    expect(count("membership_pq_mint_prepare")).toBe(2);
  });

  it("stops before signing if the stored locator is unreadable", async () => {
    localStorage.setItem(MINT_PENDING_KEY, "{");
    await expect(send()).rejects.toThrow("storage");
    expect(count("sign_approve")).toBe(0);
  });
});
