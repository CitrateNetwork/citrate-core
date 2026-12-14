// L1: the turn dispatch for lane agent tools (the L0 seam src/agent/lanes, core #1344, R1).
//
// A lane tool runs through its lane's own handler. One rule holds for every lane, so no lane can
// skip it: a tool whose reviewed annotation has an effect (write, spend, sign) runs only after the
// member approves its card, and the handler is told so (`approved: true`); a read runs directly.
// A handler that throws gives an error result for the model; the turn goes on. A handler that
// needs its own ceremony (a signature) asks inside it as well; this card is the gate in front.
import type { MergedLaneTools } from "../../../agent/lanes/index";

export interface LaneToolDeps {
  /** The member's decision on the tool's approval card: "approved", "declined" or "expired". */
  ask: () => Promise<string>;
}

export interface LaneToolOutcome {
  status: string;
  result: string;
}

/** Run lane tool `name`, or null when no lane owns it. */
export async function runLaneTool(tools: MergedLaneTools, name: string, args: unknown, deps: LaneToolDeps): Promise<LaneToolOutcome | null> {
  if (!tools.defs.some((d) => d.function.name === name)) return null;
  const effect = tools.annotations[name]?.effect ?? "write";
  const gated = effect !== "none";
  if (gated) {
    const r = await deps.ask();
    if (r !== "approved") {
      return {
        status: r === "expired" ? "expired" : "declined",
        result: r === "expired" ? `The approval for ${name} expired; nothing was done.` : `The member declined ${name}; nothing was done.`,
      };
    }
  }
  try {
    const out = await tools.handle(name, args, gated ? { approved: true } : {});
    return { status: "ok", result: typeof out === "string" ? out : JSON.stringify(out ?? null) };
  } catch (e) {
    return { status: "error", result: `${name} failed: ${e instanceof Error ? e.message : String(e)}` };
  }
}
