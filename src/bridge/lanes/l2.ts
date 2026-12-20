// L2 bridge namespace `bridge.hic` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// the HIC level (get and set), the session budget and sandbox status. L2 owns this file and its two impls, src/bridge/tauri/l2.ts and
// src/bridge/sim/l2.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L2 adds names its data source (Rule 7) and lands with both impls: the tauri one
// invokes a registered L2 command, the sim one answers honestly or throws `Unavailable`
// (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type {
  ProfileConfirmation,
  ProfileTerms,
  ProfileVersion,
  RuntimeProfileView,
} from "../../agent/hicRuntimeProfile";
import type {
  HicDefaultView,
  HicEnvelopeConfirmation,
  HicEnvelopeTerms,
  HicEnvelopeView,
  HicLevelConfirmation,
  HicLevelView,
  HicShellAutoDecideView,
  HicStopAllView,
  SettableHicLevel,
} from "../../agent/hic";
import type { HicPlanPrepared, HicSafePrepared, HicSessionAllowPrepared } from "../../agent/modes/autonomyModes";
import type { FullAutonomyConfirmation, FullAutonomyRequest, FullAutonomyStopped, FullAutonomyView } from "../../agent/modes/fullAutonomy";

export interface HicDomain {
  /** L2-WP04. Data source: `hic_level_get` over `<app data>/agent/hic-levels.json`. A session's
   *  level, or (null) the level a new session runs at. */
  levelGet(sessionId: string | null): Promise<HicLevelView>;
  /** L2-WP04. `hic_level_raise_control`: adds control at once (to HIC-0, or to HIC-1 from 2 or 3);
   *  core refuses every other move. */
  levelRaiseControl(sessionId: string, level: SettableHicLevel): Promise<HicLevelView>;
  /** L2-WP04. `hic_level_lower_prepare`: every other move (including a release from X) needs a
   *  confirmation; this returns what changes and a one-shot id valid for 120 s. */
  levelLowerPrepare(sessionId: string, level: SettableHicLevel): Promise<HicLevelConfirmation>;
  /** L2-WP04. `hic_level_lower_confirm`: written, recorded (`hic.level_changed`), announced. */
  levelLowerConfirm(id: string): Promise<HicLevelView>;
  /** L2-WP04. `hic_default_get`: the setup answer. */
  defaultGet(): Promise<HicDefaultView>;
  /** L2-WP04. `hic_default_set_prepare`: the setup answer's confirmation. */
  defaultSetPrepare(level: SettableHicLevel): Promise<HicLevelConfirmation>;
  /** L2-WP04. `hic_default_set_confirm`. */
  defaultSetConfirm(id: string): Promise<HicDefaultView>;
  /** L2-WP04. `hic_stop_all`: the kill switch; every session quarantined and every agent stopped. */
  stopAll(): Promise<HicStopAllView>;
  /** L2-WP05 part 3. Data source: `hic_envelope_list` over the sealed
   *  `<app data>/agent/hic-envelopes.json`. Every live envelope. */
  envelopeList(): Promise<HicEnvelopeView[]>;
  /** L2-WP05 part 3. `hic_envelope_grant_prepare`: checks the terms against the active folder
   *  grants and the escalation daily cap; what changes and a one-shot id valid for 120 s. Nothing
   *  is granted. `sessionId` null: the default envelope. */
  envelopeGrantPrepare(terms: HicEnvelopeTerms, sessionId: string | null): Promise<HicEnvelopeConfirmation>;
  /** L2-WP05 part 3. `hic_envelope_grant_confirm`: checked again, granted and recorded; terms with
   *  `faucet` turn the in-app faucet on for the member's wallet until the envelope ends (L2-WP17). */
  envelopeGrantConfirm(id: string): Promise<HicEnvelopeView>;
  /** L2-WP05 part 3. `hic_envelope_revoke`: immediate; the faucet budget it turned on goes with it.
   *  Returns the envelopes left. */
  envelopeRevoke(envelopeId: string): Promise<HicEnvelopeView[]>;
  /** 0.6.3 AI-5. `hic_mode_safe_prepare`: "Auto for safe actions" for `hours` (1 to 24), its terms
   *  composed by core from the member's write grants and prepared as the default envelope; confirm
   *  with `envelopeGrantConfirm`. Data source: `<app data>/agent/agent-grants.json`, read only.
   *  0.6.4: with `folder`, over that one folder only (the setup default: the workspace). */
  modeSafePrepare(hours: number, folder?: string): Promise<HicSafePrepared>;
  /** 0.6.4. `hic_mode_safe_renew`: while the member uses Core, "Auto for safe actions" past half its
   *  hours is granted again on the same terms (recorded); null when nothing was due. Never turns a
   *  mode on or revives one that ended. Data source: the setup answer, the sealed envelope store
   *  and the write grants of now. */
  modeSafeRenew(): Promise<HicEnvelopeView | null>;
  /** 0.6.4. `hic_session_allow_prepare`: "Allow for this session" on the open ACP card `cardId`.
   *  Core finds the card's session and folder itself and prepares that session's envelope (reads,
   *  edits, local git and sandboxed commands in its folder) and, when it ran below HIC-2, HIC-2 for
   *  the session. Confirm with `envelopeGrantConfirm`, then `levelLowerConfirm`. Data source: the
   *  open ACP cards, the runtime's worktree table, the level store and the write grants. */
  sessionAllowPrepare(cardId: string): Promise<HicSessionAllowPrepared>;
  /** 0.6.4 (owner A1). `hic_hermes_session_allow_prepare`: "Allow for this session" on Hermes's card
   *  for the held command `id` in Hermes session `sessionId`. Core reads the hold from the sidecar and
   *  takes its folder. Confirm with `envelopeGrantConfirm`, then `levelLowerConfirm`. Data source: the
   *  sidecar's waiting commands (read by core), the level store, the write grants, the envelope store. */
  hermesSessionAllowPrepare(sessionId: string, id: string): Promise<HicSessionAllowPrepared>;
  /** 0.6.3 AI-5. `hic_mode_plan_prepare`: the member's written plan, read by core into a plan card
   *  and prepared as the default envelope. Data source: the plan text and the write grants. */
  modePlanPrepare(plan: string): Promise<HicPlanPrepared>;
  /** 0.6.3 AI-5. `hic_mode_plan_confirm`: the plan is recorded (its sha256 in core's HIC outbox),
   *  then its envelope granted; a plan whose record fails grants nothing. */
  modePlanConfirm(id: string): Promise<HicEnvelopeView>;
  /** 0.6.3 AI-7. Data source: `full_autonomy_status`, core's in-memory activation checked against
   *  the sealed `<app data>/agent/runtime-profiles.json` (an ended one is recorded and reported). */
  fullAutonomyStatus(): Promise<FullAutonomyView>;
  /** 0.6.3 AI-7. `full_autonomy_prepare`: the typed phrase, 1 to 8 hours, agents with a signed
   *  profile; what changes and a one-shot id valid for 120 s. Nothing changes. */
  fullAutonomyPrepare(request: FullAutonomyRequest): Promise<FullAutonomyConfirmation>;
  /** 0.6.3 AI-7. `full_autonomy_confirm`: profiles read again, recorded, then on. */
  fullAutonomyConfirm(id: string): Promise<FullAutonomyView>;
  /** 0.6.3 AI-7. `full_autonomy_discard`: Cancel; nothing changes. */
  fullAutonomyDiscard(id: string): Promise<void>;
  /** 0.6.3 AI-7. `full_autonomy_stop`: off at once, never refused. */
  fullAutonomyStop(): Promise<FullAutonomyStopped>;
  /** L2-WP07 part 2. Data source: `hic_shell_auto_decide`, which reads the hold from the sidecar's
   *  `GET /sessions/:id/shell/pending` itself and answers it through the HIC engine. The webview
   *  sends no argv and no allow; anything but `allowed` / `declined` means the member decides. */
  shellAutoDecide(sessionId: string, id: string): Promise<HicShellAutoDecideView>;
  /** 0.6.3 AI-2. Data source: `runtime_profile_get` over the sealed
   *  `<app data>/agent/runtime-profiles.json`. The signed profile of one runtime, or none. */
  runtimeProfileGet(runtimeId: string): Promise<RuntimeProfileView>;
  /** 0.6.3 AI-2. `runtime_profile_prepare`: checks the terms against what this build offers and
   *  the active write grants; what changes and a one-shot id valid for 120 s. Nothing is stored. */
  runtimeProfilePrepare(terms: ProfileTerms): Promise<ProfileConfirmation>;
  /** 0.6.3 AI-2. `runtime_profile_confirm`: the member's HIC-1 confirm; recorded, then in force. */
  runtimeProfileConfirm(id: string): Promise<ProfileVersion>;
  /** 0.6.3 AI-2. `runtime_profile_discard`: drops a prepared sign-off; nothing is stored. */
  runtimeProfileDiscard(id: string): Promise<void>;
  /** 0.6.3 AI-2. `runtime_profile_revoke`: the runtime asks each time again at once. Returns why
   *  the record could not be written, if it could not (the revoke still holds). */
  runtimeProfileRevoke(runtimeId: string): Promise<string | null>;
}
