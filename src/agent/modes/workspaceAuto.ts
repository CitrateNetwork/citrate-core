// =====================================================================
// citrate-core: fewer prompts (0.6.4, owner test feedback on 0.6.3; ADR-2026-12-18-fewer-prompts).
//
// Three things, each a composition of what core already enforces (the engine's rules are unchanged):
//   1. Workspace auto: the setup default. HIC-2 with "Auto for safe actions" over one folder, the
//      workspace (`~/Citrate Workspace`), which the setup card names. Core grants the folder when
//      it is not granted yet (first run's own path), composes the envelope, and records both.
//   2. Renewal while in use: "Auto for safe actions" is granted again by core past half its hours
//      while the member uses Core, instead of silently dropping back to asking. It still ends after
//      its hours with no use, on Revoke, and when its folder loses its write grant.
//   3. "Allow for this session" on an ACP card: core finds the card's session and folder and grants
//      that one session reads, edits, local git and sandboxed commands in its folder.
// Signing, keys, money, publishing, the network, deletes, installs and changes to the agent's own
// permissions keep asking at every level (engine.rs `evaluate`, STILL_ASKS).
//
// Data sources (Rule 7): `workspace_default_status` and `workspace_default_grant` (the member's home
// folder and the grant document `<app data>/agent/agent-grants.json`); `hic_mode_safe_prepare`
// with a folder, `hic_envelope_grant_confirm`, `hic_mode_safe_renew` and `hic_session_allow_prepare`
// (the sealed `<app data>/agent/hic-envelopes.json`, the write grants, the open ACP cards); the
// default and session levels (`<app data>/agent/hic-levels.json`) through `hic_default_set_*` and
// `hic_level_lower_confirm`.
// =====================================================================
import { bridge } from "../../bridge";
import type { WorkspaceStatus } from "../../bridge/lanes/l1";
import type { HicDefaultView, HicEnvelopeView, HicLevelConfirmation, SettableHicLevel } from "../hic";
import { DEFAULT_SAFE_HOURS, type HicSafePrepared, type HicSessionAllowPrepared } from "./autonomyModes";

/** What the setup card says "Auto for safe actions" covers, held to what this build enforces. */
export const WORKSPACE_AUTO_COVERS =
  "Your agent reads, edits, uses local git and runs ordinary commands in this folder without asking, for 8 hours at a time, and it renews while you use Core. After it reads a web page, commands ask again. Pushing, sending data out, installing, sudo, deletes or writes outside this folder, screen control, money, keys, publishing and changes to its own permissions still ask you.";

/** The one line under "Allow for this session" on an ACP card. */
export const SESSION_ALLOW_COVERS =
  "Covers reads, edits, local git and ordinary commands in this session's folder until the session ends or 8 hours pass, and moves the session from HIC-1 to HIC-2 if it is at HIC-1; pushing, sending data out, installs, sudo, deletes, money, keys and publishing still ask you, and commands ask again after it reads a web page.";

export interface WorkspaceAutoIo {
  workspaceStatus(): Promise<WorkspaceStatus>;
  workspaceGrant(): Promise<WorkspaceStatus>;
  safePrepare(hours: number, folder?: string): Promise<HicSafePrepared>;
  envelopeGrantConfirm(id: string): Promise<HicEnvelopeView>;
  defaultSetPrepare(level: SettableHicLevel): Promise<HicLevelConfirmation>;
  defaultSetConfirm(id: string): Promise<HicDefaultView>;
}

export interface WorkspaceAutoPrepared {
  /** The folder the card names: the envelope covers it and nothing else. */
  folder: string;
  /** The folder is not granted yet: Confirm grants it first (nothing is granted at review). */
  needsGrant: boolean;
  /** Core's prepared envelope when the folder is already granted; null until it is. */
  safe: HicSafePrepared | null;
  /** The default level's change to HIC-2; null when it is HIC-2 already. */
  level: HicLevelConfirmation | null;
}

const confirmationOk = (c: unknown): boolean => {
  const o = c as { id?: unknown; consequences?: unknown } | null;
  return !!o && typeof o.id === "string" && Array.isArray(o.consequences) && o.consequences.every((x) => typeof x === "string");
};

/** The desktop app's io: core's commands through the bridge. */
export const desktopWorkspaceAutoIo: WorkspaceAutoIo = {
  workspaceStatus: () => bridge.acp.workspaceStatus(),
  workspaceGrant: () => bridge.acp.workspaceGrant(),
  safePrepare: (hours, folder) => bridge.hic.modeSafePrepare(hours, folder),
  envelopeGrantConfirm: (id) => bridge.hic.envelopeGrantConfirm(id),
  defaultSetPrepare: (level) => bridge.hic.defaultSetPrepare(level),
  defaultSetConfirm: (id) => bridge.hic.defaultSetConfirm(id),
};

/** Step 1: read the workspace, prepare the envelope over it when it is granted, and the level
 *  (unless `opts.level` is false: the setup chooser prepares its own answer). Nothing changes. */
export async function prepareWorkspaceAuto(io: WorkspaceAutoIo, current: HicDefaultView | null, opts: { level?: boolean } = {}): Promise<WorkspaceAutoPrepared> {
  const ws = await io.workspaceStatus();
  if (!ws || typeof ws.path !== "string" || !ws.path) throw new Error("the workspace folder could not be read");
  let safe: HicSafePrepared | null = null;
  if (ws.granted) {
    safe = await io.safePrepare(DEFAULT_SAFE_HOURS, ws.path);
    if (!safe || !confirmationOk(safe.confirmation)) throw new Error("its reply could not be read");
  }
  let level: HicLevelConfirmation | null = null;
  if (opts.level !== false && current?.level !== "2") {
    level = await io.defaultSetPrepare("2");
    if (!confirmationOk(level)) throw new Error("its reply could not be read");
  }
  return { folder: ws.path, needsGrant: !ws.granted, safe, level };
}

/** Step 2: the folder first when it needs a grant, then the envelope, then the level. Anything
 *  refused before the level leaves the level as it was. */
export async function confirmWorkspaceAuto(io: WorkspaceAutoIo, p: WorkspaceAutoPrepared): Promise<{ envelope: HicEnvelopeView; def: HicDefaultView | null }> {
  let safe = p.safe;
  if (p.needsGrant || !safe) {
    const ws = await io.workspaceGrant();
    if (!ws?.granted || ws.path !== p.folder) throw new Error(`${p.folder} was not granted`);
    safe = await io.safePrepare(DEFAULT_SAFE_HOURS, p.folder);
    if (!safe || !confirmationOk(safe.confirmation)) throw new Error("its reply could not be read");
  }
  const envelope = await io.envelopeGrantConfirm(safe.confirmation.id);
  const def = p.level ? await io.defaultSetConfirm(p.level.id) : null;
  return { envelope, def };
}

/** How often a chat turn asks core to renew the safe mode (core renews only past half its hours). */
export const RENEW_EVERY_MS = 5 * 60_000;
const renewState = { last: 0 };

/** Ask core to renew "Auto for safe actions" while the member uses Core: at most once per
 *  `RENEW_EVERY_MS`; never throws (an older core, or nothing due, changes nothing). */
export async function renewWhileInUse(renew: () => Promise<unknown>, now: number = Date.now(), state: { last: number } = renewState): Promise<void> {
  if (state.last !== 0 && now - state.last < RENEW_EVERY_MS) return;
  state.last = now;
  try {
    await renew();
  } catch {
    /* nothing renewed: the mode ends at its time and the panel says so */
  }
}

export interface SessionAllowIo {
  sessionAllowPrepare(cardId: string): Promise<HicSessionAllowPrepared>;
  envelopeGrantConfirm(id: string): Promise<HicEnvelopeView>;
  levelLowerConfirm(id: string): Promise<unknown>;
}

/** The desktop app's io for "Allow for this session". */
export const desktopSessionAllowIo: SessionAllowIo = {
  sessionAllowPrepare: (cardId) => bridge.hic.sessionAllowPrepare(cardId),
  envelopeGrantConfirm: (id) => bridge.hic.envelopeGrantConfirm(id),
  levelLowerConfirm: (id) => bridge.hic.levelLowerConfirm(id),
};

/** 0.6.4 (owner A1): "Allow for this session" on Hermes's command card. Core reads the held
 *  command from Hermes's own list and takes its folder; the webview sends only the ids. */
export interface HermesSessionAllowIo {
  hermesSessionAllowPrepare(sessionId: string, id: string): Promise<HicSessionAllowPrepared>;
  envelopeGrantConfirm(id: string): Promise<HicEnvelopeView>;
  levelLowerConfirm(id: string): Promise<unknown>;
}

/** The desktop app's io for "Allow for this session" on Hermes's command card. */
export const desktopHermesSessionAllowIo: HermesSessionAllowIo = {
  hermesSessionAllowPrepare: (sessionId, id) => bridge.hic.hermesSessionAllowPrepare(sessionId, id),
  envelopeGrantConfirm: (id) => bridge.hic.envelopeGrantConfirm(id),
  levelLowerConfirm: (id) => bridge.hic.levelLowerConfirm(id),
};

/** Hermes's "Allow for this session": prepared by core from the held command, then the session's
 *  envelope is confirmed, then HIC-2 for the session when core prepared it. */
export async function allowHermesForSession(io: HermesSessionAllowIo, sessionId: string, id: string): Promise<HicSessionAllowPrepared> {
  const p = await io.hermesSessionAllowPrepare(sessionId, id);
  if (!p || !confirmationOk(p.confirmation) || !Array.isArray(p.folders)) throw new Error("its reply could not be read");
  await io.envelopeGrantConfirm(p.confirmation.id);
  if (p.level) await io.levelLowerConfirm(p.level.id);
  return p;
}

/** "Allow for this session": core prepares from the open card, then the session's envelope is
 *  confirmed, then HIC-2 for the session when core prepared it. A refused envelope changes no level. */
export async function allowForSession(io: SessionAllowIo, cardId: string): Promise<HicSessionAllowPrepared> {
  const p = await io.sessionAllowPrepare(cardId);
  if (!p || !confirmationOk(p.confirmation) || !Array.isArray(p.folders)) throw new Error("its reply could not be read");
  await io.envelopeGrantConfirm(p.confirmation.id);
  if (p.level) await io.levelLowerConfirm(p.level.id);
  return p;
}

/** Words in an agent's title that name signing, sending or spending: never a session allowance
 *  (core refuses those cards too; this keeps the button off them). */
const SIGNING_WORDS = ["sign", "send", "transaction", "tx", "faucet", "deploy", "propose", "stake", "transfer"];

/** Whether the ACP card offers "Allow for this session": local reads, edits and (0.6.4, owner A1)
 *  commands, which core then reads and checks one by one. Deletes, the network, thinking and
 *  unknown tools never do (they would keep asking anyway). */
export function offersSessionAllow(toolKind: string, title: string): boolean {
  if (!["edit", "move", "read", "search", "execute"].includes(toolKind)) return false;
  const words = title.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
  return !words.some((w) => SIGNING_WORDS.some((s) => w === s || w.startsWith(s + "_") || w.endsWith("_" + s) || w.includes(s + "transaction")));
}
