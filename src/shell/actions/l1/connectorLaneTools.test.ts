// L1-WP26a: the built-in agent over HTTP reaches connector tools through the same core gateway
// path an ACP agent does. Two lane tools carry it: one lists what core offers, one calls a tool by
// its gateway name. Core decides, asks on its own card, audits and marks the result as outside
// content; nothing here holds a token or decides anything.
import { describe, expect, it, vi } from "vitest";
import { L1_TOOLS, CONNECTOR_CALL_TOOL, CONNECTOR_LIST_TOOL, CONNECTOR_CHAT_SESSION, runConnectorLaneTool, type ConnectorLaneIo } from "../../../agent/lanes/l1Tools";
import { mergeLaneTools } from "../../../agent/lanes/index";
import { AGENT_TOOLS } from "../../../agent/harness";
import { runLaneTool } from "./laneTools";

const entry = (name: string, description = "does a thing") => ({ name, description, inputSchema: { type: "object", properties: { q: { type: "string" } } } });
const io = (over: Partial<ConnectorLaneIo> = {}): ConnectorLaneIo => ({
  list: vi.fn(async () => [entry("github__search_issues"), entry("notion__search")]),
  call: vi.fn(async () => ({ content: [{ type: "text", text: "[outside content] 2 issues" }], isError: false })),
  ...over,
});

describe("connector tools for the built-in agent (L1-WP26a)", () => {
  it("L1 registers exactly the list tool and the call tool, each annotated and labelled", () => {
    expect(L1_TOOLS.defs.map((d) => d.function.name)).toEqual([CONNECTOR_LIST_TOOL, CONNECTOR_CALL_TOOL]);
    // Core decides each call and opens its own approval card, so the webview adds no second card;
    // what comes back is outside content.
    expect(L1_TOOLS.annotations[CONNECTOR_LIST_TOOL]).toEqual({ effect: "none", trust: "untrusted" });
    expect(L1_TOOLS.annotations[CONNECTOR_CALL_TOOL]).toEqual({ effect: "none", trust: "untrusted" });
    expect(Object.keys(L1_TOOLS.labels).sort()).toEqual([CONNECTOR_CALL_TOOL, CONNECTOR_LIST_TOOL].sort());
    // The names do not collide with a core tool.
    expect(() => mergeLaneTools({ l1: L1_TOOLS }, AGENT_TOOLS.map((t) => t.function.name))).not.toThrow();
  });

  it("the list tool answers core's list for the chat session, names and descriptions only bounded", async () => {
    const d = io({ list: vi.fn(async () => [entry("github__search_issues", "x".repeat(900)), { nonsense: true }, entry("notion__search")]) });
    const out = (await runConnectorLaneTool(CONNECTOR_LIST_TOOL, {}, d)) as { tools: { name: string; description: string }[] };
    expect(d.list).toHaveBeenCalledWith(CONNECTOR_CHAT_SESSION);
    expect(out.tools.map((t) => t.name)).toEqual(["github__search_issues", "notion__search"]);
    expect(out.tools[0].description.length).toBeLessThanOrEqual(300);
  });

  it("the call tool passes the gateway name and an arguments object to core and answers its text", async () => {
    const d = io();
    const out = await runConnectorLaneTool(CONNECTOR_CALL_TOOL, { name: "github__search_issues", arguments: { q: "open bugs" } }, d);
    expect(d.call).toHaveBeenCalledWith(CONNECTOR_CHAT_SESSION, "github__search_issues", { q: "open bugs" });
    expect(out).toEqual({ ok: true, text: "[outside content] 2 issues" });
  });

  it("a call without a gateway tool name never reaches core", async () => {
    const d = io();
    for (const bad of [{}, { name: "" }, { name: 7 }, { name: "search_issues" }, { name: "a__" + "b".repeat(200) }]) {
      const out = (await runConnectorLaneTool(CONNECTOR_CALL_TOOL, bad, d)) as { ok: boolean; text: string };
      expect(out.ok).toBe(false);
      expect(out.text).toContain(CONNECTOR_LIST_TOOL);
    }
    expect(d.call).not.toHaveBeenCalled();
  });

  it("arguments that are not an object are sent as an empty object", async () => {
    const d = io();
    await runConnectorLaneTool(CONNECTOR_CALL_TOOL, { name: "notion__search", arguments: "q=1" }, d);
    await runConnectorLaneTool(CONNECTOR_CALL_TOOL, { name: "notion__search", arguments: [1] }, d);
    expect(d.call).toHaveBeenNthCalledWith(1, CONNECTOR_CHAT_SESSION, "notion__search", {});
    expect(d.call).toHaveBeenNthCalledWith(2, CONNECTOR_CHAT_SESSION, "notion__search", {});
  });

  it("core's refusal or error result is reported as not ok, with core's words", async () => {
    const d = io({ call: vi.fn(async () => ({ content: [{ type: "text", text: "The member declined; nothing was sent." }], isError: true })) });
    const out = await runConnectorLaneTool(CONNECTOR_CALL_TOOL, { name: "github__create_issue", arguments: {} }, d);
    expect(out).toEqual({ ok: false, text: "The member declined; nothing was sent." });
  });

  it("another lane's name is not handled here", () => {
    expect(runConnectorLaneTool("image_generate", {}, io())).toBeUndefined();
    expect(L1_TOOLS.handle("image_generate", {}, {})).toBeUndefined();
  });

  it("through the turn's lane runner the call needs no webview card, and a core failure is an error result", async () => {
    const ask = vi.fn(async () => "approved");
    const tools = mergeLaneTools({ l1: { ...L1_TOOLS, handle: (n, a) => runConnectorLaneTool(n, a, io({ call: vi.fn(async () => { throw new Error("connector tools are off in this build"); }) })) } }, []);
    const out = await runLaneTool(tools, CONNECTOR_CALL_TOOL, { name: "notion__search", arguments: {} }, { ask });
    expect(ask).not.toHaveBeenCalled();
    expect(out?.status).toBe("error");
    expect(out?.result).toContain("connector tools are off in this build");
  });
});
