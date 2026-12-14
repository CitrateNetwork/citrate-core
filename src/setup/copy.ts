// =====================================================================
// citrate-core: copy rules for setup cards (L3-WP04)
//
// The owner's copy rules, applied to every card at registration (registry.ts) and to the source
// under src/setup (copy.test.ts). Stricter than scripts/cx-copy-lint.sh, whose phrasings are
// included: setup copy names what a step does on the member's computer or account, never money
// the member might get, and never a benefit promised for later.
// =====================================================================
import type { SetupCardDef } from "./types";

const RULES: readonly [name: string, re: RegExp][] = [
  ["em dash", /\u2014/],
  ["token wording", /\b(?:salt|tokens?|airdrops?)\b/i],
  ["reward wording", /\b(?:rewards?|rewarded|earn(?:s|ed|ing|ings)?|yields?|profits?|dividends?|income|payouts?|get +paid)\b/i],
  ["future benefit wording", /\b(?:future +(?:member +)?benefits?|early +(?:adopters?|members? +get)|guaranteed)\b/i],
  // L3-WP06 review (owner rule): nothing may say a grant follows membership or is owed to the member.
  ["grant promise wording", /\b(?:after +(?:your +)?membership|grants? +(?:are|is) +(?:held|owed|coming)|you +will +(?:get|receive))\b/i],
  ["unproven reach", /\bmessage +anyone +on +citrate\b/i],
  ["storage payment wording", /\bpay +to +store\b/i],
];

/** The names of the rules `text` breaks (empty when it follows them all). */
export function copyProblems(text: string): string[] {
  return RULES.filter(([, re]) => re.test(text)).map(([name]) => name);
}

/** Every member-facing string on a card. */
export function cardCopy(def: SetupCardDef): string[] {
  const out = [def.eyebrow, def.title, def.why, def.teach?.changes, def.teach?.learnMore?.label, def.action?.label];
  return out.filter((s): s is string => typeof s === "string");
}
