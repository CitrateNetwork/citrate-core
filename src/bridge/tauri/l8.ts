// L8 bridge impl, TAURI: `bridge.trainTogether` in the desktop app (src/bridge/lanes/l8.ts). Each member
// invokes one registered L8 command (src-tauri/src/commands/l8.rs) through `./invoke`.
import { invoke } from "./invoke";
import type { RoundDetail, TogetherPlan, TogetherReceipt, TogetherRounds, TogetherWithdrawn, TrainTogetherDomain, WorkerBindingRequest, WorkerJoinFile, WorkerKeyStatus } from "../lanes/l8";

export const tauriTrainTogether: TrainTogetherDomain = {
  rounds() {
    return invoke<TogetherRounds>("fl_together_rounds");
  },
  plan(choice) {
    return invoke<TogetherPlan>("fl_together_plan", { choice });
  },
  apply(consentHash) {
    return invoke<TogetherReceipt>("fl_together_consent_apply", { consentHash });
  },
  withdraw(roundId) {
    return invoke<TogetherWithdrawn>("fl_together_withdraw", { roundId });
  },
  // L8-WP11d: this computer's enrollment (L8-WP05 commands).
  workerKeyStatus() {
    return invoke<WorkerKeyStatus | null>("fl_worker_key_status");
  },
  workerKeyCreate() {
    return invoke<WorkerKeyStatus>("fl_worker_key_create");
  },
  workerBindingRequest(wallet) {
    return invoke<WorkerBindingRequest>("fl_worker_binding_request", { wallet });
  },
  workerJoinRequest(a) {
    return invoke<WorkerJoinFile>("fl_worker_join_request", {
      chainId: a.chainId,
      ledger: a.ledger,
      clusterId: a.clusterId,
      label: a.label,
      wallet: a.wallet,
      bindingSignature: a.bindingSignature,
    });
  },
  roundDetail(roundId: string) {
    return invoke<RoundDetail>("fl_round_detail", { roundId });
  },
};
