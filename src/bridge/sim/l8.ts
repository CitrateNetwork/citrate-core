// L8 bridge impl, SIM (web/dev): `bridge.trainTogether` in the browser preview (src/bridge/lanes/l8.ts).
// The preview has no backend for L8: it cannot reach a coordinator or verify its signature, so
// each member throws `Unavailable` (src/bridge/types.ts), never an invented round (Rule 1).
import type { TrainTogetherDomain } from "../lanes/l8";
import { Unavailable } from "../types";
import type { SimHost } from "./index";

/** Why the preview lists no Train together round. */
export const NO_COORDINATOR_IN_PREVIEW = "the browser preview cannot read or verify a coordinator's signed round list";

export function simTrainTogether(_host: SimHost): TrainTogetherDomain {
  return {
    rounds: () => Promise.reject(new Unavailable("trainTogether", "rounds", NO_COORDINATOR_IN_PREVIEW)),
    roundDetail: () => Promise.reject(new Unavailable("trainTogether", "roundDetail", NO_COORDINATOR_IN_PREVIEW)),
  };
}
