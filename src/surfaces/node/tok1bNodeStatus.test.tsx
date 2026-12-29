// UI-RECONCILE-066: Node › Status on the shipped TOK1B book reads the same sources as the setup
// cards and the onboarding list: node_enroll_status (slice l0.memberChain) and the producer
// sample. The r1007 validator words ("Not a validator", ValidatorRegistry.stakeOf) are not shown
// there, so this page never contradicts membership setup or the Wallet.
import { afterEach, describe, expect, it } from "vitest";
import { freshState, type AppState } from "../../shell/state";
import type { Store } from "../../shell/store";
import type { EnrollState, EnrollStatus } from "../../shell/nodeEnroll";
import { memberChainSlice } from "../../wallet/memberChain";
import { nodeGrantNetwork } from "../../wallet/nodeGrant";
import { renderStatus } from "./nodePage.fixture";

const KEY = "0x" + "ab".repeat(32);
const OTHER = "0x" + "cd".repeat(32);
const stub = { go: () => {}, toast: () => {}, startNode: () => {}, stopNode: () => {}, identity: () => ({ wallet: "" }), walletIsLinked: () => true } as unknown as Store;
const at = (patch: Partial<AppState> = {}): AppState => ({ ...freshState("p1"), stage: "done", node: "synced", ...patch });
const enroll = (state: EnrollState, sentence = "Core's sentence."): EnrollStatus => ({
  state,
  sentence,
  step: null,
  holder: null,
  tokenId: "0x01",
  edKey: KEY,
  nodeId: null,
  verifierDeployed: true,
});
// The rendered page is parsed as a document and read through textContent (jsdom), never by
// stripping tags with a regex.
const textOf = (html: string, id: string) =>
  new DOMParser().parseFromString(html, "text/html").querySelector(`[data-testid="${id}"]`)?.textContent ?? null;
const sentenceOf = (html: string) => textOf(html, "node-sentence");
const rowOf = (html: string, id: string) => textOf(html, id);
const GRANT_200 = {
  kind: "read" as const,
  status: {
    available: true,
    reason: null,
    pool: "0x" + "06".repeat(20),
    tokenId: "1",
    memberStatus: 1,
    bondStatus: "active" as const,
    grantedWei: (200n * 10n ** 18n).toString(),
    ownStakeWei: "0",
    unbondAt: 0,
    bondOwner: null,
    bondRequirementWei: (200n * 10n ** 18n).toString(),
    stakeWei: (200n * 10n ** 18n).toString(),
  },
};

afterEach(() => memberChainSlice.set({ grant: null, enroll: null }));

describe("UI-RECONCILE-066: Node › Status on TOK1B", () => {
  it("the shipped book is a NodeGrantPool network (this file renders it unpinned)", () => {
    expect(nodeGrantNetwork()).toBe(true);
  });

  it("Synced, not enrolled: the owner's state, with Core's reason and no validator word", () => {
    memberChainSlice.set({ enroll: { status: enroll("register-node", "Ready to enroll this node."), at: 1 }, grant: { read: GRANT_200, at: 1 } });
    const html = renderStatus(stub, at({ producers: { head: 1_000, window: 100, proposers: [OTHER] }, validatorPubkey: KEY }));
    expect(sentenceOf(html)).toBe("Synced, not enrolled");
    expect(rowOf(html, "validator-word")).toContain("Not enrolled");
    expect(html).toContain("Ready to enroll this node.");
    expect(rowOf(html, "producing-blocks")).toBe("— · not enrolled");
    // No r1007 validator wording anywhere on the page: not the side card, not the page notes.
    expect(html).not.toContain("Not a validator");
    expect(html).not.toContain("not a registered validator");
    expect(html).not.toContain("Validator active");
    expect(html).not.toContain("activate-gate");
    // The stake row agrees with the Wallet: NodeGrantPool.stakeOf, not ValidatorRegistry.stakeOf.
    expect(rowOf(html, "your-stake")).toBe("200 SALT");
    expect(html).toContain("NodeGrantPool.stakeOf");
  });

  it("the side card offers the next enrollment step, the same action as the setup card", () => {
    memberChainSlice.set({ enroll: { status: { ...enroll("bind-keys"), step: "bindKeys" }, at: 1 } });
    expect(renderStatus(stub, at())).toContain('data-testid="enroll-continue"');
    memberChainSlice.set({ enroll: { status: enroll("node-key-missing"), at: 1 } });
    expect(renderStatus(stub, at())).not.toContain('data-testid="enroll-continue"');
  });

  it("keeps enrollment separate from the current production mode", () => {
    memberChainSlice.set({ enroll: { status: enroll("enrolled"), at: 1 } });
    const html = renderStatus(stub, at({ producers: { head: 1_000, window: 100, proposers: [OTHER] }, validatorPubkey: KEY }));
    expect(sentenceOf(html)).toBe("Synced · Production status unavailable");
    expect(rowOf(html, "validator-word")).toContain("Enrolled");
    expect(rowOf(html, "producing-blocks")).toContain("No block seen from this node");
  });

  it("Producing blocks only when enrolled and the key is in the sample", () => {
    memberChainSlice.set({ enroll: { status: enroll("enrolled"), at: 1 } });
    const html = renderStatus(stub, at({ height: 1_000, miningArmed: true, producers: { head: 1_000, window: 100, proposers: [KEY] }, validatorPubkey: KEY }));
    expect(sentenceOf(html)).toBe("Synced, producing blocks");
    expect(rowOf(html, "producing-blocks")).toContain("Block seen from this node");
  });

  it("shows a pause even if the last 100 blocks include an earlier proposal", () => {
    memberChainSlice.set({ enroll: { status: enroll("enrolled", "This node produces and earns."), at: 1 } });
    const s = at({ height: 1000, miningArmed: false, miningHold: "Retry in ten minutes.", producers: { head: 1000, window: 100, proposers: [KEY] } });
    const html = renderStatus(stub, s);
    expect(sentenceOf(html)).toBe("Synced · Production paused");
    expect(rowOf(html, "mining-hold")).toContain("Retry in ten minutes.");
    expect(rowOf(html, "producing-blocks")).toContain("through block 1,000");
    expect(html).not.toMatch(/waiting to produce|produces and earns/i);
    expect(sentenceOf(renderStatus(stub, { ...s, miningHold: null }))).toBe("Synced · Following the network");
  });

  it("shows the live sync gap during startup without treating a cached sample as production", () => {
    memberChainSlice.set({ enroll: { status: enroll("enrolled"), at: 1 } });
    const s = at({ height: 1000, node: "syncing", miningArmed: true, producers: { head: 1000, window: 100, proposers: [KEY] } });
    const html = renderStatus(stub, s, { publicHead: 1055 });
    expect(sentenceOf(html)).toBe("Syncing · 55 blocks behind · Production requested");
    expect(rowOf(html, "production-mode")).toContain("Enabled · catching up");
    expect(sentenceOf(renderStatus(stub, { ...s, node: "off", height: 0 }))).toBe("Off");
    expect(sentenceOf(renderStatus(stub, { ...s, node: "synced" }, { publicHead: 1001 }))).toBe("Synced · Production enabled");
  });

  it("the r1007 'validating' word alone never says producing or enrolled", () => {
    const html = renderStatus(stub, at({ node: "validating", bondedStake: 32_000, producers: null, validatorPubkey: KEY }));
    // Enrollment not read yet: no word, and the stake is unknown, never 0.
    expect(sentenceOf(html)).not.toMatch(/producing|enrolled|validator/i);
    expect(rowOf(html, "validator-word")).toContain("enrollment not read yet");
    expect(rowOf(html, "your-stake")).toBe("— · not read yet");
  });
});
