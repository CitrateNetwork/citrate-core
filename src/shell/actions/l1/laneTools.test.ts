// L1 wiring of the L0 lane-tool seam (core #1344, R1): lane tools join the in-app agent's catalog
// and the turn dispatch. A lane tool whose annotation has an effect runs only after the member
// approves its card; a read runs directly; a lane handler that throws is an error result, never a
// crash of the turn; a name no lane owns is not a lane tool.
import { describe, expect, it, vi } from "vitest";
import { mergeLaneTools } from "../../../agent/lanes/index";
import type { LaneToolRecord } from "../../../agent/lanes/types";
import { agentToolCatalog, AGENT_TOOLS, selectToolSchemas } from "../../../agent/harness";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { appendReplyMedia, runLaneTool } from "./laneTools";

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

  // L1-WP28a (0.6.2 MEDIA): a lane handler can put sealed media on the reply (L5's image_generate
  // attaches the sealed copy of the image it made). Only a well-formed sealed attachment passes.
  const att = {
    id: "gen-0123456789abcdef0123456789abcdef",
    kind: "image",
    mime: "image/png",
    name: "Generated image 1024x1024.png",
    bytes: 42,
    sha256: "ab".repeat(32),
    blobId: "0123456789abcdef0123456789abcdef",
    source: "generated",
  };

  it("the handler context carries attachMedia, and a sealed attachment reaches the reply", async () => {
    const seen: unknown[] = [];
    const handle = vi.fn((n: string, _a: unknown, ctx: Readonly<Record<string, unknown>>) => {
      if (n !== "image_generate") return undefined;
      (ctx.attachMedia as (m: unknown) => void)(att);
      return Promise.resolve({ ok: true });
    });
    const tools = mergeLaneTools({ l5: lane({ image_generate: "write" }, handle) }, []);
    const out = await runLaneTool(tools, "image_generate", {}, { ask: async () => "approved", attachMedia: (m) => seen.push(m) });
    expect(out?.status).toBe("ok");
    expect(seen).toEqual([att]);
    expect(handle.mock.calls[0][2]).toMatchObject({ approved: true });
  });

  it("without attachMedia in deps the context has none (the old shape)", async () => {
    const handle = vi.fn(() => Promise.resolve("x"));
    const tools = mergeLaneTools({ l5: lane({ teach_propose: "write" }, handle) }, []);
    await runLaneTool(tools, "teach_propose", {}, { ask: async () => "approved" });
    expect(handle).toHaveBeenCalledWith("teach_propose", {}, { approved: true });
  });

  it("image, audio and video at the edges of each limit pass", async () => {
    const good = [
      att,
      { ...att, kind: "video", mime: "video/mp4" },
      { ...att, kind: "audio", mime: "audio/wav" },
      { ...att, id: "i".repeat(64), name: "n".repeat(255), mime: "m".repeat(127), bytes: 0 },
    ];
    for (const m of good) {
      const seen: unknown[] = [];
      const tools = mergeLaneTools(
        {
          l5: lane({ image_generate: "write" }, (_n, _a, ctx) => {
            (ctx.attachMedia as (x: unknown) => void)(m);
            return Promise.resolve("done");
          }),
        },
        [],
      );
      await runLaneTool(tools, "image_generate", {}, { ask: async () => "approved", attachMedia: (x) => seen.push(x) });
      expect(seen, JSON.stringify(m)).toEqual([m]);
    }
  });

  it("anything that is not a sealed attachment is refused, and the refusal reaches the handler", async () => {
    const bad = [
      null,
      { ...att, blobId: "../../etc/passwd" },
      { ...att, blobId: "0123456789ABCDEF0123456789ABCDEF" },
      { ...att, sha256: "zz" },
      { ...att, kind: "script" },
      { ...att, bytes: -1 },
      { ...att, source: "paste" },
      { ...att, name: "" },
      { ...att, name: "n".repeat(256) },
      { ...att, id: "" },
      { ...att, id: "i".repeat(65) },
      { ...att, bytes: 1.5 },
      { ...att, bytes: 2 ** 53 },
      { ...att, mime: "m".repeat(128) },
    ];
    for (const m of bad) {
      const seen: unknown[] = [];
      let thrown = "";
      const tools = mergeLaneTools(
        {
          l5: lane({ image_generate: "write" }, (_n, _a, ctx) => {
            try {
              (ctx.attachMedia as (x: unknown) => void)(m);
            } catch (e) {
              thrown = String(e);
            }
            return Promise.resolve("done");
          }),
        },
        [],
      );
      await runLaneTool(tools, "image_generate", {}, { ask: async () => "approved", attachMedia: (x) => seen.push(x) });
      expect(seen, JSON.stringify(m)).toEqual([]);
      expect(thrown).toMatch(/not a sealed media attachment/);
    }
  });
});


describe("reply media from a lane tool (L1-WP28a)", () => {
  const att = {
    id: "gen-0123456789abcdef0123456789abcdef",
    kind: "image" as const,
    mime: "image/png",
    name: "Generated image.png",
    bytes: 42,
    sha256: "ab".repeat(32),
    blobId: "0123456789abcdef0123456789abcdef",
    source: "generated" as const,
  };
  const msg = (id: string, media?: (typeof att)[]) => ({ id, who: "Agent", text: "", chips: [], streaming: true, ...(media ? { media } : {}) });

  it("appends to the reply only, once per blob, and leaves other messages alone", () => {
    const msgs = [msg("m1"), msg("m2", [{ ...att, id: "x", blobId: "f".repeat(32) }])];
    const once = appendReplyMedia(msgs, "m2", att);
    expect(once[0]).toBe(msgs[0]);
    expect(once[1].media?.map((m) => m.blobId)).toEqual(["f".repeat(32), att.blobId]);
    expect(appendReplyMedia(once, "m2", att)[1].media).toHaveLength(2);
    const first = appendReplyMedia(msgs, "m1", att);
    expect(first[0].media).toEqual([att]);
    expect(appendReplyMedia(msgs, "nope", att)).toEqual(msgs);
  });

  it("the turn's lane-tool dispatch appends to this turn's reply (tripwire)", () => {
    const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "turn.ts"), "utf8");
    const at = src.indexOf("runLaneTool(LANE_TOOLS, call.name, args, {");
    expect(at).toBeGreaterThan(0);
    const call = src.slice(at, src.indexOf("\n    });", at));
    expect(call).toContain("attachMedia: (m) =>");
    expect(call).toContain("store.setState((s) => ({ chatMsgs: appendReplyMedia(s.chatMsgs, asstId, m) }))");
  });
});
