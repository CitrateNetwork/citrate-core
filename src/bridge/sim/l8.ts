// L8 bridge impl, SIM (web/dev): `bridge.trainTogether` in the browser preview (src/bridge/lanes/l8.ts).
// The preview has no backend for L8: it cannot reach a coordinator or verify its signature, so
// each member throws `Unavailable` (src/bridge/types.ts), never an invented round (Rule 1).
import type { TrainTogetherDomain } from "../lanes/l8";
import { Unavailable } from "../types";
import type { SimHost } from "./index";

/** Why the preview lists no Train together round. */
export const NO_COORDINATOR_IN_PREVIEW = "the browser preview cannot read or verify a coordinator's signed round list";
/** Why the preview cannot plan, write or withdraw a round consent. */
export const NO_CONSENT_STORE_IN_PREVIEW = "the browser preview has no round list to plan against and no consent records to write";

/** Why the preview cannot enroll this computer (L8-WP11d). */
export const NO_WORKER_KEY_IN_PREVIEW = "the browser preview has no sealed FL worker key store; set this computer up in the desktop app";

export function simTrainTogether(_host: SimHost): TrainTogetherDomain {
  const noKey = (method: string) => Promise.reject(new Unavailable("trainTogether", method, NO_WORKER_KEY_IN_PREVIEW));
  return {
    rounds: () => Promise.reject(new Unavailable("trainTogether", "rounds", NO_COORDINATOR_IN_PREVIEW)),
    plan: () => Promise.reject(new Unavailable("trainTogether", "plan", NO_CONSENT_STORE_IN_PREVIEW)),
    apply: () => Promise.reject(new Unavailable("trainTogether", "apply", NO_CONSENT_STORE_IN_PREVIEW)),
    withdraw: () => Promise.reject(new Unavailable("trainTogether", "withdraw", NO_CONSENT_STORE_IN_PREVIEW)),
    workerKeyStatus: () => noKey("workerKeyStatus"),
    workerKeyCreate: () => noKey("workerKeyCreate"),
    workerBindingRequest: () => noKey("workerBindingRequest"),
    workerJoinRequest: () => noKey("workerJoinRequest"),
    roundDetail: () => Promise.reject(new Unavailable("trainTogether", "roundDetail", NO_COORDINATOR_IN_PREVIEW)),
  };
}
