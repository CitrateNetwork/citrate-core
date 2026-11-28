// L3-WP04: copy rules for setup cards (owner copy rules; extends scripts/cx-copy-lint.sh to
// src/setup/**). A card's copy may not use an em dash, and may not talk about tokens, rewards or
// future member benefits. The registry refuses such a card, and the source under src/setup is
// scanned so a string outside a card is held to the same rules.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { cardCopy, copyProblems } from "./copy";
import { createSetupRegistry, listSetupCards } from "./registry";
import { card } from "./testCards";

const SETUP_DIR = join(process.cwd(), "src", "setup");

function sourceFiles(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...sourceFiles(p));
    else if (/\.(ts|tsx)$/.test(name) && !/\.test\.tsx?$/.test(name)) out.push(p);
  }
  return out;
}

describe("setup card copy", () => {
  it("no_em_dash_in_card_copy", () => {
    expect(copyProblems("Your node is synced \u2014 nice.")).toEqual(["em dash"]);
    expect(copyProblems("Your node is synced, nice.")).toEqual([]);
    expect(() => createSetupRegistry().register(card("node-synced", { why: "You get a node \u2014 fast." }))).toThrow(/em dash/);
    expect(() => createSetupRegistry().register(card("node-synced", { teach: { changes: "Starts a service.", learnMore: { label: "More \u2014 here", route: "node/status" } } }))).toThrow(/em dash/);
    for (const def of listSetupCards()) expect(cardCopy(def).flatMap(copyProblems), def.id).toEqual([]);
    for (const f of sourceFiles(SETUP_DIR)) expect(readFileSync(f, "utf8").includes("\u2014"), f).toBe(false);
  });

  it("no_token_reward_or_future_benefit_words", () => {
    const bad = [
      "Earn SALT by running a node.",
      "Claim your tokens.",
      "Get rewards for training.",
      "Members will receive future benefits.",
      "Early adopters get more.",
      "Guaranteed income every month.",
      "An airdrop for early members.",
      "Staking yield of 5%.",
      "Earnings land daily.",
      "Get paid to pin files.",
      "Message anyone on Citrate.",
    ];
    for (const text of bad) expect(copyProblems(text), text).not.toEqual([]);
    const ok = ["Connect GitHub so your agent can open pull requests.", "Your node checks blocks from other computers.", "This starts a service on your computer."];
    for (const text of ok) expect(copyProblems(text), text).toEqual([]);
    expect(() => createSetupRegistry().register(card("train-together", { title: "Earn rewards" }))).toThrow(/copy/);
    expect(() => createSetupRegistry().register(card("train-together", { action: { kind: "route", label: "Claim tokens", route: "groups/train" } }))).toThrow(/copy/);
    for (const def of listSetupCards()) expect(cardCopy(def).flatMap(copyProblems), def.id).toEqual([]);
    // The rule file itself lists the words; every other source file under src/setup is held to them.
    for (const f of sourceFiles(SETUP_DIR).filter((p) => !p.endsWith(join("setup", "copy.ts")))) {
      expect(copyProblems(readFileSync(f, "utf8")).filter((p) => p !== "em dash"), f).toEqual([]);
    }
  });
});
