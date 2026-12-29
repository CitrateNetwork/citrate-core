// =====================================================================
// citrate-core: chat over ACP (L1-WP09, planset v060 lanes/L1_AGENT_RUNTIME.md WP09).
//
// A ChatProvider of kind "acp": the conversation runs in an Agent Client Protocol session that
// core's ACP host started with the member's harness (Hermes, the bundled `hermes --acp`, by
// default). Core owns the session: the agent process, its route to the model (one per session,
// revoked when it closes), its worktree (L1-WP04) and the Core MCP gateway as its one MCP server.
// This webview only sends the member's message, reads the sequenced events, and answers approval
// cards. The agent keeps the conversation history itself, so each turn sends only the newest
// member message.
//
// Human in control (HIC standard): every `session/request_permission` is decided by core's HIC
// engine (L1-WP06). When the engine asks the member, the event carries its approval card id; this
// provider shows the card in the chat through `onAgentPermission` and sends the member's explicit
// answer to core. No answer, a failed card or no callback is a refusal, never an allow. A
// notification never carries an approve action.
//
// Data source (Rule 7): `agent_session_events` (core's per-session event log, the agent's redacted
// `session/update` notifications plus the host's permission, stopped, error and exited records).
// No bridge import here: the API is injected (as sidecarProvider), so this module keeps no store
// cycle and its tests drive it with a real event sequence.
// =====================================================================
import type { AgentPermissionAsk, ChatProvider, SendOpts, ToolCall, ToolCallMeta, TurnActivityEvent } from "./harness";
import { TurnStopped } from "./harness";
import { runtimeProfileGate, signoffHostMounted } from "./hicRuntimeProfileGate";

/** The gate a provider uses unless told otherwise: only when the sign-off screen can be shown. */
const defaultProfileGate = (runtimeId: string) => (signoffHostMounted() ? runtimeProfileGate(runtimeId) : null);

/** One session event as core reports it (bridge `AcpSessionEvent`). */
export interface AcpEvent {
  seq: number;
  kind: string;
  body: Record<string, unknown>;
}

/** 0.6.3: where a task session works and whether it may write (bridge `AcpPlacement`). */
export interface AcpPlacement {
  folder: string;
  readOnly: boolean;
}

/** What starting a session answered (bridge `AcpSessionOpened`). */
export interface AcpOpened {
  sessionId: string;
  runtimeId: string;
  model: string;
  cloud: boolean;
  workPath: string;
  branch: string | null;
  workReason: string | null;
  /** 0.6.4: core's one plain line on how the agent was started, when it differs from the level. */
  notice?: string | null;
}

/** The session API the provider runs on (bridge.acp in the app). */
export interface AcpSessionApi {
  sessionNew(runtimeId: string, systemPrompt: string, cloud: boolean, worktree: boolean, tools?: unknown[] | null, place?: AcpPlacement): Promise<AcpOpened>;
  sessionPrompt(sessionId: string, text: string): Promise<{ stopReason: string }>;
  sessionCancel(sessionId: string): Promise<void>;
  sessionEvents(sessionId: string, after: number, waitMs: number): Promise<{ events: AcpEvent[]; lastSeq: number }>;
  sessionClose(sessionId: string): Promise<unknown>;
  permissionDecide(cardId: string, allow: boolean): Promise<void>;
  /** ACP-061: the answer to a `core_tool_call` event (a chat tool the agent called). */
  sessionToolResult(sessionId: string, callId: string, status: "ok" | "denied" | "error", content: string): Promise<void>;
}

export interface AcpProviderOptions {
  /** The harness the conversation runs (an agents-lock id; "hermes" by default). */
  runtimeId: string;
  /** The agent's display name (agentPlaceLabel()), shown on its approval cards. */
  agentName: () => string;
  /** The system prompt for a new session (the base prompt and the live context). */
  systemPrompt: () => string;
  /** The member's cloud model through core's proxy (true), or core's local model (false). */
  cloud: boolean;
  /** Ask for the session's own git worktree in the granted workspace (L1-WP04). */
  worktree: boolean;
  /** The label shown for this provider (for example "Hermes over ACP · local model"). */
  label: string;
  /** A newly opened session (for the chat's notice of where the agent works). */
  onOpened?: (o: AcpOpened) => void;
  /** ACP-061 (Hermes only): the chat's tool list for a new session, offered to the agent as
   *  `chat__*` tools of core's MCP gateway; each call comes back as a `core_tool_call` event and
   *  runs through `callbacks.onToolCall`, as the HTTP chat's core-hosted calls do. */
  tools?: () => unknown[];
  /** 0.6.3 (AI-3): waits, before the session starts, for the member's first-use answer on the
   *  runtime's permission profile (default: `runtimeProfileGate`, which shows the sign-off only
   *  when the chat's HIC control is mounted). Its answer is core's to apply; the session starts
   *  either way. */
  profileGate?: (runtimeId: string) => Promise<unknown> | null;
  /** 0.6.3 (Hermes's `codex_task`): the granted folder the session works in, and read-only. */
  place?: AcpPlacement;
}

/** Posted back when the member stopped the turn before a chat tool ran. */
export const TOOL_STOPPED = "the member stopped this turn; the tool was not run";

/** A chat tool result's status: a result that says the member declined is "denied" (the HTTP
 *  chat's rule, sidecarProvider `statusOf`), anything else "ok". */
export function toolStatusOf(result: string): "ok" | "denied" {
  return /\bdeclined\b/i.test(result) ? "denied" : "ok";
}

/** How long one events read waits for news. */
export const ACP_EVENTS_WAIT_MS = 1_000;

/** A turn's stop reasons that end it without an answer the member asked for. */
const STOP_NOTES: Record<string, string> = {
  max_tokens: "the agent reached its token limit",
  max_turn_requests: "the agent reached its step limit for one turn",
  refusal: "the agent refused this request",
};

/** The text of an ACP content block (`{type:"text", text}`), or "" for any other kind. */
export function textOf(block: unknown): string {
  if (typeof block !== "object" || block === null) return "";
  const b = block as Record<string, unknown>;
  if (b.type === "text" && typeof b.text === "string") return b.text;
  // tool_call_update content entries wrap a block: { type: "content", content: { type: "text" } }.
  if (b.type === "content") return textOf(b.content);
  return "";
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");

/** What one event means for the turn. Pure, so its order rules are testable on their own. */
export type Step =
  | { kind: "token"; text: string }
  | { kind: "thinking" }
  | { kind: "activity"; ev: TurnActivityEvent; status?: "tool" }
  | { kind: "ask"; ask: Omit<AgentPermissionAsk, "agent" | "harness"> }
  | { kind: "core_tool"; call: ToolCall; hic: boolean; hicReason?: string }
  | { kind: "stopped"; stopReason: string }
  | { kind: "failed"; reason: string }
  | { kind: "none" };

export function stepOf(ev: AcpEvent, titles: Map<string, string>): Step {
  const b = ev.body ?? {};
  switch (ev.kind) {
    case "message_chunk": {
      if (b.role !== "agent") return { kind: "none" };
      const text = textOf(b.content);
      return text ? { kind: "token", text } : { kind: "none" };
    }
    case "thought_chunk":
      return { kind: "thinking" };
    case "tool_call": {
      const callId = str(b.toolCallId);
      const tool = str(b.title) || str(b.kind) || "tool";
      titles.set(callId, tool);
      return { kind: "activity", ev: { kind: "tool_start", callId, tool, host: "sidecar" }, status: "tool" };
    }
    case "tool_call_update": {
      const callId = str(b.toolCallId);
      const status = str(b.status);
      if (status !== "completed" && status !== "failed") return { kind: "none" };
      const content = Array.isArray(b.content) ? b.content.map(textOf).join("") : "";
      return { kind: "activity", ev: { kind: "tool_output", callId, tool: titles.get(callId) ?? "tool", status, content } };
    }
    case "plan": {
      const entries = Array.isArray(b.entries) ? b.entries : [];
      const steps = entries.map((e) => str((e as Record<string, unknown>)?.content)).filter(Boolean);
      return { kind: "activity", ev: { kind: "plan", steps } };
    }
    case "permission": {
      const cardId = str(b.hicCardId);
      // Only a pending request with a card asks the member; an answered one is a record.
      if (b.verdict !== "pending" || !cardId) return { kind: "none" };
      return { kind: "ask", ask: { cardId, callId: str(b.toolCallId), title: str(b.title) || "a tool", toolKind: str(b.toolKind) || "other" } };
    }
    case "core_tool_call": {
      // ACP-061: core sends a JSON string of an object (checked against the tool's schema).
      const callId = str(b.callId);
      const name = str(b.name);
      if (!callId || !name) return { kind: "none" };
      const hic = b.hic === "required";
      return {
        kind: "core_tool",
        call: { id: callId, name, arguments: str(b.arguments) || "{}" },
        hic,
        ...(hic && str(b.hicReason) ? { hicReason: str(b.hicReason) } : {}),
      };
    }
    case "stopped":
      return { kind: "stopped", stopReason: str(b.stopReason) || "end_turn" };
    case "error":
      return { kind: "failed", reason: str(b.message) || "the agent connection failed" };
    case "exited":
      return { kind: "failed", reason: "the agent stopped" };
    case "mode_violation":
      // ACP-061: the agent moved itself out of the mode Core set; core ended the session.
      return { kind: "failed", reason: str(b.message) || "the agent switched itself to another mode; the session was ended" };
    default:
      return { kind: "none" };
  }
}

export function createAcpProvider(api: AcpSessionApi, opts: AcpProviderOptions): ChatProvider {
  let sessionId: string | null = null;
  let opening: Promise<string> | null = null;
  let lastSeq = 0;
  let closed = false;

  const ensureSession = (): Promise<string> => {
    if (sessionId) return Promise.resolve(sessionId);
    if (!opening) {
      const start = () => {
        const tools = opts.tools ? opts.tools() : null;
        return opts.place
          ? api.sessionNew(opts.runtimeId, opts.systemPrompt(), opts.cloud, opts.worktree, tools, opts.place)
          : api.sessionNew(opts.runtimeId, opts.systemPrompt(), opts.cloud, opts.worktree, tools);
      };
      // No sign-off to wait for (no host mounted): core is asked at once, as before the gate.
      const waiting = (opts.profileGate ?? defaultProfileGate)(opts.runtimeId);
      const started = waiting
        ? waiting
            .catch(() => undefined)
            .then(() => {
              if (closed) throw new TurnStopped();
              return start();
            })
        : start();
      opening = started
        .then((o) => {
          // 0.6.2 (A-04): released while core was still starting the agent. The session that just
          // opened is closed, not kept: nothing would ever close it otherwise.
          if (closed) {
            void api.sessionClose(o.sessionId).catch(() => undefined);
            throw new TurnStopped();
          }
          sessionId = o.sessionId;
          lastSeq = 0;
          opts.onOpened?.(o);
          return o.sessionId;
        })
        .finally(() => {
          opening = null;
        });
    }
    return opening;
  };

  const forget = () => {
    const id = sessionId;
    sessionId = null;
    lastSeq = 0;
    return id;
  };

  return {
    kind: "acp",
    label: opts.label,
    async send({ messages, signal, callbacks }: SendOpts) {
      if (closed) throw new Error("this agent session was released");
      if (signal?.aborted) throw new TurnStopped();
      const text = [...messages].reverse().find((m) => m.role === "user")?.content ?? "";
      if (!text.trim()) throw new Error("there is no message to send");
      callbacks.onStatus("thinking");
      const id = await ensureSession();
      // 0.6.2 (A-04): stopped while the agent was starting. No prompt is sent after a Stop.
      if (signal?.aborted) throw new TurnStopped();
      const titles = new Map<string, string>();
      // Turn state in one object: callbacks below set it, and the reads after them must see that.
      const st = {
        out: "",
        streaming: false,
        failure: null as string | null,
        stopped: null as string | null,
        promptDone: false,
        promptError: null as unknown,
        stopReason: null as string | null,
        cause: null as string | null,
        /** ACP-061: core ended the session over a mode change; nothing after it is applied. */
        violated: false,
      };

      const decide = async (ask: Omit<AgentPermissionAsk, "agent" | "harness">) => {
        callbacks.onActivity?.({ kind: "approval", callId: ask.callId, tool: ask.title, state: "pending" });
        let allow = false;
        try {
          allow =
            callbacks.onAgentPermission && !signal?.aborted
              ? (await callbacks.onAgentPermission({ ...ask, agent: opts.agentName(), harness: opts.runtimeId })) === true
              : false;
        } catch {
          allow = false;
        }
        try {
          await api.permissionDecide(ask.cardId, allow);
          callbacks.onActivity?.({ kind: "approval", callId: ask.callId, tool: ask.title, state: allow ? "approved" : "declined" });
        } catch (e) {
          // The card expired or was decided: core answered the agent "cancelled" (never an allow).
          callbacks.onActivity?.({ kind: "approval", callId: ask.callId, tool: ask.title, state: "failed" });
          callbacks.onActivity?.({ kind: "notice", text: `The approval was not recorded: ${e instanceof Error ? e.message : String(e)}` });
        }
      };

      // ACP-061: one chat tool call, run as the HTTP chat runs a core-hosted call. A call core
      // marked hic "required" reaches the handler with that mark, which holds it for the member.
      const runTool = async (call: ToolCall, hic: boolean, hicReason?: string) => {
        callbacks.onStatus("tool");
        let result: string;
        let status: "ok" | "denied" | "error";
        if (signal?.aborted) {
          result = TOOL_STOPPED;
          status = "denied";
        } else {
          try {
            const meta: ToolCallMeta | undefined = hic ? { hic: "required", ...(hicReason ? { hicReason } : {}) } : undefined;
            result = await (meta ? callbacks.onToolCall(call, meta) : callbacks.onToolCall(call));
            status = toolStatusOf(result);
          } catch (e) {
            if (e instanceof TurnStopped) {
              result = TOOL_STOPPED;
              status = "denied";
            } else {
              result = e instanceof Error ? e.message : String(e);
              status = "error";
            }
          }
        }
        try {
          await api.sessionToolResult(id, call.id, status, result);
        } catch (e) {
          // Core stopped waiting (timed out, or the session closed): the result was not used.
          callbacks.onActivity?.({
            kind: "notice",
            text: `${opts.agentName()} stopped waiting for ${call.name} before its result arrived, so the result was not used.`,
          });
          void e;
        }
      };

      const apply = (ev: AcpEvent) => {
        // REVIEWER-E on #1726: after a mode violation nothing the agent sent reaches the member,
        // even in the same page: no token, no activity, no approval card.
        if (st.violated) return;
        if (ev.kind === "mode_violation") st.violated = true;
        const s = stepOf(ev, titles);
        switch (s.kind) {
          case "token":
            if (!st.streaming) {
              st.streaming = true;
              callbacks.onStatus("streaming");
            }
            st.out += s.text;
            callbacks.onToken(s.text);
            break;
          case "thinking":
            if (!st.streaming) callbacks.onStatus("thinking");
            break;
          case "activity":
            if (s.status === "tool") callbacks.onStatus("tool");
            callbacks.onActivity?.(s.ev);
            break;
          case "core_tool":
            // Not awaited: the agent waits on core, and core waits for this answer.
            void runTool(s.call, s.hic, s.hicReason);
            break;
          case "ask":
            // Not awaited: the turn waits on core, and core waits on the card. A card left open
            // when the turn ends (Stop, expiry) is answered "cancelled" by core, never an allow.
            void decide(s.ask);
            break;
          case "stopped":
            st.stopped = s.stopReason;
            break;
          case "failed":
            st.failure = s.reason;
            // ACP-061: core ended the session over a mode change; that is what the member is told.
            if (ev.kind === "mode_violation") st.cause = s.reason;
            break;
        }
      };

      const onAbort = () => {
        void api.sessionCancel(id).catch(() => undefined);
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      const prompt = api
        .sessionPrompt(id, text)
        .then(
          (r) => {
            st.stopReason = r.stopReason;
          },
          (e: unknown) => {
            st.promptError = e;
          },
        )
        .finally(() => {
          st.promptDone = true;
        });
      try {
        // Read events until the prompt has answered and the log holds its stop record (or the
        // prompt failed); once the prompt is done, reads do not wait, and an empty one ends it.
        for (;;) {
          const done = st.promptDone;
          const page = await api.sessionEvents(id, lastSeq, done ? 0 : ACP_EVENTS_WAIT_MS);
          if (page.events.length) callbacks.onActivity?.({ kind: "page", at: Date.now() });
          for (const ev of page.events) {
            if (ev.seq <= lastSeq) continue;
            lastSeq = ev.seq;
            apply(ev);
          }
          if (page.lastSeq > lastSeq) lastSeq = page.lastSeq;
          if (done && (st.stopped !== null || st.failure !== null || st.promptError !== null || page.events.length === 0)) break;
          // The agent is gone: the prompt answers within a second (host rule); wait for it.
          if (st.failure !== null && !st.promptDone) await prompt;
        }
        await prompt;
      } finally {
        signal?.removeEventListener("abort", onAbort);
      }
      const reason = st.stopReason ?? st.stopped;
      if (signal?.aborted || reason === "cancelled") {
        callbacks.onStatus("done");
        throw new TurnStopped();
      }
      if (st.promptError !== null || st.failure !== null) {
        callbacks.onStatus("error");
        // An agent that exited cannot take the next turn; the next send opens a new session.
        if (st.failure !== null) forget();
        const e = st.promptError;
        const why = st.cause ?? (e instanceof Error ? e.message : e !== null ? String(e) : st.failure);
        throw new Error(`${opts.agentName()} could not answer: ${why}`);
      }
      const note = reason ? STOP_NOTES[reason] : undefined;
      if (note) callbacks.onActivity?.({ kind: "notice", text: `${opts.agentName()} stopped: ${note}.` });
      callbacks.onStatus("done");
      return { role: "assistant", content: st.out };
    },
    release() {
      closed = true;
      const id = forget();
      if (id) void api.sessionClose(id).catch(() => undefined);
    },
  };
}
