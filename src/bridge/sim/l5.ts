// L5 bridge impl, SIM (web/dev): `bridge.media` in the browser preview (src/bridge/lanes/l5.ts).
// The preview has no backend for L5, so a member added here throws `Unavailable`
// (src/bridge/types.ts) unless the prototype Store holds an honest answer (Rule 1).
import type { MediaDomain } from "../lanes/l5";
import type { SimHost } from "./index";
import { Unavailable } from "../types";

export function simMedia(_host: SimHost): MediaDomain {
  return {
    async inspectRepo() {
      // No Hugging Face reads in the web preview: an honest refusal, never an invented repo.
      throw new Unavailable("media", "inspectRepo", "inspecting a Hugging Face repo needs the desktop app");
    },
    async preflight() {
      throw new Unavailable("media", "preflight", "checking a model download needs the desktop app");
    },
    async acceptLicense() {
      throw new Unavailable("media", "acceptLicense", "accepting a model licence needs the desktop app");
    },
    async saveEvalRun() {
      throw new Unavailable("media", "saveEvalRun", "saving an adapter eval run needs the desktop app");
    },
    async evalBegin() {
      throw new Unavailable("media", "evalBegin", "testing an adapter needs the desktop app");
    },
    async evalComplete() {
      throw new Unavailable("media", "evalComplete", "testing an adapter needs the desktop app");
    },
    async evalEnd() {
      throw new Unavailable("media", "evalEnd", "testing an adapter needs the desktop app");
    },
  };
}
