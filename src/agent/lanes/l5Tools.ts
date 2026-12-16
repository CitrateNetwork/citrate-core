// L5's agent tools (owned by L5: .agentile/v60-ownership.map). Fill this record to give the chat
// agent a tool: its def, its reviewed annotation, its run-timeline label and its handler. Core merges
// every lane's record once (src/agent/lanes/index.ts); a name must be unique across lanes and core.
// Import types only from ../toolAnnotations or ./types (no runtime import of core agent files here).
import type { LaneToolRecord } from "./types.ts";
// Explicit .ts: the eval CLIs load the agent tool list under plain Node (src/agent/eval/cliLoad).
import { IMAGE_GENERATE_DEF, IMAGE_TOOL, runImageGenerate } from "../../models/imageTool.ts";

export const L5_TOOLS: LaneToolRecord = {
  defs: [IMAGE_GENERATE_DEF],
  annotations: {
    // L5-WP08: writes one new file into a member-granted folder; on a provider route it spends
    // on the member's key. Output is core-composed (route, host, cost line, numeric usage only).
    [IMAGE_TOOL]: { effect: "spend", trust: "trusted" },
  },
  labels: {
    [IMAGE_TOOL]: "Made an image",
  },
  handle(name, args, ctx) {
    if (name !== IMAGE_TOOL) return undefined;
    // L5-WP08n: the turn loop's way to put media on the reply (L1), when it offers one.
    const attach = typeof ctx?.attachMedia === "function" ? (ctx.attachMedia as (m: unknown) => void) : undefined;
    // The bridge is loaded only when the tool runs, so plain-Node loaders of the tool list never
    // pull in the app's bridge.
    return import("../../bridge").then(({ bridge }) =>
      runImageGenerate(args, {
        options: () => bridge.media.imageOptions(),
        consent: (providerId, prompt) => bridge.media.imageConsent(providerId, prompt),
        generate: (req) => bridge.media.generateForChat(req),
        ...(attach ? { attachMedia: attach } : {}),
      }),
    );
  },
};
