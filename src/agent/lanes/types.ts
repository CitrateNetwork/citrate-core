// L0 seam (R1, 2026-11-30): the shape of one lane's agent tools. Lane files import these TYPES only
// (import type), so src/agent/toolAnnotations.ts can import the lane records without a cycle.
import type { ToolAnnotation } from "../toolAnnotations";

/** An OpenAI-style function tool, as AGENT_TOOLS holds them (harness.ts). */
export interface AgentToolDef {
  type: "function";
  function: { name: string; description: string; parameters: Record<string, unknown> };
}

/** What a lane handler receives from the turn loop (L1's turn.ts). Fields are named by L1 when it
 *  wires the dispatch; a handler reads only what it needs and treats the rest as absent. */
export type LaneToolCtx = Readonly<Record<string, unknown>>;

export interface LaneToolRecord {
  defs: AgentToolDef[];
  /** One reviewed annotation per def (effect + trust), like AGENT_TOOL_ANNOTATIONS. */
  annotations: Record<string, ToolAnnotation>;
  /** The run-timeline row text per def, like runTimeline's TOOL_WORDS. */
  labels: Record<string, string>;
  /** The result for a name this lane owns; undefined for any other name. */
  handle(name: string, args: unknown, ctx: LaneToolCtx): Promise<unknown> | undefined;
}

export const EMPTY_LANE_TOOLS: LaneToolRecord = Object.freeze({
  defs: [],
  annotations: {},
  labels: {},
  handle: () => undefined,
}) as LaneToolRecord;
