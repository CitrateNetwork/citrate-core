// L0 seam (R1, 2026-11-30): every lane's agent tool record, merged once. toolAnnotations.ts spreads
// the merged annotations into AGENT_TOOL_ANNOTATIONS and runTimeline.ts falls back to the merged
// labels; L1 wires the merged defs into the tool list and handle() into the turn dispatch.
import { L1_TOOLS } from "./l1Tools.ts";
import { L2_TOOLS } from "./l2Tools.ts";
import { L3_TOOLS } from "./l3Tools.ts";
import { L4_TOOLS } from "./l4Tools.ts";
import { L5_TOOLS } from "./l5Tools.ts";
import { L6_TOOLS } from "./l6Tools.ts";
import { L7_TOOLS } from "./l7Tools.ts";
import { L8_TOOLS } from "./l8Tools.ts";
import { L9_TOOLS } from "./l9Tools.ts";
import type { AgentToolDef, LaneToolCtx, LaneToolRecord } from "./types";
import type { ToolAnnotation } from "../toolAnnotations";

export const LANE_TOOL_RECORDS: Readonly<Record<string, LaneToolRecord>> = {
  l1: L1_TOOLS, l2: L2_TOOLS, l3: L3_TOOLS, l4: L4_TOOLS, l5: L5_TOOLS, l6: L6_TOOLS, l7: L7_TOOLS, l8: L8_TOOLS, l9: L9_TOOLS,
};

export interface MergedLaneTools {
  defs: AgentToolDef[];
  annotations: Record<string, ToolAnnotation>;
  labels: Record<string, string>;
  handle(name: string, args: unknown, ctx: LaneToolCtx): Promise<unknown> | undefined;
}

/** Merge lane records; throws on a name two lanes use, a name that shadows a core tool, a def
 *  without its annotation or label, or an annotation without a def. */
export function mergeLaneTools(records: Readonly<Record<string, LaneToolRecord>>, coreNames: readonly string[]): MergedLaneTools {
  const core = new Set(coreNames);
  const owner = new Map<string, string>();
  const out: MergedLaneTools = { defs: [], annotations: {}, labels: {}, handle: () => undefined };
  for (const [lane, r] of Object.entries(records)) {
    const names = new Set(r.defs.map((d) => d.function.name));
    for (const name of names) {
      if (core.has(name)) throw new Error(`lane tool ${name} (${lane}) shadows a core tool`);
      const prev = owner.get(name);
      if (prev) throw new Error(`lane tool ${name} is defined by ${prev} and ${lane}`);
      owner.set(name, lane);
      if (!Object.prototype.hasOwnProperty.call(r.annotations, name)) throw new Error(`lane tool ${name} (${lane}) has no annotation`);
      if (!Object.prototype.hasOwnProperty.call(r.labels, name)) throw new Error(`lane tool ${name} (${lane}) has no label`);
      out.annotations[name] = r.annotations[name];
      out.labels[name] = r.labels[name];
    }
    for (const n of Object.keys(r.annotations)) if (!names.has(n)) throw new Error(`lane annotation ${n} (${lane}) has no def`);
    out.defs.push(...r.defs);
  }
  out.handle = (name, args, ctx) => {
    const lane = owner.get(name);
    if (!lane) return undefined;
    return records[lane].handle(name, args, ctx);
  };
  return out;
}
