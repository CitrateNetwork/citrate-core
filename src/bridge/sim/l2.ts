// L2 bridge impl, SIM (web/dev): `bridge.hic` in the browser preview (src/bridge/lanes/l2.ts).
// The preview has no backend for L2: it has no level store and runs no agent, so every member
// throws `Unavailable` (src/bridge/types.ts) rather than invent a level (Rule 1).
import type { HicDomain } from "../lanes/l2";
import { Unavailable } from "../types";
import type { SimHost } from "./index";

/** Why the preview has no HIC level. */
export const NO_LEVEL_STORE = "the browser preview has no HIC level store and runs no agent";

export function simHic(_host: SimHost): HicDomain {
  const none = (op: string) => Promise.reject(new Unavailable("hic", op, NO_LEVEL_STORE));
  return {
    levelGet: () => none("levelGet"),
    levelRaiseControl: () => none("levelRaiseControl"),
    levelLowerPrepare: () => none("levelLowerPrepare"),
    levelLowerConfirm: () => none("levelLowerConfirm"),
    defaultGet: () => none("defaultGet"),
    defaultSetPrepare: () => none("defaultSetPrepare"),
    defaultSetConfirm: () => none("defaultSetConfirm"),
    stopAll: () => none("stopAll"),
    envelopeList: () => none("envelopeList"),
    envelopeGrantPrepare: () => none("envelopeGrantPrepare"),
    envelopeGrantConfirm: () => none("envelopeGrantConfirm"),
    envelopeRevoke: () => none("envelopeRevoke"),
    modeSafePrepare: () => none("modeSafePrepare"),
    modeSafeRenew: () => none("modeSafeRenew"),
    sessionAllowPrepare: () => none("sessionAllowPrepare"),
    hermesSessionAllowPrepare: () => none("hermesSessionAllowPrepare"),
    modePlanPrepare: () => none("modePlanPrepare"),
    modePlanConfirm: () => none("modePlanConfirm"),
    fullAutonomyStatus: () => none("fullAutonomyStatus"),
    fullAutonomyPrepare: () => none("fullAutonomyPrepare"),
    fullAutonomyConfirm: () => none("fullAutonomyConfirm"),
    fullAutonomyDiscard: () => none("fullAutonomyDiscard"),
    fullAutonomyStop: () => none("fullAutonomyStop"),
    shellAutoDecide: () => none("shellAutoDecide"),
    runtimeProfileGet: () => none("runtimeProfileGet"),
    runtimeProfilePrepare: () => none("runtimeProfilePrepare"),
    runtimeProfileConfirm: () => none("runtimeProfileConfirm"),
    runtimeProfileDiscard: () => none("runtimeProfileDiscard"),
    runtimeProfileRevoke: () => none("runtimeProfileRevoke"),
  };
}
