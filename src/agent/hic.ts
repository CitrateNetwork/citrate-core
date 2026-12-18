// HIC levels in the webview (planset v060, lanes/L2_HIC_SANDBOX_DEPLOY.md sections 3.2 to 3.4;
// L2-WP04). The frozen types L3 renders, and pure helpers. Data source (Rule 7): the L2 commands
// in src-tauri/src/lanes/l2/hic/ipc.rs over `<app data>/agent/hic-levels.json`, reached through
// `bridge.hic` (src/bridge/lanes/l2.ts). Nothing here decides a level: core does.

export type HicLevel = "0" | "1" | "2" | "3" | "X";
/** A level a member can choose. X (quarantined) is a state core detects, never a choice. */
export type SettableHicLevel = Exclude<HicLevel, "X">;

export interface HicSandboxView {
  backend: "seatbelt" | "bubblewrap" | "appcontainer" | "none";
  network: "proxy" | "denied" | "allowed";
}

/** `hic_level_get` and the session setters (frozen). `recordError` only when a change that adds
 *  control held but its record could not be written. */
export interface HicLevelView {
  sessionId: string | null;
  level: HicLevel;
  source: "setup" | "session" | "fallback";
  sandbox: HicSandboxView;
  envelopeId: string | null;
  changedAtMs: number | null;
  loadError: string | null;
  recordError?: string;
}

/** A prepared change the member must confirm within its window (120 s). */
export interface HicLevelConfirmation {
  id: string;
  from: HicLevel;
  to: HicLevel;
  expiresAtMs: number;
  consequences: string[];
}

/** The setup answer: `level` is what a session with no level of its own runs at. */
export interface HicDefaultView {
  level: HicLevel;
  answered: boolean;
  answeredAtMs: number | null;
  preselect: HicLevel;
  loadError: string | null;
  recordError?: string;
}

export interface HicStopAllView {
  /** Sessions this stop marked X (with a level of their own, or running when it was pressed). */
  stoppedSessions: number;
  /** Running Hermes sessions stopped, or null when Hermes cannot list them (core #1007). */
  liveStopped: number | null;
  /** ACP agent sessions stopped and confirmed ended. */
  agentSessionsStopped: number;
  /** ACP agent sessions (or agents) not confirmed stopped: bearers revoked, named in `error`. */
  unconfirmed: string[];
  error?: string;
}

/** `hic_shell_auto_decide` (L2-WP07 part 2): what core did with one command Hermes holds, before
 *  any card. `allowed`: the engine allowed it (record written) and core told Hermes to run it.
 *  `declined`: the engine refused it (observe-only or quarantined session); never a card.
 *  `card`: the member decides, as before (also when the rollback flag is off). */
export interface HicShellAutoDecideView {
  outcome: "allowed" | "declined" | "card";
  reason: string;
  recordId: string | null;
}

export interface HicEnvelopeTerms {
  actionClasses: string[];
  scopeRoots: string[];
  maxOps: number;
  maxWallMs: number;
  expiresAtMs: number;
  modelSpendMicroUsd: number;
  faucet: boolean;
}

/** `hic_envelope_list` / `hic_envelope_grant_confirm` (L2-WP05 part 3): one live envelope as the
 *  sealed store holds it. `sessionId` null: the default envelope, for every session without its own. */
export interface HicEnvelopeView {
  id: string;
  sessionId: string | null;
  actionClasses: string[];
  scopeRoots: string[];
  maxOps: number;
  opsUsed: number;
  maxWallMs: number;
  wallUsedMs: number;
  expiresAtMs: number;
  modelSpendMicroUsd: number;
  modelSpentMicroUsd: number;
  faucet: boolean;
  grantedAtMs: number;
  /** The untrusted-content rule sealed with the envelope (0.6.3 #1889); absent is strict. */
  taint?: "local_undoable" | "local_undoable_shell_unsandboxed" | "waived";
}

/** `hic_envelope_grant_prepare`: what the grant changes and its one-shot id; confirm before
 *  `expiresAtMs` (120 s). */
export interface HicEnvelopeConfirmation {
  id: string;
  sessionId: string | null;
  expiresAtMs: number;
  consequences: string[];
}

/** `hic://approval-requested` (frozen). A notification built from it shows `summary` and opens
 *  `deepLink`; it never carries an approve or reject action (F-13). */
/** How an approval is answered: an HIC-1 decision, or a signature in the ceremony. A named type on
 *  purpose: a string literal written straight after a route field reads as a navigation target to
 *  the route registry test (src/shell/routes/registry.test.ts). */
export type HicApprovalRoute = "control" | "ceremony";

export interface HicApprovalRequested {
  approvalId: string;
  sessionId: string;
  route: HicApprovalRoute;
  summary: string;
  deepLink: string;
}

export interface HicLevelChanged {
  sessionId: string | null;
  from: HicLevel;
  to: HicLevel;
  by: "member" | "fallback" | "quarantine";
}

export interface HicQuarantined {
  sessionId: string;
  reason: string;
}

export const HIC_EVENTS = {
  levelChanged: "hic://level-changed",
  approvalRequested: "hic://approval-requested",
  quarantined: "hic://quarantined",
} as const;

export const APPROVAL_LINK_PREFIX = "citrate://approvals/";

const LEVELS: readonly HicLevel[] = ["0", "1", "2", "3", "X"];

export function isHicLevel(v: unknown): v is HicLevel {
  return typeof v === "string" && (LEVELS as readonly string[]).includes(v);
}

/** The deep link of an approval. */
export function approvalDeepLink(approvalId: string): string {
  return `${APPROVAL_LINK_PREFIX}${encodeURIComponent(approvalId)}`;
}

/** The approval id a deep link names, or null when it is not an approval link. */
export function parseApprovalDeepLink(link: string): string | null {
  if (!link.startsWith(APPROVAL_LINK_PREFIX)) return null;
  const id = link.slice(APPROVAL_LINK_PREFIX.length);
  if (!/^[A-Za-z0-9_-]{1,128}$/.test(id)) return null;
  return id;
}

/** A level view from core, checked. Anything malformed reads as HIC-1 with the reason, so the UI
 *  never shows more authority than core gave (H-9). */
export function parseHicLevelView(raw: unknown): HicLevelView {
  const o = (raw ?? {}) as Record<string, unknown>;
  const sandbox = (o.sandbox ?? {}) as Record<string, unknown>;
  const backends = ["seatbelt", "bubblewrap", "appcontainer", "none"] as const;
  const networks = ["proxy", "denied", "allowed"] as const;
  const sources = ["setup", "session", "fallback"] as const;
  const ok =
    isHicLevel(o.level) &&
    (sources as readonly unknown[]).includes(o.source) &&
    (backends as readonly unknown[]).includes(sandbox.backend) &&
    (networks as readonly unknown[]).includes(sandbox.network);
  const str = (v: unknown) => (typeof v === "string" ? v : null);
  const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : null);
  const view: HicLevelView = {
    sessionId: str(o.sessionId),
    level: ok ? (o.level as HicLevel) : "1",
    source: ok ? (o.source as HicLevelView["source"]) : "fallback",
    sandbox: ok
      ? { backend: sandbox.backend as HicSandboxView["backend"], network: sandbox.network as HicSandboxView["network"] }
      : { backend: "none", network: "denied" },
    envelopeId: str(o.envelopeId),
    changedAtMs: num(o.changedAtMs),
    loadError: ok ? str(o.loadError) : "the HIC level from core could not be read, so this session is shown at HIC-1",
  };
  const rec = str(o.recordError);
  if (rec !== null) view.recordError = rec;
  return view;
}
