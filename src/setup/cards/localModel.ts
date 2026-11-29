// =====================================================================
// citrate-core: setup card "local-model" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done only when model_status reports the model verified against its pinned SHA-256
// (`modelState === "ready"`, set only after a real verify). Data source (Rule 7): model_status
// folded into modelState, modelDownloadedBytes and modelTotalBytes. `pct` is the measured byte
// fraction while downloading, otherwise null. A skip is an honest opt-out, not done.
// The action opens Models (the same download controls as onboarding) instead of the onboarding
// step itself, whose "Enter your dashboard" button advances the first-run stage.
// =====================================================================
import type { CardProgress, SetupCardDef } from "../types";

export const LOCAL_MODEL_SOURCE = "model_status (real bytes on disk and the SHA-256 verify)";

const gb = (n: number) => (n / 1e9).toFixed(1);
const at = (status: CardProgress["status"], detail: string, pct: number | null = null): CardProgress => ({ status, detail, source: LOCAL_MODEL_SOURCE, pct });

export const localModelCard: SetupCardDef = {
  id: "local-model",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Agent",
  title: "Get a local model",
  why: "Chat runs on this computer, and what you type stays here.",
  teach: { changes: "Downloads the model file to this computer and checks it before first use." },
  order: 20,
  agentOfferable: true,
  progress: ({ s }) => {
    switch (s.modelState) {
      case "ready":
        return at("done", "The local model is verified and ready.");
      case "downloading": {
        const total = s.modelTotalBytes;
        const got = s.modelDownloadedBytes;
        if (!(total > 0) || !(got >= 0)) return at("running", "Downloading.");
        return at("running", `Downloading: ${gb(got)} of ${gb(total)} GB.`, Math.min(1, got / total));
      }
      case "verifying":
        return at("running", "Checking the download against its pinned SHA-256.");
      case "paused":
        return at("todo", "The download is paused.");
      case "notPresent":
        return at("todo", s.modelSkipped ? "Skipped for now: chat runs on the gateway." : "Not downloaded yet.");
      case "error":
        return at("unavailable", s.modelError ? `The download stopped: ${s.modelError}` : "The download stopped. Models shows what happened.");
      default:
        return at("unavailable", "The model status could not be read.");
    }
  },
  action: { kind: "route", label: "Open models", route: "store/models" },
};
