// L7's agent tools (owned by L7: .agentile/v60-ownership.map). Fill this record to give the chat
// agent a tool: its def, its reviewed annotation, its run-timeline label and its handler. Core merges
// every lane's record once (src/agent/lanes/index.ts); a name must be unique across lanes and core.
// Import types only from ../toolAnnotations or ./types (no runtime import of core agent files here).
import { EMPTY_LANE_TOOLS, type LaneToolRecord } from "./types.ts";

export const L7_TOOLS: LaneToolRecord = EMPTY_LANE_TOOLS;
