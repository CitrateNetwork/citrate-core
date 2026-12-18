// =====================================================================
// citrate-core: Full autonomy (0.6.3 AI-7; AUTONOMY-REVIEW 3.4 to 3.6; owner D1, D3, D6, D12).
//
// The member lets chosen agents act without asking for a while, like a bypass-permissions mode:
// a typed confirmation, a second confirm screen, a banner on every place while it is on, and a Stop
// one click away. Core decides everything: it accepts only agents with a signed profile and stays
// inside each one, records before anything runs, and ends it when the time runs out or a profile is
// revoked. This file only reads core's answers and calls its commands; no agent tool reaches them.
//
// Data sources (Rule 7): `full_autonomy_status` (core's in-memory activation, checked against the
// sealed `<app data>/agent/runtime-profiles.json`), `full_autonomy_prepare` / `_confirm` /
// `_discard` / `_stop`, and `runtime_profile_get` for which agents have a signed profile.
// =====================================================================
import { bridge } from "../../bridge";
import type { RuntimeProfileView } from "../hicRuntimeProfile";

/** What the member types to show they read the warning (core's TYPED_PHRASE). */
export const TYPED_PHRASE = "turn on full autonomy";
/** Hours a member may pick (owner D3: default 2, at most 8). */
export const FULL_HOURS: readonly number[] = [1, 2, 4, 8];
export const DEFAULT_FULL_HOURS = 2;
/** The agents Full autonomy can be turned on for in this build. */
export const FULL_RUNTIMES: readonly { id: string; name: string }[] = [
  { id: "hermes", name: "Hermes" },
  { id: "codex", name: "Codex" },
  { id: "goose", name: "goose" },
];

export interface BoundProfile {
  runtimeId: string;
  version: number;
  termsHash: string;
}

/** `full_autonomy_prepare`'s request. */
export interface FullAutonomyRequest {
  runtimes: string[];
  hours: number;
  messages: boolean;
  typed: string;
}

/** `full_autonomy_prepare`. */
export interface FullAutonomyConfirmation {
  id: string;
  runtimes: BoundProfile[];
  hours: number;
  messages: boolean;
  confirmByMs: number;
  consequences: string[];
  alwaysAsks: string[];
}

/** `full_autonomy_status` / `_confirm`. */
export interface FullAutonomyView {
  on: boolean;
  runtimes: BoundProfile[];
  messages: boolean;
  startedAtMs: number | null;
  endsAtMs: number | null;
  ended: string[];
}

/** `full_autonomy_stop`. */
export interface FullAutonomyStopped {
  view: FullAutonomyView;
  recordError: string | null;
}

export const OFF: FullAutonomyView = { on: false, runtimes: [], messages: false, startedAtMs: null, endsAtMs: null, ended: [] };

/** Spec 3.6 copy, held to what this build enforces. */
export const WARN_TITLE = "Let your agent work without asking?";
export const WARN_BODY: readonly string[] = [
  "Full autonomy lets the agents you pick edit and delete files, run commands and use the internet in the folders their signed profile names, all without asking you first.",
  "It can make mistakes, and content it reads on the web or in files can try to trick it. Its changes are not undone automatically: Git or your backups are your safety net. Things it sends or uploads cannot be taken back.",
  "It still cannot spend your SALT, sign anything, touch your keys, change its own permissions, or push code and open pull requests. Those always ask you, and the agent waits for you.",
];
/** Core refuses "send messages as me" in this build (full_autonomy.rs `MESSAGES_UNAVAILABLE`). */
export const MESSAGES_UNAVAILABLE =
  "Sending messages as you always asks in this build: Core cannot yet tell a message from a pull request in a connector call";
/** Text for the banner when core cannot be read: it fails visible. */
export const STATUS_UNKNOWN = "Full autonomy status unknown. It may still be on.";
export const confirmTitle = (hours: number) => `Confirm full autonomy for ${hours === 1 ? "1 hour" : `${hours} hours`}`;
export const confirmBody = (endsAt: string) =>
  `Your agent will act without asking until ${endsAt}. Every action is recorded, and you can see it under Done without asking. Turn on only if you are comfortable reviewing its work afterwards.`;
export const ENDED_NOTICE = "Full autonomy ended. Your agent asks you again before it acts.";
export const typedOk = (typed: string) => typed.trim().toLowerCase() === TYPED_PHRASE;

/** "1 h 42 m left". */
export function leftText(endsAtMs: number, now: number): string {
  const left = Math.max(0, endsAtMs - now);
  const h = Math.floor(left / 3_600_000);
  const m = Math.ceil((left % 3_600_000) / 60_000);
  return h > 0 ? `${h} h ${m} m left` : `${m} m left`;
}

export const bannerText = (v: FullAutonomyView, now: number): string =>
  `Full autonomy is on. Your agent is acting without asking. ${v.endsAtMs ? leftText(v.endsAtMs, now) : ""}`.trim();

export interface FullAutonomyIo {
  status(): Promise<FullAutonomyView>;
  prepare(r: FullAutonomyRequest): Promise<FullAutonomyConfirmation>;
  confirm(id: string): Promise<FullAutonomyView>;
  discard(id: string): Promise<void>;
  stop(): Promise<FullAutonomyStopped>;
  profile(runtimeId: string): Promise<RuntimeProfileView>;
  now(): number;
}

export const desktopFullAutonomyIo: FullAutonomyIo = {
  status: () => bridge.hic.fullAutonomyStatus(),
  prepare: (r) => bridge.hic.fullAutonomyPrepare(r),
  confirm: (id) => bridge.hic.fullAutonomyConfirm(id),
  discard: (id) => bridge.hic.fullAutonomyDiscard(id),
  stop: () => bridge.hic.fullAutonomyStop(),
  profile: (id) => bridge.hic.runtimeProfileGet(id),
  now: () => Date.now(),
};

/** Whether an agent may be picked: core accepts only a signed "Auto for safe actions" profile. */
export const pickable = (v: RuntimeProfileView | undefined): boolean => v?.state === "signed" && v.current?.terms.mode === "auto_safe";
