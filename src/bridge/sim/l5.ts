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
    async companionStatus() {
      // No local model server in the web preview: no projector state to report.
      throw new Unavailable("media", "companionStatus", "image understanding for the local model needs the desktop app");
    },
    async companionDownload() {
      throw new Unavailable("media", "companionDownload", "image understanding for the local model needs the desktop app");
    },
    async imageOptions() {
      // No image backend in the web preview: an honest refusal, never an invented route.
      throw new Unavailable("media", "imageOptions", "image generation needs the desktop app");
    },
    async imageConsent() {
      throw new Unavailable("media", "imageConsent", "image generation needs the desktop app");
    },
    async generateForChat() {
      throw new Unavailable("media", "generateForChat", "image generation needs the desktop app");
    },
    async capabilitiesList() {
      // The preview reaches no model: an honest empty list (L5 section 3.1), never an invented one.
      return [];
    },
    async capabilitiesGet(id: string) {
      throw new Unavailable("media", "capabilitiesGet", `no model with id '${id}' is reachable in the web preview`);
    },
    async voiceStatus() {
      // No microphone or speech engine in the web preview: an honest refusal, never a made-up state.
      throw new Unavailable("media", "voiceStatus", "voice input needs the desktop app");
    },
    async voiceSettingsSet() {
      throw new Unavailable("media", "voiceSettingsSet", "voice settings need the desktop app");
    },
    async voiceModelDownload() {
      throw new Unavailable("media", "voiceModelDownload", "the on-device speech model needs the desktop app");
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
    async ttsStatus() {
      // The browser preview reads aloud through the page's own speechSynthesis (src/agent/speech.ts),
      // not through this member; no system service is reachable from here.
      throw new Unavailable("media", "ttsStatus", "the system voices need the desktop app");
    },
    async speak() {
      throw new Unavailable("media", "speak", "reading aloud with the system voices needs the desktop app");
    },
    async stopSpeaking() {
      throw new Unavailable("media", "stopSpeaking", "reading aloud with the system voices needs the desktop app");
    },
    async loraLibrary() {
      // No chain reads in the web preview: an honest refusal, never an invented library.
      throw new Unavailable("media", "loraLibrary", "reading the on-chain adapter library needs the desktop app");
    },
  };
}
