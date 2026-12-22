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
import { makeBondGrantCard } from "./account";
import { makeActivateValidatorCard } from "./validator";
import { activationOnNetwork, bondGrantOnNetwork, tok1bOnNetwork } from "./network";
import { MEMBER_CHAIN_SLICE_ID, type MemberChainState } from "../../../wallet/memberChain";
import type { EnrollState, EnrollStatus } from "../../../shell/nodeEnroll";
import type { NodeGrantRead, NodeGrantStatus } from "../../../wallet/nodeGrant";
import type { ActivationStatusView } from "../../../bridge/domains/node";

// L3-WP06b: what a card may say depends on the contracts the build's address book pins. A book
// with the membership grant contracts (r1007) and one without them (TOK1B), by name only: the
// addresses are placeholders and nothing here is sent anywhere.
const A = (n: number) => "0x" + n.toString(16).padStart(40, "0");
const R1007_BOOK = { MembershipStakeVault: A(1), ValidatorRegistry: A(2) };
const TOK1B_BOOK = { MemberSBTv2: A(3), ValidatorRegistryV2: A(4) };
const grantCardR1007 = makeBondGrantCard(R1007_BOOK);
const grantCardTok1b = makeBondGrantCard(TOK1B_BOOK);
const validatorCardR1007 = makeActivateValidatorCard(R1007_BOOK);
const validatorCardTok1b = makeActivateValidatorCard(TOK1B_BOOK);
const MONEY_CARDS_R1007 = [verifyIdentityCard, membershipCard, grantCardR1007, validatorCardR1007];
const MONEY_CARDS_TOK1B = [verifyIdentityCard, membershipCard, grantCardTok1b, validatorCardTok1b];
// A book with neither the r1007 grant nor the TOK1B member token: nothing for either card.
const BARE_BOOK = { EntryPoint: A(5) };
const grantCardBare = makeBondGrantCard(BARE_BOOK);
const validatorCardBare = makeActivateValidatorCard(BARE_BOOK);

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
    expect(prog(grantCardR1007, { hasGrant: true }).status).toBe("done");
    expect(prog(grantCardR1007, { hasGrant: false }).status).toBe("todo");
    // Not read on this network yet (after a genesis switch): never "no grant".
    expect(prog(grantCardR1007, { hasGrant: false, netUnread: ["grant"] }).status).toBe("unavailable");
    expect(prog(grantCardR1007, { hasGrant: true, netUnread: ["grant"] }).status).toBe("unavailable");
    expect(prog(grantCardR1007, { hasGrant: true }).source).toMatch(/chain/);
  });

  // L3-WP06b: on a book with neither grant record the card has nothing to ask and says so, whatever
  // `hasGrant` holds, and never "no grant" or "could not be read".
  it("no_grant_contract_on_the_network_is_said_plainly_and_hasGrant_is_not_shown", () => {
    for (const hasGrant of [true, false, undefined]) {
      const p = prog(grantCardBare, { hasGrant } as Partial<AppState>);
      expect(p.status).toBe("unavailable");
      expect(p.detail).toBe("This network has no membership bond grant, so there is nothing to read here.");
      expect(p.source).toMatch(/address book/);
      expect(p.source).toMatch(/MembershipStakeVault/);
    }
    expect(grantCardBare.why).not.toMatch(/shows here/);
    expect(grantCardBare.why).toMatch(/not part of this network/);
    expect(grantCardBare.teach.changes).toMatch(/^Nothing\./);
    // An unavailable card shows no action button (SetupModal, SetupRailCard), so none is offered here.
    expect(grantCardR1007.action).toEqual({ kind: "route", label: "Open billing", route: "settings/billing" });
  });

  it("the_shipped_card_follows_this_builds_address_book", () => {
    expect(prog(bondGrantCard, { hasGrant: true }).status).toBe(bondGrantOnNetwork() ? "done" : "unavailable");
    expect(bondGrantOnNetwork(R1007_BOOK)).toBe(true);
    expect(bondGrantOnNetwork(TOK1B_BOOK)).toBe(false);
    expect(tok1bOnNetwork(TOK1B_BOOK)).toBe(true);
    expect(tok1bOnNetwork(R1007_BOOK)).toBe(false);
    expect(tok1bOnNetwork(BARE_BOOK)).toBe(false);
    // An empty or zero address is not a contract.
    expect(bondGrantOnNetwork({ MembershipStakeVault: "" })).toBe(false);
    expect(bondGrantOnNetwork({ MembershipStakeVault: A(0) })).toBe(false);
  });
});

describe("activate-validator card", () => {
  const act = (patch: Partial<ActivationStatusView>): ActivationStatusView => ({ bondDeployed: true, bondActivated: false, registryStatus: 0, ...patch }) as ActivationStatusView;

  it("activate_card_hidden_until_bond_granted", () => {
    expect(validatorCardR1007.requires).toEqual(["bond-grant"]);
    const out = evaluateCards([validatorCardR1007], ctx({ hasGrant: false, activation: act({}) }), MONEY_CARDS_R1007);
    expect(out.get("activate-validator")?.status).toBe("blocked");
  });

  it("done_only_when_the_registry_has_the_validator", () => {
    expect(prog(validatorCardR1007, { hasGrant: true, activation: null }).status).toBe("unavailable");
    expect(prog(validatorCardR1007, { hasGrant: true, activation: act({}) }).status).toBe("todo");
    expect(prog(validatorCardR1007, { hasGrant: true, activation: act({ bondActivated: true, registryStatus: 1, registryActive: true, activationEpoch: 1, currentEpoch: 2 }) }).status).toBe("done");
    expect(prog(validatorCardR1007, { hasGrant: true, activation: act({}) }).source).toMatch(/ValidatorRegistry/);
  });

  it("activate_card_opens_ceremony_never_signs", () => {
    // The card only opens Node Status, where the existing button opens the Signature Ceremony.
    expect(validatorCardR1007.action).toEqual({ kind: "route", label: expect.any(String), route: "node/status" });
    // On the TOK1B book the shipped card is the enroll card (UI-RECONCILE-066), whose action asks
    // the enrollment driver for the wallet review.
    expect(activateValidatorCard.action.kind).toBe(activationOnNetwork() ? "route" : "run");
  });

  // L3-WP06b: activation is MemberBond.activate into the v1 ValidatorRegistry. A book without those
  // contracts (and without the TOK1B member token) has no activation this build can start.
  it("no_activation_path_on_the_network_is_said_plainly_whatever_the_read_holds", () => {
    const reads = [null, act({}), act({ bondActivated: true, registryStatus: 1, registryActive: true, activationEpoch: 1, currentEpoch: 2 })];
    for (const activation of reads) {
      const p = prog(validatorCardBare, { hasGrant: true, activation });
      expect(p.status).toBe("unavailable");
      expect(p.detail).toBe("Validator activation is not available on this network in this version of the app.");
      expect(p.source).toMatch(/address book/);
    }
    const out = evaluateCards([validatorCardBare], ctx({ hasGrant: false, activation: act({}) }), [verifyIdentityCard, membershipCard, grantCardBare, validatorCardBare]);
    expect(out.get("activate-validator")?.status).toBe("unavailable");
    expect(validatorCardBare.why).not.toMatch(/needs a bond grant/);
    expect([validatorCardBare.why, validatorCardBare.teach.changes].join(" ")).not.toMatch(/Ready|approve/);
  });

  it("the_shipped_validator_card_follows_this_builds_address_book", () => {
    const p = prog(activateValidatorCard, { hasGrant: true, activation: act({}) });
    // On the TOK1B book the shipped card is the enroll card, which reads no `activation` (unread here).
    expect(p.status).toBe(activationOnNetwork() ? "todo" : "unavailable");
    expect(activationOnNetwork(R1007_BOOK)).toBe(true);
    expect(activationOnNetwork(TOK1B_BOOK)).toBe(false);
    // Half the path is no path: the vault without the v1 registry, or the reverse.
    expect(activationOnNetwork({ MembershipStakeVault: A(1), ValidatorRegistryV2: A(4) })).toBe(false);
    expect(activationOnNetwork({ ValidatorRegistry: A(2) })).toBe(false);
  });
});

// UI-RECONCILE-066: on TOK1B the two cards read the live chain answers the app already holds
// (slice l0.memberChain: membership_node_grant_status and node_enroll_status), not the r1007 reads.
describe("UI-RECONCILE-066: TOK1B bond and enrollment cards", () => {
  const grantStatus = (over: Partial<NodeGrantStatus> = {}): NodeGrantStatus =>
    ({
      available: true,
      reason: null,
      pool: A(6),
      tokenId: "1",
      memberStatus: 1,
      bondStatus: "active",
      grantedWei: (200n * 10n ** 18n).toString(),
      ownStakeWei: "0",
      unbondAt: 0,
      bondOwner: null,
      bondRequirementWei: (200n * 10n ** 18n).toString(),
      stakeWei: (200n * 10n ** 18n).toString(),
      ...over,
    }) as NodeGrantStatus;
  const enroll = (state: EnrollState, sentence = "Core's sentence."): EnrollStatus => ({
    state,
    sentence,
    step: state === "register-node" ? "registerNode" : state === "bind-keys" ? "bindKeys" : null,
    holder: "0x" + "85".repeat(20),
    tokenId: "0x01",
    edKey: "0x" + "33".repeat(32),
    nodeId: "0x" + "44".repeat(32),
    verifierDeployed: true,
  });
  const chain = (c: Partial<MemberChainState>) => ({
    s: base(),
    slices: { [MEMBER_CHAIN_SLICE_ID]: { grant: null, enroll: null, ...c } },
    now: 1_000,
  });
  const g = (read: NodeGrantRead) => grantCardTok1b.progress(chain({ grant: { read, at: 1 } }));
  const e = (status: EnrollStatus) => validatorCardTok1b.progress(chain({ enroll: { status, at: 1 } }));

  it("the bond card is done only for a bond the node grant pool holds", () => {
    const done = g({ kind: "read", status: grantStatus() });
    expect(done.status).toBe("done");
    expect(done.detail).toContain("200 SALT bonded");
    expect(done.source).toMatch(/NodeGrantPool/);
    expect(g({ kind: "read", status: grantStatus({ bondStatus: "none", grantedWei: "0" }) }).status).toBe("todo");
    expect(g({ kind: "read", status: grantStatus({ tokenId: null, bondStatus: "none" }) }).status).toBe("todo");
    // Unknown is not "no bond".
    expect(grantCardTok1b.progress(chain({})).status).toBe("unavailable");
    expect(grantCardTok1b.progress(chain({})).detail).toMatch(/not been read/);
    expect(g({ kind: "failed", message: "rpc down" }).status).toBe("unavailable");
    expect(g({ kind: "read", status: grantStatus({ available: false, reason: "No pool on this network." }) }).status).toBe("unavailable");
    // Never the r1007 hasGrant.
    expect(grantCardTok1b.progress({ ...chain({}), s: base({ hasGrant: true }) }).status).toBe("unavailable");
    expect(grantCardTok1b.title).toBe("Node bond");
    expect(grantCardTok1b.action).toEqual({ kind: "route", label: expect.any(String), route: "node/status" });
  });

  it("the enroll card follows node_enroll_status and says Core's sentence", () => {
    expect(e(enroll("enrolled", "Enrolled.")).status).toBe("done");
    expect(e(enroll("register-node")).status).toBe("todo");
    expect(e(enroll("bind-keys")).status).toBe("todo");
    expect(e(enroll("node-key-missing")).status).toBe("running");
    expect(e(enroll("network-not-open")).status).toBe("running");
    for (const st of ["no-member-token", "token-not-live", "node-of-another-token", "keys-on-another-node"] as const) {
      expect(e(enroll(st)).status, st).toBe("blocked");
    }
    expect(e(enroll("not-this-network")).status).toBe("unavailable");
    expect(e(enroll("bind-keys", "Approve the key binding.")).detail).toBe("Approve the key binding.");
    expect(e(enroll("enrolled")).source).toMatch(/ValidatorRegistryV2/);
    expect(validatorCardTok1b.progress(chain({})).status).toBe("unavailable");
    expect(validatorCardTok1b.title).toBe("Enroll your node");
    // Enrollment needs the member token only, never the bond card.
    expect(validatorCardTok1b.requires ?? []).toEqual([]);
    // "Producing blocks" is never claimed by a card: the node page shows the producer sample.
    for (const st of ["enrolled", "register-node", "node-key-missing"] as const) expect(e(enroll(st, "x")).detail).not.toMatch(/producing blocks/i);
  });

  it("the enroll card's action opens the next enrollment review through the existing driver", async () => {
    expect(validatorCardTok1b.action.kind).toBe("run");
    const ne = await import("../../../shell/nodeEnroll");
    // The action reads the active driver at click time (the Store's): a register-node status opens
    // the wallet review for that call, and nothing is signed here.
    const opened: string[] = [];
    const io = {
      invoke: async <T,>(cmd: string): Promise<T> =>
        (cmd === "node_enroll_status" ? enroll("register-node") : { step: "registerNode", to: A(4), valueWei: "0", data: "0x" }) as T,
    };
    ne.activateNodeEnrollment({
      pqIo: async () => io,
      earlierBlocks: async () => null,
      prepare: async () => ({}),
      openReview: (label) => opened.push(label),
      reviewOpen: () => false,
      armed: () => false,
      arm: async () => false,
      now: () => 0,
    });
    if (validatorCardTok1b.action.kind === "run") await validatorCardTok1b.action.run();
    expect(opened).toEqual(["Producer enrollment · register this node (1 of 2)"]);
    vi.restoreAllMocks();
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
    const copy = [...L3_MONEY_CARDS, ...MONEY_CARDS_R1007, ...MONEY_CARDS_TOK1B].map((c) => [c.title, c.why, c.teach.changes, c.action.label].join(" ")).join(" ");
    expect(copy).not.toMatch(/reward|earn|yield|return|profit|income|benefit|will receive|you get/i);
    expect(src).not.toMatch(/—/);
    for (const c of [...L3_MONEY_CARDS, ...MONEY_CARDS_R1007, ...MONEY_CARDS_TOK1B]) expect(c.agentOfferable, c.id).toBe(false);
  });

  it("copy_lint_catches_grant_promises", async () => {
    const { copyProblems } = await import("../../copy");
    // The two lines review round 1 found (they implied a grant follows membership).
    expect(copyProblems("It lands on chain after membership.")).toContain("grant promise wording");
    expect(copyProblems("Membership grants are held until your identity check is done.")).toContain("grant promise wording");
    for (const c of [...L3_MONEY_CARDS, ...MONEY_CARDS_R1007, ...MONEY_CARDS_TOK1B]) expect([c.title, c.why, c.teach.changes].flatMap(copyProblems), c.id).toEqual([]);
  });

  it("registers_the_four_cards", async () => {
    const { listSetupCards } = await import("../../registry");
    await import("./index");
    expect(listSetupCards().map((c) => c.id)).toEqual(expect.arrayContaining(["verify-identity", "membership", "bond-grant", "activate-validator"]));
  });
});
