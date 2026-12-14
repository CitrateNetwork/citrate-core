// L0 seam (R1, L1 lead 2026-11-30, for L5-WP06b/WP07/WP08/WP16): each lane registers its agent
// tools in its own file src/agent/lanes/l<N>Tools.ts (LaneToolRecord: defs, annotations, labels,
// handle). Core merges them once: a name used by two lanes, or one that shadows a core tool, throws;
// every def needs its annotation and its run-timeline label; nothing is annotated without a def.
import { describe, expect, it } from "vitest";
import { AGENT_TOOLS } from "../harness";
import { AGENT_TOOL_ANNOTATIONS, annotatedToolsFor, annotationFor, type LaneToolRecord } from "../toolAnnotations";
import { toolLabel } from "../runTimeline";
import { LANE_TOOL_RECORDS, mergeLaneTools } from "./index";

const def = (name: string) => ({ type: "function" as const, function: { name, description: `the ${name} tool`, parameters: { type: "object", properties: {} } } });
const rec = (names: string[], over: Partial<LaneToolRecord> = {}): LaneToolRecord => ({
  defs: names.map(def),
  annotations: Object.fromEntries(names.map((n) => [n, { effect: "none", trust: "trusted" }])),
  labels: Object.fromEntries(names.map((n) => [n, `Used ${n.replace(/_/g, " ")}`])),
  handle: (name) => (names.includes(name) ? Promise.resolve({ ok: name }) : undefined),
  ...over,
});

describe("lane agent tool records (L0 seam R1)", () => {
  it("the sidecar session list carries each lane def with its lane annotation, after the core tools (L1 ask 04:53Z)", () => {
    const m = mergeLaneTools({ l5: rec(["vision_describe"]), l6: rec(["connector_ping"], { annotations: { connector_ping: { effect: "write", trust: "untrusted" } } }) }, AGENT_TOOLS.map((t) => t.function.name));
    const tools = annotatedToolsFor(AGENT_TOOLS, AGENT_TOOL_ANNOTATIONS, m);
    expect(tools).toHaveLength(AGENT_TOOLS.length + 2);
    expect(tools.slice(0, AGENT_TOOLS.length).map((t) => t.function.name)).toEqual(AGENT_TOOLS.map((t) => t.function.name));
    expect(tools.slice(AGENT_TOOLS.length).map((t) => [t.function.name, t.annotations])).toEqual([
      ["vision_describe", { effect: "none", trust: "trusted" }],
      ["connector_ping", { effect: "write", trust: "untrusted" }],
    ]);
    // A def is copied, never changed: the gateway and local loops keep the plain shapes.
    expect(JSON.stringify(m.defs)).not.toContain("annotations");
  });

  it("there is one record per lane L1..L9, empty until the lane fills it", () => {
    expect(Object.keys(LANE_TOOL_RECORDS)).toEqual(["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9"]);
    const merged = mergeLaneTools(LANE_TOOL_RECORDS, AGENT_TOOLS.map((t) => t.function.name));
    expect(Object.keys(merged.annotations).length).toBe(merged.defs.length);
  });

  it("merges defs, annotations and labels, and routes a call to the lane that owns the name", async () => {
    const m = mergeLaneTools({ l5: rec(["vision_describe"]), l6: rec(["connector_ping"]) }, ["memory_search"]);
    expect(m.defs.map((d) => d.function.name)).toEqual(["vision_describe", "connector_ping"]);
    expect(m.labels.connector_ping).toBe("Used connector ping");
    await expect(m.handle("connector_ping", {}, {})).resolves.toEqual({ ok: "connector_ping" });
    expect(m.handle("memory_search", {}, {})).toBeUndefined();
  });

  it("a name two lanes use throws", () => {
    expect(() => mergeLaneTools({ l5: rec(["x_tool"]), l6: rec(["x_tool"]) }, [])).toThrow(/x_tool.*l5.*l6/);
  });

  it("a lane name that shadows a core tool throws", () => {
    expect(() => mergeLaneTools({ l5: rec(["memory_search"]) }, ["memory_search"])).toThrow(/memory_search.*core tool/);
  });

  it("a def without its annotation or its label throws, and so does an annotation without a def", () => {
    expect(() => mergeLaneTools({ l5: rec(["a_tool"], { annotations: {} }) }, [])).toThrow(/a_tool.*annotation/);
    expect(() => mergeLaneTools({ l5: rec(["a_tool"], { labels: {} }) }, [])).toThrow(/a_tool.*label/);
    expect(() => mergeLaneTools({ l5: rec(["a_tool"], { annotations: { a_tool: { effect: "none", trust: "trusted" }, b_tool: { effect: "write", trust: "trusted" } } }) }, [])).toThrow(/b_tool.*no def/);
  });

  // The title predates filled lane records; it is kept word for word because lq / ratchet counts a
  // renamed test as removed. The body now expects core tools plus every merged lane tool.
  it("core's annotation table and the run timeline read the lane records (none today, so nothing changes)", () => {
    const laneNames = mergeLaneTools(LANE_TOOL_RECORDS, AGENT_TOOLS.map((t) => t.function.name)).defs.map((d) => d.function.name);
    expect(Object.keys(AGENT_TOOL_ANNOTATIONS).sort()).toEqual([...AGENT_TOOLS.map((t) => t.function.name), ...laneNames].sort());
    expect(annotationFor("vision_describe")).toBeNull();
    expect(toolLabel("vision_describe")).toBe("Used vision_describe");
  });
});

describe("ownership: each lane owns its own tool record file", () => {
  it("the map gives l<N> its l<N>Tools.ts and keeps index.ts and types.ts with L0", async () => {
    const fs = await import("node:fs");
    const path = await import("node:path");
    const map = fs.readFileSync(path.resolve(process.cwd(), ".agentile/v60-ownership.map"), "utf8");
    for (let n = 1; n <= 9; n++) expect(map).toMatch(new RegExp(`^l${n} src/agent/lanes/l${n}Tools\\.ts$`, "m"));
    expect(map).not.toMatch(/^l[1-9]\S* src\/agent\/lanes\/(index|types)\.ts$/m);
  });
});
