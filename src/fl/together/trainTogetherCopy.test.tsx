// L8-WP11a copy guard (owner copy rules, binding). Renders every state of the Train together view
// and every state of the train-together card and checks:
//  - no amount, no number next to SALT, no "earn", "reward(s)", "will receive", "you will",
//    "guaranteed", "payout amount", no future-benefit wording, no em dash, no "dogfood";
//  - no state of the round view and no state of the card names SALT at all (the earlier
//    eligibility sentence is removed, lead decision 2026-11-30, owner future-benefit rule).
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { copyProblems, cardCopy } from "../../setup/copy";
import type { AppState } from "../../shell/state";
import { PAYOUT_STATES, ROUND_STATES, TERMS, entry, listed } from "../fixtures/trainTogether";
import { TT } from "./copy";
import { trainTogetherCard } from "./trainTogetherCard";
import { TRAIN_TOGETHER_SLICE_ID, type TrainTogetherState } from "./trainTogetherSlice";
import { TrainTogetherPanel } from "./TrainTogetherView";

const BANNED: readonly [string, RegExp][] = [
  ["em dash", /—/],
  ["dogfood", /dogfood/i],
  ["earn", /\bearn/i],
  ["reward", /\brewards?\b|\brewarded\b/i],
  ["will receive", /will\s+receive/i],
  ["you will", /\byou\s+will\b|\byou'll\b/i],
  ["guaranteed", /guarantee/i],
  ["payout amount", /payout\s+amounts?/i],
  ["future benefit", /\bfuture\b|\bbenefits?\b|early\s+adopters?/i],
  ["amount", /\$\s?\d|\b(?:usd|apy|apr)\b|\d[\d,.]*\s*%/i],
  ["number next to SALT", /\d[\d,.]*\s*SALT|SALT\s*[\d$]/i],
];

const text = (h: string) => h.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&").replace(/\s+/g, " ");
const render = (rounds: TrainTogetherState["rounds"], payouts: TrainTogetherState["payouts"]) => text(renderToStaticMarkup(<TrainTogetherPanel state={{ rounds, payouts }} />));
const count = (hay: string, needle: string) => hay.split(needle).length - 1;

/** Problems in one string: the banned list, and any mention of SALT. */
function problems(s: string): string[] {
  const out = BANNED.filter(([, re]) => re.test(s)).map(([n]) => n);
  if (/\bsalt\b/i.test(s)) out.push("SALT named");
  return out;
}

const VIEW_CASES = Object.entries(ROUND_STATES).flatMap(([r, rounds]) => Object.entries(PAYOUT_STATES).map(([p, payouts]) => [r, p, rounds, payouts] as const));

describe("Train together copy guard", () => {
  it.each(VIEW_CASES)("view rounds=%s payouts=%s follows the copy rules", (r, _p, rounds, payouts) => {
    const t = render(rounds, payouts);
    expect(problems(t)).toEqual([]);
    expect(t).not.toMatch(/salt/i);
    expect(count(t, "may be eligible")).toBe(0);
    expect(count(t, TT.termsLabel)).toBe(r === "openTerms" ? 1 : 0);
  });

  it("the terms link shows once per round whose terms are published, with no SALT sentence", () => {
    const h = renderToStaticMarkup(
      <TrainTogetherPanel
        state={{ rounds: { status: "ready", value: listed([entry({ terms: TERMS }), entry({ roundId: "c", kind: "cooperative" })]) }, payouts: PAYOUT_STATES.dark }}
      />,
    );
    expect(count(text(h), TT.termsLabel)).toBe(1);
    expect(text(h)).not.toMatch(/salt/i);
    const block = h.match(/<[^>]*data-testid="tt-terms"[^>]*>.*?<\/(?:div|p)>/s)?.[0] ?? "";
    expect(block).toContain(`href="${TERMS.url}"`);
  });

  it.each(Object.entries(ROUND_STATES))("card in rounds=%s follows the copy rules and never says SALT", (_n, rounds) => {
    const p = trainTogetherCard.progress({ s: {} as AppState, slices: { [TRAIN_TOGETHER_SLICE_ID]: { rounds, payouts: PAYOUT_STATES.open } }, now: 1 });
    for (const s of [p.detail, p.source]) {
      expect(problems(s)).toEqual([]);
      expect(copyProblems(s)).toEqual([]);
      expect(s).not.toMatch(/salt/i);
    }
  });

  it("card static copy follows both the owner's and the setup copy rules", () => {
    for (const s of cardCopy(trainTogetherCard)) {
      expect(problems(s)).toEqual([]);
      expect(copyProblems(s)).toEqual([]);
    }
  });

  it("no Train together source file carries banned copy or names SALT", () => {
    const dir = __dirname;
    const files = readdirSync(dir).filter((f) => /\.(ts|tsx)$/.test(f) && !/\.test\.tsx?$/.test(f));
    expect(files.length).toBeGreaterThan(0);
    for (const f of files) {
      const src = readFileSync(join(dir, f), "utf8");
      expect([f, problems(src)]).toEqual([f, []]);
      expect([f, /\bsalt\b/i.test(src)]).toEqual([f, false]);
    }
  });
});
