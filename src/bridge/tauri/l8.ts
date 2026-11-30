// L8 bridge impl, TAURI: `bridge.trainTogether` in the desktop app (src/bridge/lanes/l8.ts). Each member
// invokes one registered L8 command (src-tauri/src/commands/l8.rs) through `./invoke`.
import { invoke } from "./invoke";
import type { RoundDetail, TogetherRounds, TrainTogetherDomain } from "../lanes/l8";

export const tauriTrainTogether: TrainTogetherDomain = {
  rounds() {
    return invoke<TogetherRounds>("fl_together_rounds");
  },
  roundDetail(roundId: string) {
    return invoke<RoundDetail>("fl_round_detail", { roundId });
  },
};
