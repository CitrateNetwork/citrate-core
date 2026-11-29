// L3-WP06 money-path setup cards (owner sign-off 2026-11-29, sprint V60-FB). Owner constraints:
// each card is read-only status plus a link to the existing guarded flow; no new payment path;
// discretionary copy; no reward or future-benefit wording. The cards' progress reads state the
// app already holds (Rule 7); their actions only open existing surfaces, or start the existing
// identity check (store.onS2Start, the same call the membership banner makes).
import { readFileSync, readdirSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { freshState, type AppState } from "../../../shell/state";
import { evaluateCards } from "../../progress";
import type { SetupCardDef } from "../../types";
import { activateValidatorCard, bondGrantCard, membershipCard, verifyIdentityCard, L3_MONEY_CARDS } from "./index";
import type { ActivationStatusView } from "../../../bridge/domains/node";

const base = (patch: Partial<AppState> = {}): AppState => ({ ...freshState("p1"), stage: "done", signedIn: true, netUnread: [], ...patch }) as AppState;
const ctx = (patch: Partial<AppState> = {}) => ({ s: base(patch), slices: {}, now: 1_000 });
const prog = (def: SetupCardDef, patch: Partial<AppState> = {}) => def.progress(ctx(patch));

describe("verify-identity card", () => {
  it("done_only_when_the_claim_says_verified", () => {
    expect(prog(verifyIdentityCard, { s2: "verified" }).status).toBe("done");
    expect(prog(verifyIdentityCard, { s2: "none" }).status).toBe("todo");
    expect(prog(verifyIdentityCard, { s2: "pending" }).status).toBe("running");
    expect(prog(verifyIdentityCard, { s2: "review" }).status).toBe("running");
    expect(prog(verifyIdentityCard, { s2: "failed" }).status).toBe("todo");
    expect(prog(verifyIdentityCard, { s2: "verified" }).source).toMatch(/userinfo/);
  });

  it("kyc_card_calls_onS2Start", async () => {
    const { store } = await import("../../../shell/store");
    const start = vi.spyOn(store, "onS2Start").mockImplementation(() => {});
    const poll = vi.spyOn(store, "startEntitlementPoll").mockImplementation(() => {});
    expect(verifyIdentityCard.action.kind).toBe("run");
    if (verifyIdentityCard.action.kind === "run") await verifyIdentityCard.action.run();
    expect(start).toHaveBeenCalledTimes(1);
    expect(poll).toHaveBeenCalledTimes(1);
    start.mockRestore();
    poll.mockRestore();
  });

  it("signed_out_is_unavailable", () => {
    expect(prog(verifyIdentityCard, { signedIn: false }).status).toBe("unavailable");
  });
});

describe("membership card", () => {
  it("done_from_the_membership_claim_only", () => {
    expect(prog(membershipCard, { tier: "pilot", entitlement: "active" }).status).toBe("done");
    expect(prog(membershipCard, { tier: "free", entitlement: "active" }).status).toBe("todo");
    expect(prog(membershipCard, { tier: "pilot", entitlement: "lapsed" }).status).toBe("todo");
    expect(prog(membershipCard, { tier: "free", s3: "paying" }).status).toBe("running");
    expect(prog(membershipCard, { tier: "free" }).source).toMatch(/userinfo/);
  });

  it("shows_whether_this_wallet_is_linked", () => {
    const addr = "0x" + "ab".repeat(20);
    expect(prog(membershipCard, { tier: "free", walletAddr: addr, custodyAddr: addr }).detail).toMatch(/wallet is linked/);
    expect(prog(membershipCard, { tier: "free", walletAddr: "", custodyAddr: addr }).detail).toMatch(/not linked/);
  });

  it("opens_the_existing_billing_checkout_never_a_new_payment_path", () => {
    expect(membershipCard.action).toEqual({ kind: "route", label: expect.any(String), route: "settings/billing" });
  });
});

describe("bond-grant card", () => {
  it("bond_card_done_only_from_hasGrant_chain_read", () => {
    expect(prog(bondGrantCard, { hasGrant: true }).status).toBe("done");
    expect(prog(bondGrantCard, { hasGrant: false }).status).toBe("todo");
    // Not read on this network yet (after a genesis switch): never "no grant".
    expect(prog(bondGrantCard, { hasGrant: false, netUnread: ["grant"] }).status).toBe("unavailable");
    expect(prog(bondGrantCard, { hasGrant: true, netUnread: ["grant"] }).status).toBe("unavailable");
    expect(prog(bondGrantCard, { hasGrant: true }).source).toMatch(/chain/);
  });
});

describe("activate-validator card", () => {
  const act = (patch: Partial<ActivationStatusView>): ActivationStatusView => ({ bondDeployed: true, bondActivated: false, registryStatus: 0, ...patch }) as ActivationStatusView;

  it("activate_card_hidden_until_bond_granted", () => {
    expect(activateValidatorCard.requires).toEqual(["bond-grant"]);
    const out = evaluateCards([activateValidatorCard], ctx({ hasGrant: false, activation: act({}) }), L3_MONEY_CARDS);
    expect(out.get("activate-validator")?.status).toBe("blocked");
  });

  it("done_only_when_the_registry_has_the_validator", () => {
    expect(prog(activateValidatorCard, { hasGrant: true, activation: null }).status).toBe("unavailable");
    expect(prog(activateValidatorCard, { hasGrant: true, activation: act({}) }).status).toBe("todo");
    expect(prog(activateValidatorCard, { hasGrant: true, activation: act({ bondActivated: true, registryStatus: 1, registryActive: true, activationEpoch: 1, currentEpoch: 2 }) }).status).toBe("done");
    expect(prog(activateValidatorCard, { hasGrant: true, activation: act({}) }).source).toMatch(/ValidatorRegistry/);
  });

  it("activate_card_opens_ceremony_never_signs", () => {
    // The card only opens Node Status, where the existing button opens the Signature Ceremony.
    expect(activateValidatorCard.action).toEqual({ kind: "route", label: expect.any(String), route: "node/status" });
  });
});

describe("money cards, owner constraints", () => {
  const dir = "src/setup/cards/money";
  const src = readdirSync(dir)
    .filter((f) => !f.includes(".test."))
    .map((f) => readFileSync(`${dir}/${f}`, "utf8"))
    .join("\n");
  // Code only: comments and doc lines may name the flows they link to.
  const code = src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");

  it("no_new_payment_or_signing_path", () => {
    for (const call of ["becomeMember", "renewMembership", "onS3Pay", "onS5Begin", "requestValidatorActivation", "linkWallet", "bridge.", "invoke(", "MembershipCheckout", "SignatureCeremony"]) {
      expect(code, call).not.toContain(call);
    }
    expect(code).not.toMatch(/checkout\s*\(/i);
    // The only store calls are the identity check and its poll, the banner's existing pair.
    expect([...code.matchAll(/store\.(\w+)\(/g)].map((m) => m[1]).sort()).toEqual(["onS2Start", "startEntitlementPoll"]);
  });

  it("no_reward_or_future_benefit_wording_and_no_em_dash", () => {
    const copy = L3_MONEY_CARDS.map((c) => [c.title, c.why, c.teach.changes, c.action.label].join(" ")).join(" ");
    expect(copy).not.toMatch(/reward|earn|yield|return|profit|income|benefit|will receive|you get/i);
    expect(src).not.toMatch(/—/);
    for (const c of L3_MONEY_CARDS) expect(c.agentOfferable, c.id).toBe(false);
  });

  it("copy_lint_catches_grant_promises", async () => {
    const { copyProblems } = await import("../../copy");
    // The two lines review round 1 found (they implied a grant follows membership).
    expect(copyProblems("It lands on chain after membership.")).toContain("grant promise wording");
    expect(copyProblems("Membership grants are held until your identity check is done.")).toContain("grant promise wording");
    for (const c of L3_MONEY_CARDS) expect([c.title, c.why, c.teach.changes].flatMap(copyProblems), c.id).toEqual([]);
  });

  it("registers_the_four_cards", async () => {
    const { listSetupCards } = await import("../../registry");
    await import("./index");
    expect(listSetupCards().map((c) => c.id)).toEqual(expect.arrayContaining(["verify-identity", "membership", "bond-grant", "activate-validator"]));
  });
});
