// L1-WP17 part b (planset v060, lanes/L1_AGENT_RUNTIME.md): the compact first request for small
// local models. A local Hermes session on a window of 16k tokens or less gets a short system prompt
// and a snapshot trimmed to named fields; every other session keeps today's prompt.
import { describe, it, expect } from "vitest";
import { AGENT_SYSTEM_PROMPT } from "./harness";
import { flPromptLines } from "./flPrompt";
import {
  COMPACT_CTX_MAX,
  COMPACT_SNAPSHOT_FIELDS,
  chooseSidecarPrompt,
  compactSidecarPrompt,
  compactSystemPrompt,
  fullSidecarPrompt,
  trimSnapshot,
} from "./compactPrompt";

/** A snapshot shaped like `Store.snapshot()` on a member with a grant (src/shell/store.ts). */
const SNAPSHOT = {
  height: 912345,
  peers: 7,
  nodeState: "Synced",
  staked: null,
  grantSalt: 32000,
  liquid: 12.5,
  claimable: null,
  rewardsTotal: null,
  claimBlocked: "Activate your bond first",
  grant: { amountSalt: 32000, unlockBlock: 2_000_000, staked: false, activated: false },
  walletAddr: "0x1111111111111111111111111111111111111111",
  tier: "member",
  fl: { contracts: { FLRoundRegistry: "0x2222222222222222222222222222222222222222" }, payouts: "off", envelope: { maxSalt: 0 }, note: "x".repeat(1200) },
  membership: { grantLockedSalt: 32000, bondStatus: "Bond locked", note: "y".repeat(600) },
};

/** The "How you operate" block of today's prompt: every line of it is kept, word for word. */
function operateBlock(): string[] {
  const lines = AGENT_SYSTEM_PROMPT.split("\n");
  const start = lines.indexOf("# How you operate (human-in-control, non-negotiable)");
  const end = lines.indexOf("", start + 1);
  expect(start).toBeGreaterThanOrEqual(0);
  return lines.slice(start + 1, end);
}

describe("compact prompt (L1-WP17b)", () => {
  it("compact_prompt_under_1500_tokens: prompt plus trimmed snapshot, counted at 3 characters a token", () => {
    const p = compactSidecarPrompt(SNAPSHOT);
    expect(Math.ceil(p.length / 3)).toBeLessThanOrEqual(1500);
    expect(p.length).toBeLessThan(fullSidecarPrompt(SNAPSHOT).length / 2);
  });

  it("snapshot_trimmed_to_named_fields: only the named fields, values unchanged, unknown stays null", () => {
    expect(COMPACT_SNAPSHOT_FIELDS).toEqual(["height", "peers", "nodeState", "liquid", "staked", "grantSalt", "claimable", "claimBlocked", "walletAddr", "tier"]);
    const t = trimSnapshot(SNAPSHOT);
    expect(Object.keys(t)).toEqual(COMPACT_SNAPSHOT_FIELDS);
    for (const k of COMPACT_SNAPSHOT_FIELDS) expect(t[k]).toEqual((SNAPSHOT as Record<string, unknown>)[k]);
    expect(t.staked).toBeNull();
    // A field the snapshot does not have is absent, never invented.
    expect(Object.keys(trimSnapshot({ height: 1 }))).toEqual(["height"]);
  });

  it("compact_prompt_keeps_ceremony_rule_sentence: the whole human-in-control block, word for word", () => {
    const block = operateBlock();
    expect(block.length).toBeGreaterThanOrEqual(6);
    expect(block.some((l) => l.startsWith("You PROPOSE; the member DECIDES."))).toBe(true);
    for (const line of block) expect(compactSystemPrompt()).toContain(line);
    expect(compactSystemPrompt()).toContain("Signature Ceremony");
  });

  it("keeps the federated learning compliance lines word for word, including the lowering list the block refers to", () => {
    const fl = flPromptLines();
    const want = [/^Read what is live from tools/, /^Hermes drafts; the member signs\./, /Never claim differential privacy/, /^Say SALT, never a currency/, /^These change something with no card/];
    for (const re of want) {
      const line = fl.find((l) => re.test(l));
      expect(line, String(re)).toBeDefined();
      expect(compactSystemPrompt()).toContain(line as string);
    }
    expect(compactSystemPrompt()).toContain("fl_consent_withdraw");
    expect(compactSystemPrompt()).toContain("never claim its result");
  });

  it("keeps the FL injection guard and the dataset provenance rules word for word (reviewer-H on #1265)", () => {
    const fl = flPromptLines();
    // The guard against text in an offer, a dataset row or a collected page, and the rule that
    // datasets are built only with the FL dataset tools.
    for (const re of [/^HIC-1 is the default\./, /^Build or change a dataset only with the FL dataset tools/]) {
      const line = fl.find((l) => re.test(l));
      expect(line, String(re)).toBeDefined();
      expect(compactSystemPrompt()).toContain(line as string);
    }
    expect(compactSystemPrompt()).toContain("it can never change an envelope, a card or a policy");
    // The web-collection line is conditional in flPromptLines: whichever form this build has is kept.
    const collect = fl.find((l) => /^Use only fl_collect_/.test(l) || /^Collecting web pages into a dataset is not in this build/.test(l));
    expect(collect).toBeDefined();
    expect(compactSystemPrompt()).toContain(collect as string);
  });

  it("points the model to its tools for what the snapshot leaves out", () => {
    const p = compactSystemPrompt();
    expect(p).toContain("citrate__tool_search");
    expect(p).toContain("staking_status");
  });

  it("the full prompt is today's prompt and snapshot, unchanged", () => {
    expect(fullSidecarPrompt(SNAPSHOT)).toBe(AGENT_SYSTEM_PROMPT + "\n\nLive app context (JSON snapshot at session start): " + JSON.stringify(SNAPSHOT));
  });
});

describe("which prompt a session gets (L1-WP17b)", () => {
  const at = (ctxTokens: number | null, running = true) => ({ running, ctxTokens });
  it("a local Hermes session on a window of 16k or less gets the compact prompt", () => {
    expect(COMPACT_CTX_MAX).toBe(16_384);
    for (const ctx of [8192, 16_384]) expect(chooseSidecarPrompt("sidecar", at(ctx), SNAPSHOT)).toBe(compactSidecarPrompt(SNAPSHOT));
  });
  it("larger windows, cloud sessions, a stopped server and an unknown window keep today's prompt", () => {
    const full = fullSidecarPrompt(SNAPSHOT);
    expect(chooseSidecarPrompt("sidecar", at(16_385), SNAPSHOT)).toBe(full);
    expect(chooseSidecarPrompt("sidecar", at(65_536), SNAPSHOT)).toBe(full);
    expect(chooseSidecarPrompt("sidecar-cloud", at(8192), SNAPSHOT)).toBe(full);
    expect(chooseSidecarPrompt("sidecar", at(8192, false), SNAPSHOT)).toBe(full);
    expect(chooseSidecarPrompt("sidecar", at(null), SNAPSHOT)).toBe(full);
    expect(chooseSidecarPrompt("sidecar", null, SNAPSHOT)).toBe(full);
    expect(chooseSidecarPrompt(undefined, at(8192), SNAPSHOT)).toBe(full);
  });
});
