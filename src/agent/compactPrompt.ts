// =====================================================================
// L1-WP17 part b (planset v060, lanes/L1_AGENT_RUNTIME.md WP17): the compact first request for
// small local models.
//
// Today a Hermes session carries AGENT_SYSTEM_PROMPT (about 6.7 KB) and the whole app snapshot, on
// top of the tool schemas, which is most of an 8k window before the member says a word. A LOCAL
// Hermes session whose server runs with a window of COMPACT_CTX_MAX tokens or less gets instead:
// the identity line, the whole human-in-control block of AGENT_SYSTEM_PROMPT word for word (taken
// from it, so the two never drift), a short pointer to its tools, and the snapshot trimmed to the
// named fields below. Everything else (cloud sessions, larger windows, a stopped server, an
// unknown window) keeps today's prompt unchanged. Rollback: COMPACT_CTX_MAX = 0.
//
// Data source (Rule 7): the window is core's serving plan (`hermes_serving_window`, the value
// `hermes_session_open` sends as `contextTokens`); the snapshot is `Store.snapshot()`.
// =====================================================================
import { AGENT_SYSTEM_PROMPT } from "./harness";
import { flPromptLines } from "./flPrompt";
import type { ServingWindow } from "../bridge/lanes/l1";

/** Local windows of at most this many tokens get the compact prompt (the T0 plan and below). */
export const COMPACT_CTX_MAX = 16_384;

/** The snapshot fields a compact session keeps; everything else is read through tools. */
export const COMPACT_SNAPSHOT_FIELDS = ["height", "peers", "nodeState", "liquid", "staked", "grantSalt", "claimable", "claimBlocked", "walletAddr", "tier"];

const SNAPSHOT_LEAD = "\n\nLive app context (JSON snapshot at session start): ";
const OPERATE_HEADING = "# How you operate (human-in-control, non-negotiable)";

/** Today's session prompt: the full system prompt and the whole snapshot (unchanged). */
export function fullSidecarPrompt(snapshot: unknown): string {
  return AGENT_SYSTEM_PROMPT + SNAPSHOT_LEAD + JSON.stringify(snapshot);
}

/** The snapshot with only the named fields, in that order, values as they are. */
export function trimSnapshot(snapshot: object): Record<string, unknown> {
  const src = snapshot as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  for (const k of COMPACT_SNAPSHOT_FIELDS) if (Object.prototype.hasOwnProperty.call(src, k)) out[k] = src[k];
  return out;
}

/** The lines of AGENT_SYSTEM_PROMPT from its first line through the human-in-control block. */
function keptLines(): string[] {
  const lines = AGENT_SYSTEM_PROMPT.split("\n");
  const start = lines.indexOf(OPERATE_HEADING);
  const end = start < 0 ? -1 : lines.indexOf("", start + 1);
  // The block is part of the shipped prompt; if it ever moved, keep the whole prompt rather than
  // drop a rule (compact_prompt_keeps_ceremony_rule_sentence pins it).
  if (start < 0 || end < 0) return lines;
  return [lines[0], "", ...lines.slice(start, end)];
}

/** The compliance lines of the federated learning section, word for word (taken from it): what is
 *  live and what to say when it is not, who signs, no privacy claims, SALT wording, and the writes
 *  that only lower exposure (the human-in-control block refers to that list). */
const FL_KEPT = [
  /^Read what is live from tools/,
  /^Hermes drafts; the member signs\./,
  /Never claim differential privacy/,
  // The guard against injected text in offers, dataset rows and collected pages (reviewer-H, #1265).
  /^HIC-1 is the default\./,
  // Dataset provenance: only the FL dataset tools build a dataset; the web-collection rule or its
  // not-in-this-build form, whichever flPromptLines has for this build.
  /^Build or change a dataset only with the FL dataset tools/,
  /^Use only fl_collect_/,
  /^Collecting web pages into a dataset is not in this build/,
  /^Say SALT, never a currency/,
  /^These change something with no card/,
];

function flKeptLines(): string[] {
  const kept = flPromptLines().filter((l) => FL_KEPT.some((re) => re.test(l)));
  return kept.length ? ["", "# Federated learning", ...kept] : [];
}

const TOOLS_SECTION = [
  "",
  "# Your tools",
  "Few tool schemas are offered at a time; citrate__tool_search, if offered, finds the others. Read live values (node_status, staking_status) through tools, not the short snapshot below.",
  "A declined command or action did not run: never claim its result. If a tool is not offered, or a service is not connected, say so.",
  "Speak plainly and briefly.",
].join("\n");

/** The compact system prompt (without the snapshot). */
export function compactSystemPrompt(): string {
  return [...keptLines(), ...flKeptLines()].join("\n") + "\n" + TOOLS_SECTION;
}

/** The compact session prompt: the compact system prompt and the trimmed snapshot. */
export function compactSidecarPrompt(snapshot: object): string {
  return compactSystemPrompt() + SNAPSHOT_LEAD + JSON.stringify(trimSnapshot(snapshot));
}

/** The session prompt for a provider kind and the last serving window core reported. */
export function chooseSidecarPrompt(providerKind: string | undefined, window: ServingWindow | null, snapshot: object): string {
  const small = providerKind === "sidecar" && !!window?.running && window.ctxTokens !== null && window.ctxTokens <= COMPACT_CTX_MAX;
  return small ? compactSidecarPrompt(snapshot) : fullSidecarPrompt(snapshot);
}
