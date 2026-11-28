// =====================================================================
// citrate-core: the setup card registry (L3-WP04, lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md 3.1)
//
// Each lane registers its own setup cards here (registerSetupCard); the pill, the modal and the
// rail read them back (listSetupCards). The registry refuses, registering nothing:
//   - an id that is not kebab-case or is already registered;
//   - an unknown setup or owner lane, empty copy, a non-finite order, a bad action;
//   - copy that breaks the copy rules (copy.ts);
//   - a `requires` entry that names the card itself or closes a cycle.
// Cards come back in an order where every registered prerequisite comes before the card that
// needs it; among cards free to go next, the lower `order` (then the id) goes first. A
// prerequisite that is not registered in this build does not affect the order (progress.ts reads
// such a card as blocked).
// =====================================================================
import { cardCopy, copyProblems } from "./copy";
import type { SetupCardDef, SetupId } from "./types";

export interface SetupRegistry {
  register(def: SetupCardDef): void;
  list(setup?: SetupId): SetupCardDef[];
  get(id: string): SetupCardDef | undefined;
}

export const CARD_ID_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
const SETUPS: readonly SetupId[] = ["first-run", "build", "network", "train"];
const LANES = ["L1", "L2", "L3", "L4", "L5", "L6", "L7", "L8"];

const filled = (v: unknown): boolean => typeof v === "string" && v.trim().length > 0;

function validate(def: SetupCardDef, cards: ReadonlyMap<string, SetupCardDef>): void {
  const id = def?.id;
  const fail = (why: string): never => {
    throw new Error(`setup card "${String(id)}": ${why}`);
  };
  if (typeof id !== "string" || !CARD_ID_RE.test(id)) fail("id must be kebab-case (a-z, 0-9, single dashes)");
  if (cards.has(id)) fail("is already registered");
  if (!SETUPS.includes(def.setup)) fail(`setup must be one of ${SETUPS.join(", ")}`);
  if (!LANES.includes(def.ownerLane)) fail("owner lane must be L1 to L8");
  if (!filled(def.eyebrow) || !filled(def.title) || !filled(def.why) || !filled(def.teach?.changes)) {
    fail("eyebrow, title, why and teach.changes are required");
  }
  if (def.teach.learnMore && (!filled(def.teach.learnMore.label) || !filled(def.teach.learnMore.route))) fail("learn more needs a label and a route");
  if (typeof def.order !== "number" || !Number.isFinite(def.order)) fail("order must be a finite number");
  if (typeof def.progress !== "function") fail("progress must be a function");
  if (typeof def.agentOfferable !== "boolean") fail("agentOfferable must be true or false");
  const a = def.action;
  const actionOk =
    a != null &&
    filled(a.label) &&
    ((a.kind === "route" && filled(a.route)) || (a.kind === "run" && typeof a.run === "function") || (a.kind === "modal" && a.body != null));
  if (!actionOk) fail("action must be a route, run or modal action with a label");
  const problems = cardCopy(def).flatMap(copyProblems);
  if (problems.length > 0) fail(`copy breaks the copy rules (${[...new Set(problems)].join(", ")})`);
  const requires = def.requires ?? [];
  if (!Array.isArray(requires)) fail("requires must be a list of card ids");
  for (const r of requires) {
    if (typeof r !== "string" || !CARD_ID_RE.test(r)) fail(`requires entry "${String(r)}" is not a card id`);
    if (r === id) fail("requires itself");
  }
  // A cycle through registered cards: walk prerequisites from each of the new card's.
  const seen = new Set<string>();
  const stack = [...requires];
  while (stack.length > 0) {
    const next = stack.pop() as string;
    if (next === id) fail("requires closes a cycle");
    if (seen.has(next)) continue;
    seen.add(next);
    stack.push(...(cards.get(next)?.requires ?? []));
  }
}

const byOrder = (a: SetupCardDef, b: SetupCardDef) => a.order - b.order || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

/** Prerequisites first (registered ones only), then `order`, then id. */
function ordered(cards: SetupCardDef[]): SetupCardDef[] {
  const ids = new Set(cards.map((c) => c.id));
  // Distinct registered prerequisites: a repeated entry is waited on once.
  const waiting = new Map(cards.map((c) => [c.id, new Set((c.requires ?? []).filter((r) => ids.has(r))).size]));
  const out: SetupCardDef[] = [];
  let ready = cards.filter((c) => waiting.get(c.id) === 0);
  while (ready.length > 0) {
    ready.sort(byOrder);
    const next = ready.shift() as SetupCardDef;
    out.push(next);
    for (const c of cards) {
      if (!(c.requires ?? []).includes(next.id)) continue;
      const left = (waiting.get(c.id) ?? 0) - 1;
      waiting.set(c.id, left);
      if (left === 0) ready.push(c);
    }
  }
  return out;
}

export function createSetupRegistry(): SetupRegistry {
  const cards = new Map<string, SetupCardDef>();
  return {
    register(def) {
      validate(def, cards);
      cards.set(def.id, def);
    },
    list(setup) {
      return ordered([...cards.values()].filter((c) => setup === undefined || c.setup === setup));
    },
    get(id) {
      return cards.get(id);
    },
  };
}

/** The app's one registry: every lane's cards. */
export const setupRegistry: SetupRegistry = createSetupRegistry();

/** Register a card. Throws (registering nothing) on a duplicate id or a malformed card. */
export function registerSetupCard(def: SetupCardDef): void {
  setupRegistry.register(def);
}

/** Every registered card (or one setup's), prerequisites first. A new array each call. */
export function listSetupCards(setup?: SetupId): SetupCardDef[] {
  return setupRegistry.list(setup);
}

/** The cards a member sees: high-control-only cards are hidden while high control is off. */
export function visibleSetupCards(cards: SetupCardDef[], opts: { highControl: boolean }): SetupCardDef[] {
  // Fail closed: any truthy highControlOnly hides the card.
  return cards.filter((c) => opts.highControl || !c.highControlOnly);
}
