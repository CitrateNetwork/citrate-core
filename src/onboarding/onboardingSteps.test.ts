// CORE-ONBOARD-064: the onboarding progress model.
//   - Every step says what its data source says; unknown is "unread", never "no" (Rule 1).
//   - ID verification is optional (owner decision 2026-12-20): "Later" never blocks a non-KYC step,
//     and every KYC-dependent step says it starts after verification.
//   - "Paid" is claimed only from chain truth (a bond, S3 settled), never from a checkout opened.
//   - The hooks of MEMBER-TOKEN-064 and PRODUCE-EARN-064 run only when their step is ready.
import { describe, expect, it } from "vitest";
import type { NodeGrantRead, NodeGrantStatus } from "../wallet/nodeGrant";
import type { StandingView } from "../wallet/membershipStanding";
import { foldKyc, hookToRun, onboardingComplete, onboardingSteps, VERIFY_TO_PRODUCE, type ProgressFacts, type StepId } from "./onboardingSteps";

const STATUS: NodeGrantStatus = {
  available: true,
  reason: null,
  pool: "0xb5033704675414a784e0b82a4d8dba7e18b635cb",
  tokenId: "7",
  memberStatus: 1,
  bondStatus: "active",
  grantedWei: "200000000000000000000",
  ownStakeWei: "0",
  unbondAt: 0,
  bondOwner: "0x1111111111111111111111111111111111111111",
  bondRequirementWei: "200000000000000000000",
};
const BONDED: NodeGrantRead = { kind: "read", status: STATUS };
const NO_BOND: NodeGrantRead = { kind: "read", status: { ...STATUS, bondStatus: "none", grantedWei: "0" } };

function standing(kyc: StandingView["facts"]["kyc"], minted: boolean | null, copy: StandingView["copy"] = null): StandingView {
  return {
    applies: true,
    copy,
    facts: { signedIn: true, kyc, memberKey: true, account: "bound", deployed: true, commitment: "committed", minted },
    detail: null,
  };
}

function facts(over: Partial<ProgressFacts> = {}): ProgressFacts {
  return {
    signedIn: true,
    s2: "none",
    kycLater: false,
    standing: null,
    s3: "idle",
    checkoutOpenedAt: null,
    checkoutOpen: true,
    order: null,
    bond: { kind: "no-account" },
    tokenHook: null,
    enrollHook: null,
    node: "synced",
    miningHold: null,
    productionEnabled: true,
    producing: null,
    ...over,
  };
}

const at = (f: ProgressFacts, id: StepId) => {
  const st = onboardingSteps(f).find((x) => x.id === id);
  if (!st) throw new Error("no step " + id);
  return st;
};

describe("the steps, in order", () => {
  it("lists the seven steps in the order the member meets them", () => {
    expect(onboardingSteps(facts()).map((s) => s.id)).toEqual(["signed-in", "paid", "id-verified", "member-token", "node-enrolled", "node-bond", "producing"]);
  });

  it("signed out: only sign-in is an action; the rest waits", () => {
    const f = facts({ signedIn: false });
    expect(at(f, "signed-in")).toMatchObject({ state: "action", action: "sign-in" });
    expect(at(f, "paid").state).toBe("waiting");
    expect(at(f, "id-verified").state).toBe("waiting");
    expect(hookToRun(f)).toBeNull();
  });
});

describe("KYC is optional", () => {
  it("unverified: verify is offered and marked optional; the KYC-dependent steps say why they wait", () => {
    const f = facts();
    const kyc = at(f, "id-verified");
    expect(kyc).toMatchObject({ state: "action", action: "verify", optional: true });
    expect(kyc.text).toContain(VERIFY_TO_PRODUCE);
    expect(at(f, "member-token")).toMatchObject({ state: "waiting" });
    expect(at(f, "node-bond").text).toBe(VERIFY_TO_PRODUCE);
    expect(at(f, "producing").text).toBe("Your node is running as a full node. " + VERIFY_TO_PRODUCE);
  });

  it("Later keeps verify on offer and blocks nothing that does not need KYC", () => {
    const f = facts({ kycLater: true });
    expect(at(f, "id-verified")).toMatchObject({ state: "later", action: "verify" });
    expect(at(f, "paid")).toMatchObject({ state: "action", action: "checkout" });
    expect(at(f, "producing").state).toBe("waiting");
  });

  it("verified (from identity's standing, or from /userinfo when the standing is not read) is done", () => {
    expect(at(facts({ standing: standing("verified", false) }), "id-verified").state).toBe("done");
    expect(at(facts({ s2: "verified" }), "id-verified").state).toBe("done");
  });

  it("identity's standing wins over a stale local state", () => {
    expect(foldKyc({ s2: "pending", standing: standing("not_started", null) })).toBe("not_started");
    expect(foldKyc({ s2: "verified", standing: standing("revoked", null) })).toBe("refused");
    expect(foldKyc({ s2: "pending", standing: standing("unknown", null) })).toBe("pending");
  });

  it("pending and review are running, with no action", () => {
    expect(at(facts({ s2: "pending" }), "id-verified")).toMatchObject({ state: "running", action: null });
    expect(at(facts({ standing: standing("needs_review", null) }), "id-verified").text).toContain("in review");
  });

  it("a refused verification offers verify again with identity's own sentence", () => {
    const st = standing("rejected", null, { code: "kyc_rejected", text: "Your identity verification was not accepted.", next: "Verify again.", ok: false });
    const kyc = at(facts({ standing: st }), "id-verified");
    expect(kyc).toMatchObject({ state: "action", action: "verify" });
    expect(kyc.text).toContain("Your identity verification was not accepted.");
  });
});

describe("paid is claimed only from chain truth", () => {
  it("a bond or S3 settled is paid", () => {
    expect(at(facts({ bond: BONDED, s2: "verified" }), "paid")).toMatchObject({ state: "done", text: "Your membership is paid." });
    expect(at(facts({ s3: "settled", s2: "verified" }), "paid").state).toBe("done");
  });

  it("paid but unverified says to verify, not an error", () => {
    expect(at(facts({ s3: "settled" }), "paid")).toMatchObject({ state: "done", text: "Paid. Verify your ID to start producing and earning." });
  });

  it("a checkout opened is not paid", () => {
    const st = at(facts({ s3: "paying", checkoutOpenedAt: 1 }), "paid");
    expect(st.state).toBe("running");
    expect(st.text).toContain("If you paid, verify your ID next");
    expect(at(facts({ s3: "paying", s2: "verified" }), "paid").text).toContain("Once the payment is confirmed");
  });

  it("a closed checkout is said plainly and offers no checkout", () => {
    const st = at(facts({ checkoutOpen: false }), "paid");
    expect(st).toMatchObject({ state: "blocked", action: null });
    expect(st.text).toContain("not open right now");
  });

  it("an unread checkout state still offers checkout (core-membership's own gate decides)", () => {
    expect(at(facts({ checkoutOpen: null }), "paid")).toMatchObject({ state: "action", action: "checkout" });
  });

  it("core-membership's order says paid right after payment, before any bond (core-membership#104)", () => {
    const order = (orderState: string, issuanceState: string | null = null) => ({ kind: "order" as const, orderState, issuanceState, detail: null });
    for (const state of ["paid", "granting", "granted", "active", "renewed"]) {
      const st = at(facts({ order: order(state, "waiting_for_kyc") }), "paid");
      expect(st.state, state).toBe("done");
      expect(st.text).toBe("Paid. Verify your ID to start producing and earning.");
    }
    expect(at(facts({ order: order("paid"), s2: "verified" }), "paid").text).toBe("Your membership is paid.");
    // Even while checkout is closed now, a paid order is paid.
    expect(at(facts({ order: order("active"), checkoutOpen: false }), "paid").state).toBe("done");
  });

  it("a lapsed order offers renewal; no order, an unread order or a draft fall back to the other sources", () => {
    const lapsed = at(facts({ order: { kind: "order", orderState: "lapsed", issuanceState: null, detail: null } }), "paid");
    expect(lapsed).toMatchObject({ state: "action", action: "checkout" });
    expect(lapsed.text).toContain("lapsed");
    expect(at(facts({ order: { kind: "none", orderState: null, issuanceState: null, detail: null } }), "paid")).toMatchObject({ state: "action", action: "checkout" });
    expect(at(facts({ order: { kind: "order", orderState: "draft", issuanceState: null, detail: null } }), "paid").state).toBe("action");
    expect(at(facts({ order: null, s3: "paying", checkoutOpenedAt: 1 }), "paid").state).toBe("running");
  });
});

describe("member token, enrollment and bond", () => {
  const verified = { s2: "verified" as const };

  it("without a hook, an unminted token points at the manual path with identity's sentence", () => {
    const st = standing("verified", false, { code: "not_minted", text: "You are verified and registered. Your membership is not minted yet.", next: "Mint your membership (Wallet, Identity).", ok: false });
    expect(at(facts({ ...verified, standing: st }), "member-token")).toMatchObject({ state: "action", action: "member-token" });
  });

  it("an unread token is unread, not 'no token'", () => {
    expect(at(facts({ ...verified, standing: standing("verified", null) }), "member-token").state).toBe("unread");
  });

  it("with the MEMBER-TOKEN hook, its read decides the step and an idle hook is run", () => {
    const f = facts({ ...verified, tokenHook: { phase: "idle", text: "Ready to mint." } });
    expect(at(f, "member-token").state).toBe("waiting");
    expect(hookToRun(f)).toBe("member-token");
    const f2 = facts({ ...verified, tokenHook: { phase: "needs-approval", text: "Approve the mint." } });
    expect(at(f2, "member-token")).toMatchObject({ state: "action", action: "member-token" });
    expect(hookToRun(f2)).toBeNull();
  });

  it("the token hook starts at sign-in (its loop waits for KYC itself) and shows its own read", () => {
    expect(hookToRun(facts({ tokenHook: { phase: "idle", text: "" } }))).toBe("member-token");
    expect(hookToRun(facts({ signedIn: false, tokenHook: { phase: "idle", text: "" } }))).toBeNull();
    const waiting = facts({ kycLater: true, tokenHook: { phase: "running", text: "Waiting for your ID verification." } });
    expect(hookToRun(waiting)).toBeNull();
    expect(at(waiting, "member-token")).toMatchObject({ state: "running", text: "Waiting for your ID verification." });
    const bind = facts({ tokenHook: { phase: "needs-approval", text: "Approve linking your member account." } });
    expect(at(bind, "member-token")).toMatchObject({ state: "action", action: "member-token" });
  });

  it("UI-RECONCILE-066: a stale scheduler answer never hides a token the chain shows (standing balanceOf)", () => {
    // The scheduler last said "approve the mint" (or failed) and sleeps for hours; identity's
    // standing read MemberSBTv2.balanceOf(member account) = 1 since. The chain wins.
    for (const phase of ["needs-approval", "failed", "running", "idle"] as const) {
      const f = facts({ ...verified, standing: standing("verified", true), tokenHook: { phase, text: "Open Wallet, Identity to approve the mint yourself." } });
      const token = at(f, "member-token");
      expect(token, phase).toMatchObject({ state: "done", action: null });
      const enroll = at(f, "node-enrolled");
      expect(enroll.text, phase).not.toContain("after your member token is minted");
      expect(hookToRun(f), phase).not.toBe("member-token");
    }
    // With the token on chain and an idle enrollment hook, enrollment starts.
    const f = facts({ ...verified, standing: standing("verified", true), tokenHook: { phase: "needs-approval", text: "" }, enrollHook: { phase: "idle", text: "" } });
    expect(hookToRun(f)).toBe("producer-enrollment");
  });

  it("UI-RECONCILE-066: a scheduler that says live is minted even when the standing was not read", () => {
    const f = facts({ ...verified, standing: standing("verified", null), tokenHook: { phase: "done", text: "Your member token is live." } });
    expect(at(f, "member-token").state).toBe("done");
  });

  it("enrollment is never started for an unverified member, even with a token", () => {
    const f = facts({ s2: "none", standing: standing("revoked", true), enrollHook: { phase: "idle", text: "" } });
    expect(hookToRun(f)).toBeNull();
  });

  it("enrollment waits for the token, then the PRODUCE-EARN hook runs (no bond needed)", () => {
    const minted = { ...verified, standing: standing("verified", true) };
    expect(at(facts(minted), "member-token").state).toBe("done");
    expect(at(facts(minted), "node-enrolled").state).toBe("blocked");
    const f = facts({ ...minted, enrollHook: { phase: "idle", text: "Ready to enroll." } });
    expect(hookToRun(f)).toBe("producer-enrollment");
    expect(at(facts({ ...minted, enrollHook: { phase: "done", text: "Enrolled." } }), "node-enrolled").state).toBe("done");
  });

  it("the bond step reads NodeGrantPool: active is done, none is waiting for Citrate, a failed read is unread", () => {
    const minted = { ...verified, standing: standing("verified", true) };
    expect(at(facts({ ...minted, bond: BONDED }), "node-bond").state).toBe("done");
    expect(at(facts({ ...minted, bond: NO_BOND }), "node-bond").state).toBe("running");
    expect(at(facts({ ...minted, bond: { kind: "failed", message: "node grant: the network read failed: timeout" } }), "node-bond")).toMatchObject({
      state: "unread",
      text: "node grant: the network read failed: timeout",
    });
  });
});

describe("producing", () => {
  it("a node that is off asks to start it", () => {
    expect(at(facts({ node: "off" }), "producing")).toMatchObject({ state: "action", action: "start-node" });
  });

  it("a verified member's held node shows the gate's own reason", () => {
    const st = at(facts({ s2: "verified", miningHold: "Block production is off: no wallet address yet." }), "producing");
    expect(st.state).toBe("waiting");
    expect(st.text).toContain("no wallet address yet");
  });

  it("validating with no hold is done, and every step done is complete", () => {
    // UI-RECONCILE-066: "validating" alone is no longer producer evidence on TOK1B; the enrolled
    // node is also seen in the producer sample (producing: true). Without it, see the next test.
    const f = facts({
      s2: "verified",
      s3: "settled",
      standing: standing("verified", true),
      enrollHook: { phase: "done", text: "Your node is enrolled." },
      bond: BONDED,
      node: "validating",
      producing: true,
    });
    expect(onboardingSteps(f).map((s) => s.state)).toEqual(["done", "done", "done", "done", "done", "done", "done"]);
    expect(onboardingComplete(onboardingSteps(f))).toBe(true);
  });

  it("record a past block only for an enrolled, enabled node that has caught up", () => {
    const ready = {
      s2: "verified" as const,
      s3: "settled" as const,
      standing: standing("verified", true),
      bond: BONDED,
    };
    // The r1007 activation word ("validating") is not producer evidence on TOK1B.
    for (const f of [
      facts({ ...ready, node: "validating", enrollHook: { phase: "running", text: "Not producing yet." } }),
      facts({ ...ready, node: "validating", enrollHook: { phase: "done", text: "Your node is enrolled." }, producing: null }),
      facts({ ...ready, node: "synced", enrollHook: { phase: "done", text: "Your node is enrolled." }, producing: false }),
      facts({ ...ready, node: "synced", enrollHook: { phase: "running", text: "Not producing yet." }, producing: true }),
      facts({ ...ready, node: "synced", enrollHook: { phase: "done", text: "Your node is enrolled." }, producing: true, miningHold: "Held." }),
    ]) {
      const st = at(f, "producing");
      expect(st.state).not.toBe("done");
      expect(st.title).toBe("Block production");
      expect(st.text).not.toContain("is producing blocks");
      expect(onboardingComplete(onboardingSteps(f))).toBe(false);
    }
    const seen = at(facts({ ...ready, enrollHook: { phase: "done", text: "Your node is enrolled." }, producing: true }), "producing");
    expect(seen).toMatchObject({ state: "done", title: "Block observed" });
    // Enrolled but not seen in the producer sample: says so, from the sample.
    const notSeen = at(facts({ ...ready, enrollHook: { phase: "done", text: "Your node is enrolled." }, producing: false }), "producing");
    expect(notSeen.text).toContain("No block from this node");
  });

  it("a cached block cannot hide Start or suggest that a follower is producing", () => {
    const observed = { enrollHook: { phase: "done" as const, text: "Enrolled" }, producing: true, s2: "verified" as const, standing: standing("verified", true) };
    for (const node of ["off", "error", "paused"] as const) {
      expect(at(facts({ ...observed, node }), "producing")).toMatchObject({ state: "action", action: "start-node" });
    }
    for (const node of ["syncing", "stalled", "prov"] as const) {
      expect(at(facts({ ...observed, node }), "producing").state).toBe("waiting");
    }
    expect(at(facts({ ...observed, productionEnabled: false }), "producing").text).toContain("following the network");
    expect(at(facts({ ...observed, productionEnabled: null }), "producing").state).toBe("waiting");
    expect(at(facts({ ...observed, miningHold: "Retry in 10 minutes." }), "producing").text).toContain("Retry in 10 minutes.");
  });

  it("no member copy has an em-dash", () => {
    for (const f of [facts(), facts({ s2: "verified" }), facts({ checkoutOpen: false }), facts({ kycLater: true }), facts({ signedIn: false })]) {
      for (const st of onboardingSteps(f)) expect(st.text).not.toContain("—");
    }
  });
});

describe("UI-02 · a token ID cannot override a membership restriction", () => {
  it.each([2, 3, 99])("blocks enrollment and another mint for token status %s", (memberStatus) => {
    const f = facts({
      standing: standing("verified", true),
      bond: { kind: "read", status: { ...STATUS, memberStatus } },
      tokenHook: { phase: "done", text: "Minted" },
      enrollHook: { phase: "idle", text: "Ready" },
    });
    expect(at(f, "member-token")).toMatchObject({ state: "blocked", action: null });
    expect(hookToRun(f)).toBeNull();
  });

  it("wakes the renewal scheduler for a lapsed token without enrolling", () => {
    const f = facts({
      standing: standing("verified", true),
      bond: { kind: "read", status: { ...STATUS, memberStatus: 3 } },
      tokenHook: { phase: "idle", text: "Waiting" },
      enrollHook: { phase: "idle", text: "Ready" },
    });
    expect(hookToRun(f)).toBe("member-token");
  });

  it("keeps a conflicting identity from using a token", () => {
    const conflict = standing("verified", true);
    conflict.facts.account = "conflict";
    const f = facts({ standing: conflict, bond: BONDED, enrollHook: { phase: "idle", text: "Ready" } });
    expect(at(f, "member-token").state).toBe("blocked");
    expect(hookToRun(f)).toBeNull();
  });
});
