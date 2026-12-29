// =====================================================================
// citrate-core: the autonomy modes (0.6.3 AI-5; AUTONOMY-REVIEW 3.1, 3.3, 3.6, 3.10).
//
// Three modes a member can see and switch, each a named mapping onto what core already enforces:
//   Ask each time          the default level HIC-1, no default envelope
//   Auto for safe actions  the default level HIC-2 and a default envelope core composes from the
//                          member's write grants (reads, edits, sandboxed commands, local git)
//   Approve the plan       the default level HIC-2 and a default envelope core compiles from a plan
//                          the member wrote; anything outside the plan asks
// Core decides every change (prepare, then confirm inside 120 s); this file only reads core's
// answers and calls its commands. Full autonomy (AI-7) is not here.
//
// Data sources (Rule 7): the default level from `hic_default_get` over
// `<app data>/agent/hic-levels.json`; the live envelopes from `hic_envelope_list` over the sealed
// `<app data>/agent/hic-envelopes.json`; the mode terms from `hic_mode_safe_prepare` (the member's
// write grants) and `hic_mode_plan_prepare` (the member's written plan and grants); the plan record
// and grant from `hic_mode_plan_confirm`.
// =====================================================================
import { bridge } from "../../bridge";
import type { HicDefaultView, HicEnvelopeConfirmation, HicEnvelopeView, HicLevelConfirmation, SettableHicLevel } from "../hic";

export type AutonomyMode = "ask" | "safe" | "plan";

/** The envelope classes of "Auto for safe actions" (core's `SAFE_CLASSES`). */
export const SAFE_CLASSES: readonly string[] = ["FsRead", "FsWrite", "ShellExec", "GitLocal"];
/** Hours a member may pick for "Auto for safe actions"; the envelope ceiling is 24. */
export const SAFE_HOURS: readonly number[] = [1, 2, 4, 8, 24];
export const DEFAULT_SAFE_HOURS = 8;

/** `hic_mode_safe_prepare`. */
export interface HicSafePrepared {
  folders: string[];
  hours: number;
  confirmation: HicEnvelopeConfirmation;
}

/** `hic_session_allow_prepare` (0.6.4): "Allow for this session" on an ACP card, prepared by core
 *  from the card itself. `level` is HIC-2 for the session when it ran below it. */
export interface HicSessionAllowPrepared {
  sessionId: string;
  folders: string[];
  hours: number;
  confirmation: HicEnvelopeConfirmation;
  level: HicLevelConfirmation | null;
}

/** A written plan as core read it (`CompiledPlan`). */
export interface CompiledPlanView {
  goal: string;
  steps: string[];
  folders: string[];
  actions: string[];
  stillAsks: string[];
  hours: number;
  planSha256: string;
}

/** `hic_mode_plan_prepare`. */
export interface HicPlanPrepared {
  plan: CompiledPlanView;
  confirmation: HicEnvelopeConfirmation;
}

export const MODE_COPY: Readonly<Record<AutonomyMode, { name: string; what: string }>> = {
  ask: { name: "Ask each time", what: "Your agent asks you before each action that changes something." },
  safe: {
    name: "Auto for safe actions",
    what: "Your agent edits and runs ordinary commands in your granted folders without asking. Pushing, sending data out, installing, sudo and anything outside those folders still ask.",
  },
  plan: {
    name: "Approve the plan",
    what: "You approve a written plan once. Your agent does the steps inside it without asking. Anything else asks you.",
  },
};

/** What this build enforces today, said plainly on the panel (claims honesty). */
export const MODES_TODAY =
  "Today Auto for safe actions covers Hermes, and Codex or goose sessions started in your granted folders: edits, local git and ordinary commands run without asking. Core reads each command first; pushing, sending data out, installing, sudo, screen control, and deletes or writes outside your folders still ask. After your agent reads a web page or a connected app, commands ask again, and Approve the plan keeps to the steps you approved. On a card, Allow for this session does the same for that one session in its own folder. Signing, money, keys, publishing and changes to its own permissions always ask you.";

/** Mode 3 card (spec 3.6), held to what the envelope can enforce: folders and time, not sites. */
export const PLAN_CARD_TITLE = "Approve this plan?";
export const planCardBody = (hours: number): string =>
  `Your agent will do only the steps below, in the folders listed, until ${hours === 1 ? "1 hour passes" : `${hours} hours pass`} or you switch back. Anything else asks you.`;

export const PLAN_TEMPLATE = `Goal:
Folders:
Actions: edit files, run commands, local git
Hours: 3
Steps:
1. `;

export const PLAN_FORMAT_HINT =
  "Actions that run without asking: read files, edit files, delete files, run commands, local git. You may also list push, install packages, use the internet, connected apps, send messages or spend; those still ask.";

/** The default envelope in force now: the newest live one with no session. */
export function defaultEnvelope(envelopes: readonly HicEnvelopeView[], now: number): HicEnvelopeView | null {
  const live = envelopes.filter((e) => e.sessionId === null && e.expiresAtMs > now);
  if (live.length === 0) return null;
  return live.reduce((a, b) => (b.grantedAtMs > a.grantedAtMs ? b : a));
}

const sameSet = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every((x) => b.includes(x));

/** The mode core enforces for a new session: HIC-2 with a live default envelope is a mode; anything
 *  else asks each time. An envelope with exactly the safe classes reads as "Auto for safe actions";
 *  any other is a plan's. */
export function modeOf(def: HicDefaultView | null, envelopes: readonly HicEnvelopeView[], now: number): { mode: AutonomyMode; envelope: HicEnvelopeView | null } {
  const env = defaultEnvelope(envelopes, now);
  if (!def || def.level !== "2" || !env) return { mode: "ask", envelope: null };
  return { mode: sameSet(env.actionClasses, SAFE_CLASSES) ? "safe" : "plan", envelope: env };
}

/** "ends at 18:40 (2 h 5 m left)" for a live envelope. */
export function endsText(expiresAtMs: number, now: number): string {
  const left = Math.max(0, expiresAtMs - now);
  const h = Math.floor(left / 3_600_000);
  const m = Math.ceil((left % 3_600_000) / 60_000);
  const at = new Date(expiresAtMs).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const span = h > 0 ? `${h} h ${m} m left` : `${m} m left`;
  return `ends at ${at} (${span})`;
}

export interface ModesIo {
  defaultGet(): Promise<HicDefaultView>;
  defaultSetPrepare(level: SettableHicLevel): Promise<HicLevelConfirmation>;
  defaultSetConfirm(id: string): Promise<HicDefaultView>;
  envelopeList(): Promise<HicEnvelopeView[]>;
  envelopeGrantConfirm(id: string): Promise<HicEnvelopeView>;
  envelopeRevoke(envelopeId: string): Promise<HicEnvelopeView[]>;
  safePrepare(hours: number): Promise<HicSafePrepared>;
  planPrepare(plan: string): Promise<HicPlanPrepared>;
  planConfirm(id: string): Promise<HicEnvelopeView>;
  now(): number;
}

export const desktopModesIo: ModesIo = {
  defaultGet: () => bridge.hic.defaultGet(),
  defaultSetPrepare: (level) => bridge.hic.defaultSetPrepare(level),
  defaultSetConfirm: (id) => bridge.hic.defaultSetConfirm(id),
  envelopeList: () => bridge.hic.envelopeList(),
  envelopeGrantConfirm: (id) => bridge.hic.envelopeGrantConfirm(id),
  envelopeRevoke: (id) => bridge.hic.envelopeRevoke(id),
  safePrepare: (hours) => bridge.hic.modeSafePrepare(hours),
  planPrepare: (plan) => bridge.hic.modePlanPrepare(plan),
  planConfirm: (id) => bridge.hic.modePlanConfirm(id),
  now: () => Date.now(),
};

/** A prepared switch: the envelope confirmation, and the level's when the default is not HIC-2. */
export type PreparedSwitch =
  | { kind: "safe"; safe: HicSafePrepared; level: HicLevelConfirmation | null }
  | { kind: "plan"; plan: HicPlanPrepared; level: HicLevelConfirmation | null };

const checkConfirmation = (c: unknown): HicEnvelopeConfirmation => {
  const o = c as HicEnvelopeConfirmation | null;
  if (!o || typeof o.id !== "string" || !Array.isArray(o.consequences) || !o.consequences.every((x) => typeof x === "string")) {
    throw new Error("its reply could not be read");
  }
  return o;
};

async function levelFor(io: ModesIo, current: HicDefaultView | null): Promise<HicLevelConfirmation | null> {
  if (current?.level === "2") return null;
  const c = await io.defaultSetPrepare("2");
  if (!c || typeof c.id !== "string" || !Array.isArray(c.consequences)) throw new Error("its reply could not be read");
  return c;
}

/** Step 1 of "Auto for safe actions": core composes the terms; nothing changes yet. */
export async function prepareSafe(io: ModesIo, hours: number, current: HicDefaultView | null): Promise<PreparedSwitch> {
  const safe = await io.safePrepare(hours);
  checkConfirmation(safe?.confirmation);
  return { kind: "safe", safe, level: await levelFor(io, current) };
}

/** Step 1 of "Approve the plan": core reads the plan; nothing changes yet. */
export async function preparePlan(io: ModesIo, text: string, current: HicDefaultView | null): Promise<PreparedSwitch> {
  const plan = await io.planPrepare(text);
  checkConfirmation(plan?.confirmation);
  if (!plan.plan || !Array.isArray(plan.plan.steps)) throw new Error("its reply could not be read");
  return { kind: "plan", plan, level: await levelFor(io, current) };
}

/** Step 2: the envelope first (a plan is recorded, then granted), then the default level. When the
 *  envelope is refused, the level is left as it was. */
export async function confirmSwitch(io: ModesIo, p: PreparedSwitch): Promise<HicEnvelopeView> {
  const env = p.kind === "safe" ? await io.envelopeGrantConfirm(p.safe.confirmation.id) : await io.planConfirm(p.plan.confirmation.id);
  if (p.level) await io.defaultSetConfirm(p.level.id);
  return env;
}

/** "Ask each time": every live default envelope is revoked at once, then the default level goes
 *  back to HIC-1 (a member who chose HIC-0 keeps it). Envelopes of single sessions are left. */
export async function switchToAsk(io: ModesIo): Promise<void> {
  const now = io.now();
  const envs = await io.envelopeList();
  for (const e of envs.filter((x) => x.sessionId === null && x.expiresAtMs > now)) {
    await io.envelopeRevoke(e.id);
  }
  const def = await io.defaultGet();
  if (def.level === "2" || def.level === "3") {
    const c = await io.defaultSetPrepare("1");
    await io.defaultSetConfirm(c.id);
  }
}
