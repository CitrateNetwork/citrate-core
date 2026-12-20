// L2 bridge impl, TAURI: `bridge.hic` in the desktop app (src/bridge/lanes/l2.ts). Each member
// invokes one registered L2 command (src-tauri/src/commands/l2.rs) through `./invoke`.
import { invoke } from "./invoke";
import type { HicDomain } from "../lanes/l2";
import type {
  HicDefaultView,
  HicEnvelopeConfirmation,
  HicEnvelopeView,
  HicLevelConfirmation,
  HicLevelView,
  HicShellAutoDecideView,
  HicStopAllView,
} from "../../agent/hic";
import type {
  ProfileConfirmation,
  ProfileVersion,
  RuntimeProfileView,
} from "../../agent/hicRuntimeProfile";
import type { HicPlanPrepared, HicSafePrepared, HicSessionAllowPrepared } from "../../agent/modes/autonomyModes";
import type { FullAutonomyConfirmation, FullAutonomyStopped, FullAutonomyView } from "../../agent/modes/fullAutonomy";

export const tauriHic: HicDomain = {
  levelGet(sessionId) {
    return invoke<HicLevelView>("hic_level_get", { sessionId });
  },
  levelRaiseControl(sessionId, level) {
    return invoke<HicLevelView>("hic_level_raise_control", { sessionId, level });
  },
  levelLowerPrepare(sessionId, level) {
    return invoke<HicLevelConfirmation>("hic_level_lower_prepare", { sessionId, level });
  },
  levelLowerConfirm(id) {
    return invoke<HicLevelView>("hic_level_lower_confirm", { id });
  },
  defaultGet() {
    return invoke<HicDefaultView>("hic_default_get", {});
  },
  defaultSetPrepare(level) {
    return invoke<HicLevelConfirmation>("hic_default_set_prepare", { level });
  },
  defaultSetConfirm(id) {
    return invoke<HicDefaultView>("hic_default_set_confirm", { id });
  },
  stopAll() {
    return invoke<HicStopAllView>("hic_stop_all", {});
  },
  envelopeList() {
    return invoke<HicEnvelopeView[]>("hic_envelope_list", {});
  },
  envelopeGrantPrepare(terms, sessionId) {
    return invoke<HicEnvelopeConfirmation>("hic_envelope_grant_prepare", { terms, sessionId });
  },
  envelopeGrantConfirm(id) {
    return invoke<HicEnvelopeView>("hic_envelope_grant_confirm", { id });
  },
  envelopeRevoke(envelopeId) {
    return invoke<HicEnvelopeView[]>("hic_envelope_revoke", { envelopeId });
  },
  modeSafePrepare(hours, folder) {
    return invoke<HicSafePrepared>("hic_mode_safe_prepare", folder === undefined ? { hours } : { hours, folder });
  },
  modeSafeRenew() {
    return invoke<HicEnvelopeView | null>("hic_mode_safe_renew", {});
  },
  sessionAllowPrepare(cardId) {
    return invoke<HicSessionAllowPrepared>("hic_session_allow_prepare", { cardId });
  },
  hermesSessionAllowPrepare(sessionId, id) {
    return invoke<HicSessionAllowPrepared>("hic_hermes_session_allow_prepare", { sessionId, id });
  },
  modePlanPrepare(plan) {
    return invoke<HicPlanPrepared>("hic_mode_plan_prepare", { plan });
  },
  modePlanConfirm(id) {
    return invoke<HicEnvelopeView>("hic_mode_plan_confirm", { id });
  },
  fullAutonomyStatus() {
    return invoke<FullAutonomyView>("full_autonomy_status", {});
  },
  fullAutonomyPrepare(request) {
    return invoke<FullAutonomyConfirmation>("full_autonomy_prepare", { request });
  },
  fullAutonomyConfirm(id) {
    return invoke<FullAutonomyView>("full_autonomy_confirm", { id });
  },
  fullAutonomyDiscard(id) {
    return invoke<void>("full_autonomy_discard", { id });
  },
  fullAutonomyStop() {
    return invoke<FullAutonomyStopped>("full_autonomy_stop", {});
  },
  shellAutoDecide(sessionId, id) {
    return invoke<HicShellAutoDecideView>("hic_shell_auto_decide", { sessionId, id });
  },
  runtimeProfileGet(runtimeId) {
    return invoke<RuntimeProfileView>("runtime_profile_get", { runtimeId });
  },
  runtimeProfilePrepare(terms) {
    return invoke<ProfileConfirmation>("runtime_profile_prepare", { terms });
  },
  runtimeProfileConfirm(id) {
    return invoke<ProfileVersion>("runtime_profile_confirm", { id });
  },
  runtimeProfileDiscard(id) {
    return invoke<void>("runtime_profile_discard", { id });
  },
  runtimeProfileRevoke(runtimeId) {
    return invoke<string | null>("runtime_profile_revoke", { runtimeId });
  },
};
