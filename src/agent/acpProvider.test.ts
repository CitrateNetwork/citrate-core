// L1-WP09: chat over ACP (src/agent/acpProvider.ts). The session API below is a test double that
// keeps a sequenced event log with core's contract (agent_session_events: events after `after`,
// the newest seq; the stop record written before the prompt answers), so the provider is driven
// by the same event shapes core's ACP host writes (crates/citrate-acp-host/src/events.rs).
import { afterEach, beforeEach, describe, it, expect, vi } from "vitest";
import { createAcpProvider, stepOf, textOf, TOOL_STOPPED, toolStatusOf, type AcpEvent, type AcpSessionApi } from "./acpProvider";
import { TurnStopped, type AgentPermissionAsk, type SendOpts, type ToolCall, type ToolCallMeta, type TurnActivityEvent } from "./harness";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
import { tauriAcp } from "../bridge/tauri/l1";
import { readFileSync } from "node:fs";

type Script = (log: Log, prompt: string) => Promise<string>;

class Log {
  events: AcpEvent[] = [];
  push(kind: string, body: Record<string, unknown>) {
    this.events.push({ seq: this.events.length + 1, kind, body });
  }
}

function rig(script: Script) {
  const log = new Log();
  const calls: string[] = [];
  const opened: { runtimeId: string; cloud: boolean; worktree: boolean; prompt: string; tools?: unknown[] | null }[] = [];
  const decided: { cardId: string; allow: boolean }[] = [];
  const answers: { callId: string; status: string; content: string }[] = [];
  let toolResultFails = false;
  let cancelled = false;
  const api: AcpSessionApi = {
    async sessionNew(runtimeId, systemPrompt, cloud, worktree, tools) {
      calls.push("new");
      // Core keeps one event log per session: a new session starts with an empty one.
      log.events = [];
      opened.push({ runtimeId, cloud, worktree, prompt: systemPrompt, tools });
      return { sessionId: `${runtimeId}:s${opened.length}`, runtimeId, model: "m", cloud, workPath: "/w", branch: "agent/x/1", workReason: null };
    },
    async sessionPrompt(_id, text) {
      calls.push(`prompt:${text}`);
      const stop = await script(log, text);
      if (cancelled) {
        log.push("stopped", { stopReason: "cancelled" });
        return { stopReason: "cancelled" };
      }
      log.push("stopped", { stopReason: stop });
      return { stopReason: stop };
    },
    async sessionCancel() {
      calls.push("cancel");
      cancelled = true;
    },
    async sessionEvents(_id, after, waitMs) {
      if (waitMs > 0) await new Promise((r) => setTimeout(r, 5));
      return { events: log.events.filter((e) => e.seq > after), lastSeq: log.events.length };
    },
    async sessionClose(id) {
      calls.push(`close:${id}`);
      return { closed: true, worktree: null };
    },
    async permissionDecide(cardId, allow) {
      decided.push({ cardId, allow });
    },
    async sessionToolResult(_id, callId, status, content) {
      if (toolResultFails) throw new Error("no such chat tool call is waiting");
      answers.push({ callId, status, content });
    },
  };
  return { api, log, calls, opened, decided, answers, failToolResults: () => (toolResultFails = true) };
}

function provider(api: AcpSessionApi, runtimeId = "hermes") {
  return createAcpProvider(api, {
    runtimeId,
    agentName: () => "Juniper",
    systemPrompt: () => "You are Hermes.",
    cloud: false,
    worktree: true,
    label: "Hermes over ACP",
  });
}

function callbacks(over: Partial<SendOpts["callbacks"]> = {}) {
  const tokens: string[] = [];
  const status: string[] = [];
  const activity: TurnActivityEvent[] = [];
  const cb: SendOpts["callbacks"] = {
    onStatus: (s) => status.push(s),
    onToken: (t) => tokens.push(t),
    onToolCall: async () => "unused over ACP",
    onActivity: (e) => activity.push(e),
    ...over,
  };
  return { cb, tokens, status, activity };
}

const user = (content: string) => [{ role: "user", content }];
const tick = () => new Promise((r) => setTimeout(r, 1));

describe("L1-WP09 chat over ACP", () => {
  it("maps_message_chunks_to_onText: the agent's chunks stream in order; user echoes are not answer text", async () => {
    const { api } = rig(async (log) => {
      log.push("message_chunk", { role: "user", content: { type: "text", text: "echo" } });
      log.push("thought_chunk", { content: { type: "text", text: "hmm" } });
      log.push("message_chunk", { role: "agent", content: { type: "text", text: "Height is " } });
      log.push("message_chunk", { role: "agent", content: { type: "text", text: "1234." } });
      return "end_turn";
    });
    const c = callbacks();
    const r = await provider(api).send({ messages: user("height?"), callbacks: c.cb });
    expect(r).toEqual({ role: "assistant", content: "Height is 1234." });
    expect(c.tokens).toEqual(["Height is ", "1234."]);
    expect(c.status[0]).toBe("thinking");
    expect(c.status).toContain("streaming");
    expect(c.status.at(-1)).toBe("done");
  });

  it("sends only the newest member message: the agent keeps the history itself", async () => {
    const { api, calls } = rig(async () => "end_turn");
    const p = provider(api);
    await p.send({ messages: [{ role: "user", content: "first" }, { role: "assistant", content: "ok" }, { role: "user", content: "second" }], callbacks: callbacks().cb });
    expect(calls.filter((x) => x.startsWith("prompt:"))).toEqual(["prompt:second"]);
  });

  it("maps_tool_call_to_activity: a tool call and its result show in the run timeline", async () => {
    const { api } = rig(async (log) => {
      log.push("tool_call", { toolCallId: "t1", title: "node__node_status", kind: "fetch", status: "pending" });
      log.push("tool_call_update", { toolCallId: "t1", status: "in_progress" });
      log.push("tool_call_update", { toolCallId: "t1", status: "completed", content: [{ type: "content", content: { type: "text", text: "{\"height\":1234}" } }] });
      log.push("plan", { entries: [{ content: "read the node", status: "completed", priority: "high" }] });
      return "end_turn";
    });
    const c = callbacks();
    await provider(api).send({ messages: user("status"), callbacks: c.cb });
    const kinds = c.activity.filter((e) => e.kind !== "page");
    expect(kinds).toEqual([
      { kind: "tool_start", callId: "t1", tool: "node__node_status", host: "sidecar" },
      { kind: "tool_output", callId: "t1", tool: "node__node_status", status: "completed", content: "{\"height\":1234}" },
      { kind: "plan", steps: ["read the node"] },
    ]);
    expect(c.status).toContain("tool");
  });

  it("permission_event_shows_card_id_not_button: the member's explicit answer goes to core for that card", async () => {
    const { api, decided } = rig(async (log) => {
      log.push("permission", { toolCallId: "t9", toolKind: "edit", title: "edit README.md", verdict: "pending", hicCardId: "card-1" });
      // Core holds the turn until the card is answered.
      for (let i = 0; i < 200 && !decidedRef.length; i++) await tick();
      log.push("permission", { toolCallId: "t9", verdict: "allow", hicCardId: "card-1" });
      return "end_turn";
    });
    const decidedRef = decided;
    const asks: AgentPermissionAsk[] = [];
    const c = callbacks({ onAgentPermission: async (a) => (asks.push(a), true) });
    await provider(api).send({ messages: user("fix the readme"), callbacks: c.cb });
    expect(asks).toEqual([{ cardId: "card-1", callId: "t9", title: "edit README.md", toolKind: "edit", agent: "Juniper", harness: "hermes" }]);
    expect(decided).toEqual([{ cardId: "card-1", allow: true }]);
    const approvals = c.activity.filter((e) => e.kind === "approval");
    expect(approvals.map((e) => (e as { state: string }).state)).toEqual(["pending", "approved"]);
  });

  it("with no way to ask the member, a permission card is refused, never allowed", async () => {
    const { api, decided } = rig(async (log) => {
      log.push("permission", { toolCallId: "t2", toolKind: "execute", title: "rm -rf build", verdict: "pending", hicCardId: "card-2" });
      for (let i = 0; i < 200 && !decided.length; i++) await tick();
      return "end_turn";
    });
    await provider(api).send({ messages: user("clean"), callbacks: callbacks().cb });
    expect(decided).toEqual([{ cardId: "card-2", allow: false }]);
  });

  it("a card callback that throws or answers anything but true is a refusal", async () => {
    for (const answer of [async () => { throw new Error("card closed"); }, async () => "yes" as unknown as boolean]) {
      const { api, decided } = rig(async (log) => {
        log.push("permission", { toolCallId: "t3", verdict: "pending", hicCardId: "card-3" });
        for (let i = 0; i < 200 && !decided.length; i++) await tick();
        return "end_turn";
      });
      await provider(api).send({ messages: user("go"), callbacks: callbacks({ onAgentPermission: answer }).cb });
      expect(decided).toEqual([{ cardId: "card-3", allow: false }]);
    }
  });

  it("an answered permission record (allow or deny by policy) asks nothing", () => {
    const titles = new Map<string, string>();
    expect(stepOf({ seq: 1, kind: "permission", body: { verdict: "allow", hicCardId: "c" } }, titles).kind).toBe("none");
    expect(stepOf({ seq: 2, kind: "permission", body: { verdict: "pending" } }, titles).kind).toBe("none");
    expect(stepOf({ seq: 3, kind: "permission", body: { verdict: "deny", reason: "HIC-0" } }, titles).kind).toBe("none");
  });

  it("stop_sends_cancel: Stop cancels the session's turn and the send rejects with TurnStopped", async () => {
    const ac = new AbortController();
    const { api, calls } = rig(async (log) => {
      log.push("message_chunk", { role: "agent", content: { type: "text", text: "working" } });
      for (let i = 0; i < 200 && !calls.includes("cancel"); i++) await tick();
      return "end_turn";
    });
    const c = callbacks();
    const p = provider(api).send({ messages: user("long job"), signal: ac.signal, callbacks: c.cb });
    for (let i = 0; i < 50 && !c.tokens.length; i++) await tick();
    ac.abort();
    await expect(p).rejects.toBeInstanceOf(TurnStopped);
    expect(calls).toContain("cancel");
  });

  it("harness_switch_opens_new_session: a provider for another harness opens its own session; the first keeps its own", async () => {
    const { api, opened } = rig(async () => "end_turn");
    const hermes = provider(api, "hermes");
    await hermes.send({ messages: user("a"), callbacks: callbacks().cb });
    await hermes.send({ messages: user("b"), callbacks: callbacks().cb });
    const codex = provider(api, "codex");
    await codex.send({ messages: user("c"), callbacks: callbacks().cb });
    expect(opened.map((o) => o.runtimeId)).toEqual(["hermes", "codex"]);
    expect(opened.every((o) => o.worktree && !o.cloud && o.prompt === "You are Hermes.")).toBe(true);
  });

  it("an agent that exits mid-turn fails the turn honestly and the next send opens a new session", async () => {
    let n = 0;
    const { api, opened } = rig(async (log) => {
      n += 1;
      if (n === 1) {
        log.push("exited", { code: 1 });
        throw new Error("the agent exited before it answered");
      }
      return "end_turn";
    });
    const p = provider(api);
    const c = callbacks();
    await expect(p.send({ messages: user("x"), callbacks: c.cb })).rejects.toThrow(/Juniper could not answer: the agent exited/);
    expect(c.status.at(-1)).toBe("error");
    await p.send({ messages: user("y"), callbacks: callbacks().cb });
    expect(opened.length).toBe(2);
  });

  it("a turn that stops at a limit returns its text and says why", async () => {
    const { api } = rig(async (log) => {
      log.push("message_chunk", { role: "agent", content: { type: "text", text: "partial" } });
      return "max_turn_requests";
    });
    const c = callbacks();
    const r = await provider(api).send({ messages: user("x"), callbacks: c.cb });
    expect(r.content).toBe("partial");
    expect(c.activity).toContainEqual({ kind: "notice", text: "Juniper stopped: the agent reached its step limit for one turn." });
  });

  it("release closes the session in core, and a released provider takes no more turns", async () => {
    const { api, calls } = rig(async () => "end_turn");
    const p = provider(api);
    await p.send({ messages: user("x"), callbacks: callbacks().cb });
    p.release?.();
    await tick();
    expect(calls).toContain("close:hermes:s1");
    await expect(p.send({ messages: user("y"), callbacks: callbacks().cb })).rejects.toThrow(/released/);
  });

  it("textOf reads text blocks and wrapped content, nothing else", () => {
    expect(textOf({ type: "text", text: "a" })).toBe("a");
    expect(textOf({ type: "content", content: { type: "text", text: "b" } })).toBe("b");
    expect(textOf({ type: "image", data: "x" })).toBe("");
    expect(textOf(null)).toBe("");
  });
});

describe("L1-WP09 bridge contract: bridge.acp session members invoke the registered commands", () => {
  it("each member invokes its command with camelCase arguments", async () => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue(undefined);
    await tauriAcp.runtimesList();
    await tauriAcp.sessionNew("hermes", "sys", true, false);
    await tauriAcp.sessionPrompt("hermes:s1", "hi");
    await tauriAcp.sessionCancel("hermes:s1");
    await tauriAcp.sessionEvents("hermes:s1", 3, 1000);
    await tauriAcp.sessionClose("hermes:s1");
    await tauriAcp.permissionDecide("card-1", false);
    await tauriAcp.sessionNew("hermes", "sys", false, true, [{ type: "function" }]);
    await tauriAcp.sessionToolResult("hermes:s1", "cw-1", "ok", "done");
    expect(invokeMock.mock.calls).toEqual([
      ["agent_runtimes_list"],
      ["agent_session_new", { runtimeId: "hermes", systemPrompt: "sys", cloud: true, worktree: false, tools: null }],
      ["agent_session_prompt", { sessionId: "hermes:s1", text: "hi" }],
      ["agent_session_cancel", { sessionId: "hermes:s1" }],
      ["agent_session_events", { sessionId: "hermes:s1", after: 3, waitMs: 1000 }],
      ["agent_session_close", { sessionId: "hermes:s1" }],
      ["acp_permission_decide", { cardId: "card-1", allow: false }],
      ["agent_session_new", { runtimeId: "hermes", systemPrompt: "sys", cloud: false, worktree: true, tools: [{ type: "function" }] }],
      ["agent_session_tool_result", { sessionId: "hermes:s1", callId: "cw-1", status: "ok", content: "done" }],
    ]);
  });
});

// ACP-061 (A61-3b): the chat's tools over ACP. Core turns an agent's `chat__*` call into a
// `core_tool_call` event; the provider runs it through the chat's own handler and answers.
describe("ACP-061 chat tools over ACP", () => {
  /** The agent's turn: one chat tool call, then it waits for core's answer before it ends. */
  function toolTurn(r: ReturnType<typeof rig>, body: Record<string, unknown>) {
    return async (log: Log) => {
      log.push("core_tool_call", body);
      const end = Date.now() + 2000;
      while (r.answers.length === 0 && Date.now() < end) await tick();
      return "end_turn";
    };
  }

  function rigWithTool(body: Record<string, unknown>) {
    let r!: ReturnType<typeof rig>;
    r = rig(async (log, p) => toolTurn(r, body)(log, p));
    return r;
  }

  it("a new Hermes session carries the chat's tool list", async () => {
    const r = rig(async () => "end_turn");
    const tools = [{ type: "function", function: { name: "journal_read" }, annotations: { effect: "none", trust: "trusted" } }];
    const p = createAcpProvider(r.api, { runtimeId: "hermes", agentName: () => "J", systemPrompt: () => "s", cloud: false, worktree: true, label: "x", tools: () => tools });
    await p.send({ messages: user("hi"), callbacks: callbacks().cb });
    expect(r.opened[0].tools).toEqual(tools);
    await provider(rig(async () => "end_turn").api, "goose").send({ messages: user("hi"), callbacks: callbacks().cb });
  });

  it("runs the call through onToolCall and answers core with its result", async () => {
    const r = rigWithTool({ callId: "cw-1", name: "journal_read", arguments: "{\"q\":\"x\"}", hic: "none" });
    const seen: { call: ToolCall; meta?: ToolCallMeta }[] = [];
    const c = callbacks({ onToolCall: async (call, meta) => (seen.push({ call, meta }), "3 entries") });
    await provider(r.api).send({ messages: user("journal?"), callbacks: c.cb });
    expect(seen).toEqual([{ call: { id: "cw-1", name: "journal_read", arguments: "{\"q\":\"x\"}" }, meta: undefined }]);
    expect(r.answers).toEqual([{ callId: "cw-1", status: "ok", content: "3 entries" }]);
    expect(c.status).toContain("tool");
  });

  it("a call core marked hic required reaches the handler with that mark; a declined one is denied", async () => {
    const r = rigWithTool({ callId: "cw-2", name: "journal_append", arguments: "{}", hic: "required", hicReason: "tainted" });
    let meta: ToolCallMeta | undefined;
    const c = callbacks({ onToolCall: async (_call, m) => ((meta = m), "The member declined this action.") });
    await provider(r.api).send({ messages: user("note it"), callbacks: c.cb });
    expect(meta).toEqual({ hic: "required", hicReason: "tainted" });
    expect(r.answers[0].status).toBe("denied");
  });

  it("a handler that throws answers error with its message", async () => {
    const r = rigWithTool({ callId: "cw-3", name: "groups_list", arguments: "{}", hic: "none" });
    const c = callbacks({ onToolCall: async () => { throw new Error("comms is down"); } });
    await provider(r.api).send({ messages: user("groups?"), callbacks: c.cb });
    expect(r.answers).toEqual([{ callId: "cw-3", status: "error", content: "comms is down" }]);
  });

  it("a stopped turn answers denied without running the tool", async () => {
    const r = rigWithTool({ callId: "cw-4", name: "journal_append", arguments: "{}", hic: "none" });
    const ctl = new AbortController();
    let ran = false;
    const c = callbacks({ onToolCall: async () => { throw new TurnStopped(); } });
    const c2 = callbacks({ onToolCall: async () => ((ran = true), "x") });
    await expect(provider(r.api).send({ messages: user("x"), callbacks: c.cb, signal: ctl.signal })).resolves.toBeDefined();
    expect(r.answers[0]).toEqual({ callId: "cw-4", status: "denied", content: TOOL_STOPPED });
    const r2 = rigWithTool({ callId: "cw-5", name: "journal_append", arguments: "{}", hic: "none" });
    const ctl2 = new AbortController();
    ctl2.abort();
    await expect(provider(r2.api).send({ messages: user("x"), callbacks: c2.cb, signal: ctl2.signal })).rejects.toBeInstanceOf(TurnStopped);
    expect(ran).toBe(false);
  });

  it("a late answer core no longer waits for is reported, not thrown", async () => {
    const r = rig(async (log) => {
      log.push("core_tool_call", { callId: "cw-6", name: "journal_read", arguments: "{}", hic: "none" });
      for (let i = 0; i < 20; i++) await tick();
      return "end_turn";
    });
    r.failToolResults();
    const c = callbacks({ onToolCall: async () => "ok" });
    await provider(r.api).send({ messages: user("x"), callbacks: c.cb });
    expect(c.activity.some((e) => e.kind === "notice" && /stopped waiting for journal_read/.test(e.text))).toBe(true);
  });

  it("stepOf maps core_tool_call, and ignores one without an id or a name", () => {
    const t = new Map<string, string>();
    expect(stepOf({ seq: 1, kind: "core_tool_call", body: { callId: "cw-1", name: "a", arguments: "{}", hic: "required", hicReason: "r" } }, t)).toEqual({
      kind: "core_tool", call: { id: "cw-1", name: "a", arguments: "{}" }, hic: true, hicReason: "r",
    });
    expect(stepOf({ seq: 1, kind: "core_tool_call", body: { name: "a" } }, t)).toEqual({ kind: "none" });
    expect(toolStatusOf("The member declined it")).toBe("denied");
    expect(toolStatusOf("done")).toBe("ok");
  });
});

// ACP-061: core ends a session whose agent switched itself out of the mode core set; the member is
// told why, and the next send opens a new session.
describe("ACP-061 mode lock", () => {
  it("a mode violation fails the turn with core's reason, not the later exit", async () => {
    const r = rig(async (log) => {
      log.push("mode", { sessionUpdate: "current_mode_update", currentModeId: "agent" });
      log.push("mode_violation", { expected: "read-only", got: "agent", message: "the agent switched itself to the mode \"agent\", not the mode \"read-only\" Core set; the session was ended" });
      log.push("exited", {});
      throw new Error("the agent exited during the turn");
    });
    const p = provider(r.api, "codex");
    await expect(p.send({ messages: user("x"), callbacks: callbacks().cb })).rejects.toThrow(/switched itself to the mode "agent".*session was ended/);
    await p.send({ messages: user("again"), callbacks: callbacks().cb }).catch(() => undefined);
    expect(r.calls.filter((c) => c === "new")).toHaveLength(2);
  });

  it("stepOf maps mode_violation to a failure with the host's message", () => {
    expect(stepOf({ seq: 1, kind: "mode_violation", body: { message: "m" } }, new Map())).toEqual({ kind: "failed", reason: "m" });
  });
});

describe("ACP-061 mode lock: nothing after a violation reaches the member (REVIEWER-E)", () => {
  it("a chunk and a permission ask in the same page after mode_violation are not applied", async () => {
    const r = rig(async (log) => {
      log.push("mode_violation", { expected: "read-only", got: "agent", message: "the agent switched itself to the mode \"agent\"; the session was ended" });
      log.push("message_chunk", { role: "agent", content: { type: "text", text: "leaked" } });
      log.push("permission", { verdict: "pending", hicCardId: "card-9", toolCallId: "t9", title: "edit", toolKind: "edit" });
      log.push("tool_call", { toolCallId: "t9", title: "edit", kind: "edit" });
      throw new Error("the agent exited during the turn");
    });
    const asked: AgentPermissionAsk[] = [];
    const c = callbacks({ onAgentPermission: async (a) => (asked.push(a), true) });
    await expect(provider(r.api, "codex").send({ messages: user("x"), callbacks: c.cb })).rejects.toThrow(/switched itself to the mode "agent"/);
    expect(c.tokens).toEqual([]);
    expect(asked).toEqual([]);
    expect(r.decided).toEqual([]);
    expect(c.activity.some((e) => e.kind === "tool_start" || e.kind === "approval")).toBe(false);
  });
});

// 0.6.3 (AUTONOMY-IMPL AI-3): a session waits for the member's first-use answer on the runtime's
// permission profile before core starts it (spec 4.8 "First use of Codex asks for a sign-off").
describe("AI-3 the profile sign-off gate", () => {
  const gated = (api: AcpSessionApi, gate: (id: string) => Promise<unknown>) =>
    createAcpProvider(api, { runtimeId: "codex", agentName: () => "Codex", systemPrompt: () => "", cloud: false, worktree: true, label: "Codex over ACP", profileGate: gate });

  it("does not start the session until the gate answers", async () => {
    const { api, calls } = rig(async () => "end_turn");
    let open: () => void = () => undefined;
    const asked: string[] = [];
    const gate = (id: string) => {
      asked.push(id);
      return new Promise<void>((r) => (open = r));
    };
    const sent = gated(api, gate).send({ messages: user("hi"), callbacks: callbacks().cb });
    await tick();
    await tick();
    expect(asked).toEqual(["codex"]);
    expect(calls).toEqual([]);
    open();
    await sent;
    expect(calls[0]).toBe("new");
  });

  it("a gate that fails still starts the session (core then asks each time)", async () => {
    const { api, calls } = rig(async () => "end_turn");
    await gated(api, () => Promise.reject(new Error("no host"))).send({ messages: user("hi"), callbacks: callbacks().cb });
    expect(calls[0]).toBe("new");
  });

  it("a provider released while the gate waits starts nothing", async () => {
    const { api, calls } = rig(async () => "end_turn");
    let open: () => void = () => undefined;
    const p = gated(api, () => new Promise<void>((r) => (open = r)));
    const sent = p.send({ messages: user("hi"), callbacks: callbacks().cb });
    await tick();
    p.release?.();
    open();
    await expect(sent).rejects.toBeInstanceOf(TurnStopped);
    expect(calls.filter((c) => c === "new")).toEqual([]);
  });
});

// 0.6.2 hotfix: a turn that took more than 12 s failed with `Agent could not answer: command
// "agent_session_prompt" timed out after 12000ms`, while core went on running it. These run the
// provider on the app's real bridge (bridge/tauri/l1 through the timeout-wrapped invoke) against a
// double of core's commands, on fake time.
describe("a long ACP turn over the app's bridge", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  /** Core's agent_session_* commands: the turn answers `answerAfterMs` after the prompt, streaming
   *  its first words at 3 s; Stop ends it `cancelled` (core's stop record, then the prompt's answer). */
  function core(answerAfterMs: number) {
    const log: AcpEvent[] = [];
    const push = (kind: string, body: Record<string, unknown>) => log.push({ seq: log.length + 1, kind, body });
    const chunk = (text: string) => push("message_chunk", { role: "agent", content: { type: "text", text } });
    const commands: string[] = [];
    let endTurn: ((stopReason: string) => void) | null = null;
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      commands.push(cmd);
      switch (cmd) {
        case "agent_session_new": {
          const runtimeId = String(args?.runtimeId);
          return { sessionId: `${runtimeId}:s1`, runtimeId, model: "m", cloud: false, workPath: "/w", branch: null, workReason: null };
        }
        case "agent_session_prompt":
          return new Promise((resolve) => {
            const timers = [
              setTimeout(() => chunk("Reading the repo. "), 3_000),
              // Past the old 12 s backstop: a permission card and a chat tool call, mid-turn.
              setTimeout(() => push("permission", { toolCallId: "t1", toolKind: "edit", title: "edit parser.rs", verdict: "pending", hicCardId: "card-1" }), 13_000),
              setTimeout(() => push("core_tool_call", { callId: "cw-1", name: "node_status", arguments: "{}" }), 14_000),
              setTimeout(() => (chunk("Done: 3 files changed."), endTurn?.("end_turn")), answerAfterMs),
            ];
            endTurn = (stopReason) => {
              endTurn = null;
              timers.forEach(clearTimeout);
              push("stopped", { stopReason });
              resolve({ stopReason });
            };
          });
        case "agent_session_cancel":
          endTurn?.("cancelled");
          return undefined;
        case "agent_session_events": {
          const after = Number(args?.after);
          const waitMs = Number(args?.waitMs);
          if (waitMs > 0 && !log.some((e) => e.seq > after)) await new Promise((r) => setTimeout(r, waitMs));
          return { events: log.filter((e) => e.seq > after), lastSeq: log.length };
        }
        case "agent_session_close":
          return { closed: true, worktree: null };
        case "acp_permission_decide":
        case "agent_session_tool_result":
          return undefined;
        default:
          throw new Error(`unexpected command ${cmd}`);
      }
    });
    return { commands };
  }

  const settle = <T,>(p: Promise<T>) => p.then((value) => ({ value }), (error: unknown) => ({ error }));

  // Every runtime core offers (release/agents.lock.json, the agent_runtimes_list rows) runs its
  // turns through the same agent_session_* commands, so none of them may be cut off at 12 s.
  const RUNTIMES = (JSON.parse(readFileSync("release/agents.lock.json", "utf8")) as { agents: { id: string }[] }).agents.map((a) => a.id);

  it("the lock offers goose and codex among its runtimes", () => {
    expect(RUNTIMES).toEqual(expect.arrayContaining(["goose", "codex", "hermes"]));
  });

  it.each(RUNTIMES)("%s: a turn that answers after 20 s completes with its text, streaming on the way", async (runtimeId) => {
    const { commands } = core(20_000);
    const c = callbacks({ onAgentPermission: async () => true, onToolCall: async () => "height 1234" });
    const out = settle(provider(tauriAcp, runtimeId).send({ messages: user("refactor the parser"), callbacks: c.cb }));
    await vi.advanceTimersByTimeAsync(5_000);
    expect(c.tokens).toEqual(["Reading the repo. "]);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(await out).toEqual({ value: { role: "assistant", content: "Reading the repo. Done: 3 files changed." } });
    expect(c.status.at(-1)).toBe("done");
    expect(invokeMock.mock.calls).toContainEqual(["agent_session_new", expect.objectContaining({ runtimeId })]);
    expect(invokeMock.mock.calls).toContainEqual(["acp_permission_decide", { cardId: "card-1", allow: true }]);
    expect(invokeMock.mock.calls).toContainEqual(["agent_session_tool_result", { sessionId: `${runtimeId}:s1`, callId: "cw-1", status: "ok", content: "height 1234" }]);
    expect(commands.filter((x) => x === "agent_session_prompt")).toHaveLength(1);
  });

  it.each(RUNTIMES)("%s: Stop 15 s into a long turn still cancels it", async (runtimeId) => {
    const { commands } = core(60_000);
    const ac = new AbortController();
    const c = callbacks();
    const out = settle(provider(tauriAcp, runtimeId).send({ messages: user("refactor the parser"), signal: ac.signal, callbacks: c.cb }));
    await vi.advanceTimersByTimeAsync(15_000);
    ac.abort();
    await vi.advanceTimersByTimeAsync(2_000);
    const r = await out;
    expect("error" in r && r.error).toBeInstanceOf(TurnStopped);
    expect(commands).toContain("agent_session_cancel");
  });
});
