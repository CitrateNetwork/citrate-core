// L1 wiring of the L0 lane-tool seam (core #1344, R1): lane tools join the in-app agent's catalog
// and the turn dispatch. A lane tool whose annotation has an effect runs only after the member
// approves its card; a read runs directly; a lane handler that throws is an error result, never a
// crash of the turn; a name no lane owns is not a lane tool.
import { describe, expect, it, vi } from "vitest";
import { mergeLaneTools } from "../../../agent/lanes/index";
import type { LaneToolRecord } from "../../../agent/lanes/types";
import { agentToolCatalog, AGENT_TOOLS, selectToolSchemas } from "../../../agent/harness";
import { runLaneTool } from "./laneTools";

const def = (name: string) => ({ type: "function" as const, function: { name, description: `the ${name} tool reads vision models`, parameters: { type: "object", properties: {} } } });
function lane(names: Record<string, "none" | "write">, handle: LaneToolRecord["handle"]): LaneToolRecord {
  const ns = Object.keys(names);
  return {
    defs: ns.map(def),
    annotations: Object.fromEntries(ns.map((n) => [n, { effect: names[n], trust: "trusted" }])),
    labels: Object.fromEntries(ns.map((n) => [n, `Used ${n}`])),
    handle,
  };
}

describe("lane tools in the agent loop (L1, on the L0 seam)", () => {
  it("the catalog is the core tools followed by every lane's defs, and selection can offer a lane tool", () => {
    const names = agentToolCatalog().map((t) => t.function.name);
    expect(names.slice(0, AGENT_TOOLS.length)).toEqual(AGENT_TOOLS.map((t) => t.function.name));
    const extra = [def("vision_describe")];
    const picked = selectToolSchemas([...AGENT_TOOLS, ...extra], "describe this picture with the vision models", [], 8);
    expect(picked.map((t) => t.function.name)).toContain("vision_describe");
  });

  it("a read runs directly and its result is text for the model", async () => {
    const tools = mergeLaneTools({ l5: lane({ models_list: "none" }, (n) => (n === "models_list" ? Promise.resolve({ models: ["gemma"] }) : undefined)) }, []);
    const ask = vi.fn(async () => "approved");
    const out = await runLaneTool(tools, "models_list", {}, { ask });
    expect(out).toEqual({ status: "ok", result: JSON.stringify({ models: ["gemma"] }) });
    expect(ask).not.toHaveBeenCalled();
  });

  it("a tool with an effect asks first; declined means the handler never runs", async () => {
    const handle = vi.fn((n: string) => (n === "teach_propose" ? Promise.resolve("proposed") : undefined));
    const tools = mergeLaneTools({ l5: lane({ teach_propose: "write" }, handle) }, []);
    const declined = await runLaneTool(tools, "teach_propose", {}, { ask: async () => "declined" });
    expect(declined?.status).toBe("declined");
    expect(declined?.result).toMatch(/declined teach_propose; nothing was done/);
    expect(handle).not.toHaveBeenCalled();
    const ok = await runLaneTool(tools, "teach_propose", { a: 1 }, { ask: async () => "approved" });
    expect(ok).toEqual({ status: "ok", result: "proposed" });
    expect(handle).toHaveBeenCalledWith("teach_propose", { a: 1 }, { approved: true });
  });

  it("a handler that throws is an error result; a name no lane owns is not a lane tool", async () => {
    const tools = mergeLaneTools({ l5: lane({ models_list: "none" }, () => Promise.reject(new Error("core is not running"))) }, []);
    expect(await runLaneTool(tools, "models_list", {}, { ask: async () => "approved" })).toEqual({ status: "error", result: "models_list failed: core is not running" });
    expect(await runLaneTool(tools, "memory_search", {}, { ask: async () => "approved" })).toBeNull();
  });
});
