// =====================================================================
// HUP-S1.1c — the sidecar chat provider (ADR loop-in-sidecar: brain in the sidecar, hands in core).
//
// The loop runs in the Hermes sidecar. This provider is a VIEW over it: it opens one session, sends
// each user turn, long-polls the session's events, and for every core-hosted tool call runs the
// store's gated handler (`onToolCall` → `store.handleTool`, i.e. the same approval gates as today)
// and posts the result back. It never talks to the model and never decides an approval.
// =====================================================================
import { parseFileChange, isFileTool } from "./fileChanges";
import { ChatPlan } from "./chatPlan";
import { TurnStopped, untilStopped, usageEventOf, type SteerResult, type ChatProvider, type ReattachResult, type SendOpts, type ToolCall, type ToolCallMeta, type TurnActivityEvent, type WorkflowRunOpts } from "./harness";
import type { McpPendingView, SessionPersonaChoice, ShellPendingView } from "../bridge/domains";
import type { WorkflowRunView } from "./learn";
import type { HicShellAutoDecideView } from "./hic";
import type { SessionSeedTurn } from "../bridge/lanes/l1";

/** HERMES-TOOLS-066: the chip on a reply when a step of its turn did not run (see `step_notice`). */
export const STEP_NOTICE_CHIP = "answer check · a step did not run, so nothing was changed";

/** The session calls this provider needs (bridge.agentHarness in the app; a fake in tests). */
export interface SidecarSessionApi {
  /** `persona` is passed only when the member chose one (HUP-S3.3). */
  /** `history` and `branchOf` are passed only for a branched conversation (#691, #693 review). */
  open(systemPrompt: string, toolsJson: string, persona?: SessionPersonaChoice, history?: SessionSeedTurn[], branchOf?: string[]): Promise<string>;
  /** Resolves with the run id the sidecar gave the turn (a steer must name it), or null/undefined
   *  from an older sidecar. */
  send(id: string, text: string): Promise<string | null | void>;
  /** #691 — add a member message to the session's running turn (absent = steering unsupported). */
  steer?(id: string, runId: string, text: string): Promise<number>;
  events(id: string, after: number, waitMs: number): Promise<{ events: { seq: number; event: Record<string, unknown> }[]; lastSeq: number; busy: boolean; pendingCoreCalls?: string[] }>;
  toolResult(id: string, callId: string, status: "ok" | "denied" | "error", content: string): Promise<void>;
  stop(id: string): Promise<void>;
  /** Close a session this provider no longer uses (absent = sessions are left to the sidecar). */
  close?(id: string): Promise<void>;
  /** HUP-S3.3 — start a track's catalog workflow in the session (absent = workflows unavailable). */
  trackWorkflowRun?(id: string, workflowId: string): Promise<{ run_id: string }>;
  /** HUP-S3.3 — a workflow run's state (`running` until the sidecar's verifiers have decided). */
  workflowStatus?(id: string, runId: string): Promise<WorkflowRunView>;
  /** HUP-S1.1 — the session's last event sequence number, without reading its events (absent =
   *  the provider does not skip turns other clients ran in the session). */
  position?(id: string): Promise<number>;
  /** HUP-S2.2 — the shell_run commands the sidecar holds for the member (absent = not supported). */
  shellPending?(id: string): Promise<ShellPendingView[]>;
  /** HUP-S2.2 — the member's decision, bound to the exact argv and folder shown. */
  shellDecide?(id: string, approvalId: string, allow: boolean, argv: string[], cwd: string): Promise<void>;
  /** L2-WP07 part 2: core decides the held command `approvalId` through the HIC engine before any
   *  card (`hic_shell_auto_decide`). Core reads the hold and answers the sidecar itself; only
   *  `allowed` and `declined` skip the card (absent = every command is a card). */
  shellAutoDecide?(id: string, approvalId: string): Promise<HicShellAutoDecideView>;
  /** HUP-S4.1: the MCP requests the sidecar holds for the member (absent = not supported). */
  mcpPending?(id: string): Promise<McpPendingView[]>;
  /** HUP-S4.1: the member's decision, bound to the subject (arguments or URL) shown. */
  mcpDecide?(id: string, approvalId: string, allow: boolean, subject: string): Promise<void>;
}

/** HUP-S4.1: every MCP tool the sidecar offers is named `mcp__<server>__<tool>`. */
export const MCP_TOOL_PREFIX = "mcp__";

/** HUP-S2.2 — the sidecar-hosted tool whose every call the member decides. */
export const SHELL_RUN_TOOL = "shell_run";

/** HUP-S2.2 (US-2.2 AC3) — sidecar tools whose results are command runs for the Activity log. */
const COMMAND_RUN_TOOLS = new Set([SHELL_RUN_TOOL, "forge_test", "slither_scan", "aderyn_scan", "medusa_fuzz"]);

/**
 * HUP-S1.1 — what is saved so the view can pick its session back up after a reload: the session
 * id, the last event sequence number this view finished acting on, and the core-hosted calls it
 * had started but not yet answered. No prompt, no messages, no keys.
 */
export interface SavedSidecarSession {
  v: 1;
  id: string;
  lastSeq: number;
  inFlight: string[];
}

/** Where the saved session lives (localStorage in the app; memory in tests). */
export interface SidecarSessionStore {
  load(): SavedSidecarSession | null;
  save(s: SavedSidecarSession | null): void;
}

/** Read a saved session, refusing anything that is not exactly the saved shape. */
export function parseSavedSession(raw: unknown): SavedSidecarSession | null {
  if (!isRecord(raw) || raw.v !== 1) return null;
  const { id, lastSeq, inFlight } = raw;
  if (typeof id !== "string" || !/^[A-Za-z0-9-]{1,64}$/.test(id)) return null;
  if (typeof lastSeq !== "number" || !Number.isSafeInteger(lastSeq) || lastSeq < 0) return null;
  if (!Array.isArray(inFlight) || inFlight.length > 64 || !inFlight.every((c) => typeof c === "string" && c.length <= 128)) return null;
  return { v: 1, id, lastSeq, inFlight: inFlight as string[] };
}

/** The app's store: one small localStorage entry, written at once (a reload must not lose it). */
export function localSessionStore(key = "citrate.hermes.sidecarSession.v1"): SidecarSessionStore {
  return {
    load() {
      try {
        return parseSavedSession(JSON.parse(localStorage.getItem(key) ?? "null"));
      } catch {
        return null;
      }
    },
    save(v) {
      try {
        if (v) localStorage.setItem(key, JSON.stringify(v));
        else localStorage.removeItem(key);
      } catch {
        /* storage unavailable: the session simply is not picked back up after a reload */
      }
    },
  };
}

/** Timing for finding a held shell_run command (tests shorten it), and the session store. */
export interface SidecarProviderOptions {
  /** Pause between looks for the held command (ms). */
  shellPollMs?: number;
  /** How long to look before leaving the decision to the sidecar's own timeout (ms). */
  shellWaitMs?: number;
  /** HUP-S4.1: pause between looks for MCP requests held for an in-flight MCP call (ms). */
  mcpPollMs?: number;
  /** HUP-S4.1: how long to keep looking while an MCP call is in flight (a task can run long). */
  mcpWaitMs?: number;
  /** HUP-S1.1: save the session so a reloaded view can pick it back up (absent = not saved). */
  store?: SidecarSessionStore;
  /** D-11: the session runs on a cloud model through the core proxy (absent = the local model).
   *  Sets the provider's kind to `sidecar-cloud` and names the model in its label. */
  cloud?: { name: string; model: string };
  /** #691 (#693 review): the earlier turns a new session opens with (a branched conversation);
   *  null or empty = a fresh conversation. Read each time a session is opened. */
  history?: () => SessionSeed | null;
}

/** #691 (#693 review): a branch's earlier turns, and (Matr0xshka on agent-runtime#109) the sidecar
 *  sessions they came from, so the sidecar starts the branch with their taint. Empty `branchOf` =
 *  not traceable, which the sidecar treats as tainted. */
export interface SessionSeed {
  turns: SessionSeedTurn[];
  branchOf: string[];
}

/** Said when the bundled Hermes refuses a branch's earlier turns (it is too old to take them). The
 *  branch then starts without them; they are never put in the system prompt. */
export const BRANCH_HISTORY_REFUSED =
  "This branch starts without its earlier messages: the bundled Hermes could not take them. Ask again with the context you need.";

/** An open the sidecar refused because it does not know the `history` key (an older build). */
export function historyRefused(e: unknown): boolean {
  const m = e instanceof Error ? e.message : String(e);
  // An older sidecar's serde refusal names the unknown key; a current sidecar's own refusal of
  // the content ("history message 3 has role ...") is not this, and is surfaced as an error.
  return /unknown field `?(history|branchOf)`?/i.test(m);
}

/** #691 — why a steer was not taken when the bundled Hermes has no steer route or names no run. */
export const STEER_TOO_OLD = "the bundled Hermes is too old to take messages mid-run";

/** HUP-S1.1 — said when the saved session is gone because Hermes restarted. */
export const SESSION_GONE_NOTICE =
  "Hermes restarted, so your earlier conversation with it has ended. Your next message starts a new one.";

/** HUP-S1.1 — posted for a core call this view had started when it reloaded. Its outcome is unknown. */
export const INTERRUPTED_RESULT =
  "interrupted: the app reloaded while this call was in progress, so its outcome is unknown. Check before retrying it.";

/** A bridge error that means the sidecar no longer has this session. */
export function isSessionGone(e: unknown): boolean {
  const m = e instanceof Error ? e.message : String(e);
  return /returned 404\b/.test(m);
}

const SUMMARY_CHARS = 300;
const clipText = (t: string) => (t.length > SUMMARY_CHARS ? t.slice(0, SUMMARY_CHARS) + "…" : t);
const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const numOrNull = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

/**
 * HUP-S2.2 (US-2.2 AC3) — a command run from its `tool_result` event. The content is the run's
 * envelope JSON (prefixed with "tool error: " when the run failed), or "declined: <why>. Nothing
 * was done." when the member said no. Anything unreadable is reported as it is, never invented.
 */
export function commandRunOf(callId: string, tool: string, status: string, content: string): Extract<TurnActivityEvent, { kind: "command_run" }> {
  const base = { kind: "command_run" as const, callId, tool, exitCode: null, durationMs: null, timedOut: false, sandbox: null };
  if (status === "denied") {
    const why = content.replace(/^declined:\s*/, "").replace(/\.?\s*Nothing was done\.\s*$/, "");
    return { ...base, status: "declined", summary: clipText(why) };
  }
  const text = content.replace(/^tool error:\s*/, "");
  let env: unknown = null;
  try {
    env = JSON.parse(text);
  } catch {
    env = null;
  }
  if (!isRecord(env) || typeof env.status !== "string") {
    return { ...base, status: status === "ok" ? "completed" : "failed", summary: clipText(text) };
  }
  const run = isRecord(env.run) ? env.run : {};
  const sandbox = isRecord(run.sandbox) && typeof run.sandbox.summary === "string" ? run.sandbox.summary : null;
  return {
    ...base,
    status: env.status,
    summary: clipText(typeof env.summary === "string" ? env.summary : ""),
    exitCode: numOrNull(run.exit_code),
    durationMs: numOrNull(run.duration_ms),
    timedOut: run.timed_out === true || env.status === "timed_out",
    sandbox,
  };
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** Said when the session api cannot run track workflows. */
export const WORKFLOWS_NEED_SIDECAR = "track workflows run in the Hermes sidecar loop, which this chat is not using";

const POLL_WAIT_MS = 15_000;
/** Consecutive empty, not-busy polls after which the turn is considered lost (sidecar restarted). */
const MAX_IDLE_POLLS = 3;

/** A gated handler's reply that means "the member said no" → the loop sees `denied`, not `ok`. */
function statusOf(result: string): "ok" | "denied" {
  return /\bdeclined\b/i.test(result) ? "denied" : "ok";
}

/** Posted back (status "error") for a core call whose arguments are not a JSON object. */
export const NON_OBJECT_ARGUMENTS =
  "the arguments must be a JSON object; nothing was run. Retry with a JSON object.";

/**
 * A core call's arguments, normalized for the gated handler: blank means `{}` (as the loop treats
 * it); anything else must parse to a JSON object. `null` means "do not run this call".
 */
function objectArguments(raw: unknown): string | null {
  // The loop always sends arguments as a JSON string; any other shape is not run.
  if (typeof raw !== "string") return null;
  const text = raw;
  if (text.trim() === "") return "{}";
  try {
    const v: unknown = JSON.parse(text);
    return v !== null && typeof v === "object" && !Array.isArray(v) ? text : null;
  } catch {
    return null;
  }
}

export function createSidecarProvider(
  api: SidecarSessionApi,
  systemPrompt: () => string,
  tools: () => readonly unknown[],
  // HUP-S3.3: the persona the session applies (skill allowlist + tool emphasis); null = none.
  persona: () => SessionPersonaChoice | null = () => null,
  options: SidecarProviderOptions = {},
): ChatProvider {
  const shellPollMs = options.shellPollMs ?? 250;
  const shellWaitMs = options.shellWaitMs ?? 10_000;
  const mcpPollMs = options.mcpPollMs ?? 250;
  const mcpWaitMs = options.mcpWaitMs ?? 20 * 60_000;
  const store = options.store;
  let sessionId: string | null = null;
  let lastSeq = 0;
  // HUP-S1.1: core calls started and not yet answered (saved, so a reload can report them).
  const started = new Set<string>();
  /** Save where this view is (or forget the session). Never throws. */
  function persist(seq: number = lastSeq): void {
    if (!store) return;
    try {
      store.save(sessionId ? { v: 1, id: sessionId, lastSeq: seq, inFlight: [...started] } : null);
    } catch {
      /* a store that fails only costs the reattach */
    }
  }
  /** Forget the session (it was stopped, or the sidecar no longer has it). */
  function dropSession(id: string): void {
    if (sessionId === id) sessionId = null;
    started.clear();
    persist();
  }
  // Replay safety: core calls already run whose result the loop has not yet recorded (a
  // `tool_result` event for that id). A second announcement of one of these is ignored. Ids leave
  // the set once recorded, because the sidecar may reuse ids (call_0, call_1, …) on later steps.
  const inFlight = new Set<string>();
  // HUP-S2.9: sidecar-hosted file tool calls of the current turn (call id -> tool name), so their
  // results can be reported as undoable file changes. Core never runs these calls.
  const sidecarFileCalls = new Map<string, string>();
  // HUP-S2.2: sidecar-hosted command calls of the current turn (call id -> tool name), so their
  // results are reported to the Activity log as command runs.
  const sidecarRunCalls = new Map<string, string>();
  // #643: every sidecar-hosted call of the current turn (call id -> tool name), so each result is
  // reported as a `tool_output` for the final-answer check.
  const sidecarHostedCalls = new Map<string, string>();
  // Board 01 (run timeline): calls the loop refused to dispatch (call id -> tool name), so their
  // result closes the refused step.
  const refusedCalls = new Map<string, string>();

  // HUP-S7.6: turns run one at a time. A stopped turn keeps draining its session events (to its
  // `done`) after the caller has moved on, so the next turn starts from the right sequence number
  // and never sees the stopped turn's events.
  let previous: Promise<unknown> = Promise.resolve();

  /**
   * Run `call` on this provider's session; when the sidecar no longer holds that session (404),
   * open a fresh one and run it once more there. Any other failure, or a second 404, is reported.
   */
  async function onSession<T>(call: (id: string) => Promise<T>): Promise<{ id: string; value: T }> {
    const first = await ensureSession();
    try {
      return { id: first, value: await call(first) };
    } catch (e) {
      // The sidecar answers 404 for a session it no longer holds (it restarted, or its table was
      // full and it replaced this idle session with a newer one).
      if (!isSessionGone(e)) throw e;
      dropSession(first);
      const id = await ensureSession();
      return { id, value: await call(id) };
    }
  }

  // #691: a notice from opening a session, said by the turn that opened it.
  let openNotice: string | null = null;
  async function ensureSession(): Promise<string> {
    if (!sessionId) {
      const p = persona();
      const seed = options.history?.() ?? null;
      const prompt = systemPrompt();
      const toolsJson = JSON.stringify(tools());
      if (seed && seed.turns.length > 0) {
        try {
          sessionId = await api.open(prompt, toolsJson, p ?? undefined, seed.turns, seed.branchOf);
        } catch (e) {
          if (!historyRefused(e)) throw e;
          // An older sidecar: open without them, and say so (never in the system prompt).
          sessionId = p ? await api.open(prompt, toolsJson, p) : await api.open(prompt, toolsJson);
          openNotice = BRANCH_HISTORY_REFUSED;
        }
      } else {
        sessionId = p ? await api.open(prompt, toolsJson, p) : await api.open(prompt, toolsJson);
      }
      lastSeq = 0;
      started.clear();
      persist();
    }
    return sessionId;
  }
  // #691: the session and run of the chat turn running right now (null between turns), for steering.
  let liveTurn: { id: string; runId: string | null } | null = null;
  // A chat turn was sent but has no run yet (its session opens, its send is out): a steer waits
  // for it rather than being refused while the run is visibly starting.
  let turnsOpening = 0;
  let liveWaiters: (() => void)[] = [];
  const liveSettled = () => {
    const w = liveWaiters;
    liveWaiters = [];
    for (const f of w) f();
  };

  /**
   * Long-poll the session's events and act on them until the work ends: a chat turn ends at its
   * `done` event; a workflow run (`runId`) ends only when the session is idle and the sidecar says
   * the run left `running` (each step attempt has its own `done`). Core-hosted calls run through
   * `onToolCall` (the store's gated handler) and their results are posted back; verifier verdicts
   * are reported as activity. Returns the last final answer and the failure, if any.
   */
  async function drive(
    id: string,
    opts: { callbacks: SendOpts["callbacks"]; signal?: AbortSignal },
    runId: string | null,
    resumed = false,
  ): Promise<{ final: string; failure: string | null; stopping: boolean; view: WorkflowRunView | null }> {
    const { callbacks, signal } = opts;
    // HUP-S1.1 (g1-render): streamed text of the current step. A resumed view missed the start of
    // the step it came back into, so it shows that step's answer from its final event instead.
    let stepText = "";
    // #681: the sidecar said the next `final` is a corrected answer.
    let answerChecked = false;
    let streamDeltas = !resumed;
    let shownText = false;
    const show = (text: string) => {
      if (!text) return;
      callbacks.onStatus("streaming");
      callbacks.onToken(text);
      shownText = true;
    };
    // HUP-S7.6: Stop goes through the session's own stop route (it ends the turn and releases a
    // waiting tool); from then on this turn only drains its events to `done` and runs nothing.
    let stopping = false;
    // A session this turn stopped is not reused; it is closed once its events are drained.
    let abandoned = false;
    const abandon = () => {
      dropSession(id);
      abandoned = true;
    };
    const stopOnce = () => {
      if (stopping) return;
      stopping = true;
      api.stop(id).catch(() => undefined);
    };
    signal?.addEventListener("abort", stopOnce, { once: true });
    if (signal?.aborted) stopOnce();

    /**
     * HUP-S2.2 (US-2.2 AC2): find the command the sidecar holds for `callId`, ask the member, and
     * send the decision with exactly the argv and folder shown. Stops looking once the sidecar has
     * answered the call (it refused before holding it) or after `shellWaitMs`. A failed decision is
     * reported and never retried as an approval.
     */
    async function decideShell(callId: string, laterInPage: boolean): Promise<void> {
      if (!api.shellPending || !api.shellDecide || laterInPage) return;
      const deadline = Date.now() + shellWaitMs;
      let pending: ShellPendingView | undefined;
      for (;;) {
        if (stopping) return;
        const list = await api.shellPending(id).catch(() => [] as ShellPendingView[]);
        pending = list.find((p) => p.callId === callId);
        if (pending) break;
        // Peek (without consuming) whether the sidecar already answered this call.
        const peek = await api.events(id, lastSeq, 0).catch(() => null);
        if (peek?.events.some((e) => e.event.type === "tool_result" && e.event.call_id === callId)) return;
        if (Date.now() >= deadline) return;
        await sleep(shellPollMs);
      }
      // L2-WP07 part 2: core's HIC engine decides first for the session the command is held in.
      // Core reads the hold and answers the sidecar itself; only its own `allowed` or `declined`
      // skips the card. A failure or any other answer leaves the decision to the member.
      if (api.shellAutoDecide && !stopping) {
        const auto = await api.shellAutoDecide(id, pending.id).catch(() => null);
        if (auto?.outcome === "allowed") {
          callbacks.onActivity?.({ kind: "approval", callId, tool: pending.tool, state: "approved" });
          return;
        }
        if (auto?.outcome === "declined") {
          callbacks.onActivity?.({ kind: "approval", callId, tool: pending.tool, state: "declined" });
          callbacks.onActivity?.({ kind: "notice", text: `The command ${pending.argv[0]} was not run: ${auto.reason}` });
          return;
        }
      }
      let allow = false;
      // HUP-S7.6: the held command is an approval the member is asked for.
      callbacks.onActivity?.({ kind: "approval", callId, tool: pending.tool, state: "pending" });
      if (callbacks.onCommandApproval) {
        try {
          // 0.6.4: with the Hermes session id, so the card can offer "Allow for this session".
          allow = (await untilStopped(callbacks.onCommandApproval(pending, id), signal)) === true;
        } catch (e) {
          if (e instanceof TurnStopped) stopOnce();
          allow = false;
        }
      }
      if (stopping) allow = false;
      try {
        await api.shellDecide(id, pending.id, allow, pending.argv, pending.cwd);
        callbacks.onActivity?.({ kind: "approval", callId, tool: pending.tool, state: allow ? "approved" : "declined" });
      } catch (e) {
        callbacks.onActivity?.({ kind: "approval", callId, tool: pending.tool, state: "failed" });
        callbacks.onActivity?.({
          kind: "notice",
          text: `Your decision on the command ${pending.argv[0]} did not reach Hermes (${e instanceof Error ? e.message : String(e)}). It was not run.`,
        });
      }
    }

    /**
     * HUP-S4.1 (US-4.1 AC2): while the MCP call `callId` is in flight, put every request the
     * sidecar holds for it in front of the member (an effectful call after taint, or a page the
     * server asks to open) and send each decision bound to the subject shown. Stops once the
     * sidecar answered the call, the turn stopped, or after `mcpWaitMs`. A failed decision is
     * reported and never retried as an approval.
     */
    async function decideMcp(callId: string, laterInPage: boolean): Promise<void> {
      if (!api.mcpPending || !api.mcpDecide || laterInPage) return;
      const deadline = Date.now() + mcpWaitMs;
      const decided = new Set<string>();
      for (;;) {
        if (stopping) return;
        const list = await api.mcpPending(id).catch(() => [] as McpPendingView[]);
        for (const card of list.filter((p) => p.callId === callId && !decided.has(p.id))) {
          decided.add(card.id);
          let allow = false;
          if (callbacks.onMcpApproval) {
            try {
              allow = (await untilStopped(callbacks.onMcpApproval(card), signal)) === true;
            } catch (e) {
              if (e instanceof TurnStopped) stopOnce();
              allow = false;
            }
          }
          if (stopping) allow = false;
          try {
            await api.mcpDecide(id, card.id, allow, card.subject);
          } catch (e) {
            const msg = e instanceof Error ? e.message : String(e);
            callbacks.onActivity?.({
              kind: "notice",
              text: msg.startsWith("MCP_PAGE_NOT_OPENED")
                ? `You allowed the page for MCP server ${card.server}, but it could not be opened (${msg.replace(/^MCP_PAGE_NOT_OPENED:\s*/, "")}). Open ${card.subject} yourself if you still want to.`
                : `Your decision on ${card.remoteTool} (MCP server ${card.server}) did not reach Hermes (${msg}). It was not run.`,
            });
          }
        }
        const peek = await api.events(id, lastSeq, 0).catch(() => null);
        if (peek?.events.some((e) => e.event.type === "tool_result" && e.event.call_id === callId)) return;
        if (Date.now() >= deadline) return;
        await sleep(mcpPollMs);
      }
    }

    // HUP-S7.6 (US-7.4 AC1): a chat turn's plan, from the tool calls the model asks for. A workflow
    // run reports its own plan (the sidecar's `plan` event), so it gets none from here.
    const plan = new ChatPlan();
    let planStep = 0;
    try {
      let final = "";
      let failure: string | null = null;
      let idle = 0;
      for (;;) {
        const page = await api.events(id, lastSeq, POLL_WAIT_MS);
        // Board 01 (run timeline): the events of this page arrived together, at this time.
        if (page.events.some((e) => e.seq > lastSeq)) callbacks.onActivity?.({ kind: "page", at: Date.now() });
        const seen = lastSeq;
        lastSeq = Math.max(lastSeq, page.lastSeq);
        // Events at or below what this provider already processed are re-deliveries: skip them.
        const fresh = page.events.filter((e) => e.seq > seen);
        let finished = false;
        for (const { seq, event: ev } of fresh) {
          const type = String(ev.type);
          if (type === "step_start" && Number.isInteger(ev.step)) planStep = Number(ev.step);
          if (type === "tool_call" && runId === null && !stopping) {
            const c = ev.call as { id?: unknown; name?: unknown } | undefined;
            const step = Number.isInteger(ev.step) ? Number(ev.step) : planStep;
            if (c && typeof c.id === "string" && typeof c.name === "string" && plan.note(step, c.id, c.name)) {
              callbacks.onActivity?.({ kind: "plan", steps: plan.steps(), source: "chat" });
            }
          }
          if (type === "done") {
            if (ev.outcome === "stopped") {
              // A session's stop switch stays on, so every later turn in it would end at once with
              // an empty answer. Leave it (closed once drained); the next turn opens a fresh session.
              abandon();
              if (!stopping) failure = failure ?? "the agent session was stopped; send again to start a fresh one";
            } else if (runId === null && !stopping && ev.outcome !== "answered") failure = failure ?? `turn ended: ${String(ev.outcome)}`;
            // A workflow step attempt ends with its own `done`; only the run state ends a workflow.
            if (runId === null) finished = true;
            continue;
          }
          if (type === "tool_result") {
            const callId = String(ev.call_id);
            inFlight.delete(callId);
            // #643: a sidecar-hosted tool's result (node MCP tools among them) is reported, even
            // while a stopped turn drains, so the final answer is checked against it.
            const refusedTool = refusedCalls.get(callId);
            if (refusedTool !== undefined) {
              refusedCalls.delete(callId);
              callbacks.onActivity?.({ kind: "tool_end", callId, tool: refusedTool, status: String(ev.status ?? ""), content: String(ev.content ?? "") });
            }
            const hostedTool = sidecarHostedCalls.get(callId);
            if (hostedTool !== undefined) {
              sidecarHostedCalls.delete(callId);
              callbacks.onActivity?.({ kind: "tool_output", callId, tool: hostedTool, status: String(ev.status ?? ""), content: String(ev.content ?? "") });
            }
            const runTool = sidecarRunCalls.get(callId);
            if (runTool !== undefined) {
              sidecarRunCalls.delete(callId);
              // A run that happened is reported even while a stopped turn drains (US-2.2 AC3).
              callbacks.onActivity?.(commandRunOf(callId, runTool, String(ev.status), String(ev.content ?? "")));
            }
            const fileTool = sidecarFileCalls.get(callId);
            if (fileTool !== undefined) {
              sidecarFileCalls.delete(callId);
              // A change that happened is reported even while a stopped turn drains: it can be undone.
              const change = ev.status === "ok" ? parseFileChange(fileTool, ev.content) : null;
              if (change) callbacks.onActivity?.({ kind: "file_change", change });
            }
            continue;
          }
          if (type === "tool_call" && ev.host !== "core") {
            // Board 01 (run timeline): a call core does not run is still a step Hermes took.
            const c = ev.call as { id?: unknown; name?: unknown } | undefined;
            if (c && typeof c.id === "string" && typeof c.name === "string") {
              const host = ev.host === "sidecar" ? "sidecar" : "refused";
              if (host === "refused") refusedCalls.set(c.id, c.name);
              callbacks.onActivity?.({ kind: "tool_start", callId: c.id, tool: c.name, host });
            }
          }
          if (type === "tool_call" && ev.host === "sidecar") {
            const c = ev.call as { id?: unknown; name?: unknown } | undefined;
            if (c && typeof c.id === "string" && typeof c.name === "string") sidecarHostedCalls.set(c.id, c.name);
            if (c && typeof c.id === "string" && typeof c.name === "string" && isFileTool(c.name)) sidecarFileCalls.set(c.id, c.name);
            if (c && typeof c.id === "string" && typeof c.name === "string" && COMMAND_RUN_TOOLS.has(c.name)) sidecarRunCalls.set(c.id, c.name);
            if (!stopping && c && typeof c.id === "string" && c.name === SHELL_RUN_TOOL) {
              const cid = c.id;
              callbacks.onStatus("tool");
              const answered = fresh.some((e) => e.event.type === "tool_result" && e.event.call_id === cid);
              await decideShell(cid, answered);
              continue;
            }
            if (!stopping && c && typeof c.id === "string" && typeof c.name === "string" && c.name.startsWith(MCP_TOOL_PREFIX)) {
              const cid = c.id;
              callbacks.onStatus("tool");
              const answered = fresh.some((e) => e.event.type === "tool_result" && e.event.call_id === cid);
              await decideMcp(cid, answered);
              continue;
            }
          }
          if (stopping) continue; // draining a stopped turn: nothing else is acted on
          if (type === "assistant_delta") {
            // HUP-S1.1 (g1-render): the model's text as it is written (workflow runs show verdicts).
            if (runId === null && streamDeltas) {
              const t = String(ev.text ?? "");
              // Text that led into an earlier step's tool calls stays; a new step starts a paragraph.
              const lead = stepText === "" && shownText ? "\n\n" : "";
              stepText += t;
              show(lead + t);
            }
          } else if (type === "step_start") {
            stepText = "";
            streamDeltas = true;
            callbacks.onStatus("thinking");
            const step = Number(ev.step);
            if (Number.isFinite(step)) callbacks.onActivity?.({ kind: "step", step });
          } else if (type === "steered") {
            // #691: a member message the loop took into this turn.
            const step = Number(ev.step);
            callbacks.onActivity?.({ kind: "steered", step: Number.isFinite(step) ? step : planStep, text: String(ev.text ?? "") });
          } else if (type === "usage") {
            // HUP-S7.6 (US-7.4 AC1): the model server's own usage for one model call.
            const usage = usageEventOf(ev);
            if (usage) callbacks.onActivity?.(usage);
          } else if (type === "plan") {
            // HUP-S7.6: a workflow run's step ids, once before its first step.
            const steps = Array.isArray(ev.steps) ? ev.steps.filter((x): x is string => typeof x === "string") : [];
            callbacks.onActivity?.({ kind: "plan", steps });
          } else if (type === "verifier") {
            // HUP-S1.3 / S3.3: one verifier's verdict on a workflow step attempt.
            callbacks.onActivity?.({
              kind: "verifier",
              step: String(ev.step ?? ""),
              name: String(ev.name ?? ""),
              passed: ev.passed === true,
              detail: String(ev.detail ?? ""),
            });
          } else if (type === "tool_call") {
            callbacks.onStatus("tool");
            const call = ev.call as ToolCall;
            // Only calls the loop dispatched to core carry host "core"; refused ones carry null.
            // A resumed view never runs a call the loop already has an answer for (it timed out
            // waiting while the view was gone).
            const answered = resumed && fresh.some((e) => e.event.type === "tool_result" && e.event.call_id === call.id);
            if (ev.host === "core" && !inFlight.has(call.id) && !answered) {
              inFlight.add(call.id);
              // HUP-S1.1: saved before it runs, so a reload while it runs is reported, never re-run.
              started.add(call.id);
              persist(seq);
              const args = objectArguments(call.arguments);
              let result: string;
              let status: "ok" | "denied" | "error";
              if (args === null) {
                result = NON_OBJECT_ARGUMENTS;
                status = "error";
              } else {
                try {
                  // HUP-S2.4: a call the loop marked hic:"required" reaches the store's handler
                  // with that mark, and the handler holds it for an explicit member decision.
                  const meta: ToolCallMeta | undefined =
                    ev.hic === "required"
                      ? { hic: "required", hicReason: typeof ev.hic_reason === "string" ? ev.hic_reason : undefined }
                      : undefined;
                  const normalized = { ...call, arguments: args };
                  result = await untilStopped(meta ? callbacks.onToolCall(normalized, meta) : callbacks.onToolCall(normalized), signal);
                  status = statusOf(result);
                } catch (e) {
                  if (e instanceof TurnStopped) {
                    // The stop route already released this call; no result is posted for it.
                    stopOnce();
                    continue;
                  }
                  result = e instanceof Error ? e.message : String(e);
                  status = "error";
                }
              }
              if (stopping) {
                started.delete(call.id);
                persist(seq);
                continue;
              }
              try {
                await api.toolResult(id, call.id, status, result);
              } catch (e) {
                // 409: the loop stopped waiting for this call (it timed out) and went on without it.
                if (!/returned 409\b/.test(e instanceof Error ? e.message : String(e))) throw e;
                callbacks.onActivity?.({
                  kind: "notice",
                  text: `Hermes stopped waiting for ${call.name} before its result arrived, so the result was not used.`,
                });
              }
              started.delete(call.id);
              persist(seq);
            }
          } else if (type === "notice") {
            // HERMES-TOOLS-066: the loop's note on a step (a call it could not read, or a claimed
            // change no tool made); the turn goes on, so this is not a failure.
            const step = Number(ev.step);
            const text = String(ev.text ?? "");
            if (text) callbacks.onActivity?.({ kind: "step_notice", step: Number.isFinite(step) ? step : planStep, text });
          } else if (type === "answer_check") {
            // #681: the sidecar's final-answer check corrected this answer; the final that follows
            // replaces what was streamed, so the uncorrected text never stays on screen.
            answerChecked = true;
            const findings = Array.isArray(ev.findings) ? ev.findings.filter((x): x is string => typeof x === "string") : [];
            callbacks.onActivity?.({ kind: "answer_check", findings });
          } else if (type === "final") {
            final = String(ev.content ?? "");
            if (runId === null && answerChecked && stepText !== "" && callbacks.onRewrite) {
              callbacks.onStatus("streaming");
              callbacks.onRewrite(stepText, final);
              shownText = true;
              stepText = "";
              answerChecked = false;
            } else if (runId === null) {
              answerChecked = false;
              // Show only what the streamed text has not shown yet (the whole answer when nothing
              // was streamed), so an answer never appears twice.
              const rest =
                stepText !== "" && final.startsWith(stepText) ? final.slice(stepText.length) : (shownText ? "\n\n" : "") + final;
              callbacks.onStatus("streaming");
              if (rest !== "" || !shownText) callbacks.onToken(rest);
              if (rest !== "") shownText = true;
              stepText = "";
            }
          } else if (type === "error") failure = String(ev.message ?? "the agent failed");
        }
        persist();
        if (finished) return { final, failure, stopping, view: null };
        if (runId !== null && !page.busy && api.workflowStatus) {
          // The session is idle: the run has a verdict unless it has not started yet.
          const view = await api.workflowStatus(id, runId);
          if (view.state !== "running") {
            if (stopping) abandon();
            return { final, failure, stopping, view };
          }
        }
        if (fresh.length === 0) {
          idle = page.busy ? 0 : idle + 1;
          if (idle >= MAX_IDLE_POLLS) {
            if (stopping) {
              // The stop route was called on this session, so it is not reused (see `done` above).
              abandon();
              return { final, failure, stopping, view: null };
            }
            throw new Error(runId === null ? "the agent session stopped responding" : "the workflow run stopped responding");
          }
        } else idle = 0;
      }
    } finally {
      signal?.removeEventListener("abort", stopOnce);
      // Close it in the sidecar too, so stopped sessions never fill the sidecar's table.
      if (abandoned && sessionId !== id) api.close?.(id).catch(() => undefined);
    }
  }

  async function runTurn(opts: SendOpts): Promise<{ role: string; content: string }> {
    const { callbacks, signal } = opts;
    const last = [...opts.messages].reverse().find((m) => m.role === "user");
    const text = last?.content ?? "";
    if (signal?.aborted) throw new TurnStopped();
    callbacks.onStatus("thinking");
    // A finished (or failed) turn leaves no core call legitimately waiting, so an id left over
    // from an earlier turn must not block a new call with the same id. Replays are still dropped
    // by seq below.
    inFlight.clear();
    started.clear();
    sidecarFileCalls.clear();
    sidecarRunCalls.clear();
    sidecarHostedCalls.clear();
    refusedCalls.clear();
    const reused = sessionId !== null;
    let id = await ensureSession();
    // Start from the session's current end: a turn sent from elsewhere (the CLI, an MCP client)
    // while this view was idle is not this turn. A session opened just now has nothing to skip.
    if (reused) {
      lastSeq = await catchUp(id, callbacks);
      if (sessionId === null) id = await ensureSession();
    }
    // #691: the id the sidecar gave this turn's run; a steer names it (Matr0xshka on #109).
    let runId: string | null = null;
    try {
      runId = (await api.send(id, text)) || null;
    } catch (e) {
      if (!isSessionGone(e)) throw e;
      // HUP-S1.1: Hermes restarted since the last turn. Say so, and continue in a new session.
      dropSession(id);
      callbacks.onActivity?.({ kind: "notice", text: SESSION_GONE_NOTICE });
      id = await ensureSession();
      runId = (await api.send(id, text)) || null;
    }
    persist();
    if (openNotice) callbacks.onActivity?.({ kind: "notice", text: openNotice });
    openNotice = null;
    liveTurn = { id, runId };
    liveSettled();
    let driven: Awaited<ReturnType<typeof drive>>;
    try {
      driven = await drive(id, opts, null);
    } finally {
      liveTurn = null;
    }
    const { final, failure, stopping } = driven;
    if (stopping) throw new TurnStopped();
    if (failure) {
      callbacks.onStatus("error");
      throw new Error(failure);
    }
    callbacks.onStatus("done");
    return { role: "assistant", content: final };
  }

  /**
   * The session's current last sequence number (no wait). A session the sidecar no longer has is
   * forgotten (the caller then opens a new one); any other failure keeps the position as it is.
   */
  async function catchUp(id: string, callbacks: SendOpts["callbacks"]): Promise<number> {
    if (!api.position) return lastSeq;
    try {
      return Math.max(lastSeq, await api.position(id));
    } catch (e) {
      if (isSessionGone(e)) {
        dropSession(id);
        callbacks.onActivity?.({ kind: "notice", text: SESSION_GONE_NOTICE });
        return 0;
      }
      return lastSeq;
    }
  }

  /**
   * HUP-S1.1 (US-1.1 AC3): pick the saved session back up after the view reloaded. Events are read
   * from the saved sequence number, so nothing is shown or run twice and nothing is skipped. Core
   * calls this view had started and not answered are closed with an honest "interrupted" result
   * (their outcome is unknown, so they are never re-run); calls the loop announced after the
   * saved point run now through the same gated handler as always.
   */
  async function reattachSaved(opts: WorkflowRunOpts): Promise<ReattachResult> {
    const saved = store?.load() ?? null;
    if (!saved) return { kind: "none" };
    let page: Awaited<ReturnType<SidecarSessionApi["events"]>>;
    try {
      page = await api.events(saved.id, saved.lastSeq, 0);
    } catch (e) {
      if (isSessionGone(e)) {
        store?.save(null);
        return { kind: "gone", notice: SESSION_GONE_NOTICE };
      }
      return { kind: "unavailable", reason: e instanceof Error ? e.message : String(e) };
    }
    if (page.lastSeq < saved.lastSeq) {
      // A session with fewer events than this view saw is not the same session.
      store?.save(null);
      return { kind: "gone", notice: SESSION_GONE_NOTICE };
    }
    sessionId = saved.id;
    lastSeq = saved.lastSeq;
    started.clear();
    inFlight.clear();
    // Calls this view had started are never run again, whatever the event log shows.
    for (const c of saved.inFlight) inFlight.add(c);
    sidecarFileCalls.clear();
    sidecarRunCalls.clear();
    sidecarHostedCalls.clear();
    refusedCalls.clear();
    const fresh = page.events.filter((e) => e.seq > saved.lastSeq);
    // The sidecar keeps a bounded event log: if events after the saved point were dropped while
    // the view was away, say so instead of skipping them silently.
    const lost = fresh.length > 0 ? fresh[0].seq - saved.lastSeq - 1 : 0;
    if (lost > 0) {
      opts.callbacks.onActivity?.({
        kind: "notice",
        text: `${lost === 1 ? "1 event" : `${lost} events`} from Hermes while the app was away ${lost === 1 ? "is" : "are"} no longer kept, so part of that activity cannot be shown.`,
      });
    }
    let interrupted = 0;
    for (const callId of saved.inFlight) {
      if (fresh.some((e) => e.event.type === "tool_result" && e.event.call_id === callId)) continue;
      try {
        await api.toolResult(saved.id, callId, "error", INTERRUPTED_RESULT);
        interrupted += 1;
      } catch {
        // Nothing waits for it any more (the loop timed out or the turn ended): nothing to close.
      }
    }
    if (interrupted > 0) {
      opts.callbacks.onActivity?.({
        kind: "notice",
        text: `The app reloaded while Hermes was waiting on ${interrupted === 1 ? "a tool call" : `${interrupted} tool calls`}. ${interrupted === 1 ? "It was" : "They were"} reported to Hermes as interrupted, with an unknown outcome.`,
      });
    }
    persist();
    if (!page.busy && fresh.length === 0 && interrupted === 0) return { kind: "idle", sessionId: saved.id };
    const id = saved.id;
    const work = previous.catch(() => undefined).then(async () => {
      opts.callbacks.onStatus("thinking");
      return drive(id, opts, null, true);
    });
    previous = work;
    const { final, failure, stopping } = await untilStopped(work, opts.signal);
    if (stopping) throw new TurnStopped();
    opts.callbacks.onStatus(failure ? "error" : "done");
    return { kind: "resumed", sessionId: id, content: final, interrupted, failure };
  }

  /** HUP-S3.3 (US-3.3 AC2): run a track's catalog workflow in this provider's session. */
  async function runTrackWorkflow(workflowId: string, opts: WorkflowRunOpts): Promise<WorkflowRunView> {
    const { callbacks, signal } = opts;
    if (!api.trackWorkflowRun || !api.workflowStatus) throw new Error(WORKFLOWS_NEED_SIDECAR);
    if (signal?.aborted) throw new TurnStopped();
    callbacks.onStatus("thinking");
    inFlight.clear();
    started.clear();
    sidecarFileCalls.clear();
    sidecarRunCalls.clear();
    sidecarHostedCalls.clear();
    refusedCalls.clear();
    const start = api.trackWorkflowRun.bind(api);
    const {
      id,
      value: { run_id },
    } = await onSession((sid) => start(sid, workflowId));
    const { failure, stopping, view } = await drive(id, opts, run_id);
    if (stopping) throw new TurnStopped();
    if (!view) {
      callbacks.onStatus("error");
      throw new Error(failure ?? "the workflow run ended without a verdict");
    }
    callbacks.onStatus("done");
    return view;
  }

  return {
    kind: options.cloud ? "sidecar-cloud" : "sidecar",
    label: options.cloud
      ? `${options.cloud.name} · ${options.cloud.model} · Hermes sidecar · agentic (cloud, through core)`
      : "local model · Hermes sidecar · agentic",
    send(opts: SendOpts) {
      turnsOpening += 1;
      const work = previous.catch(() => undefined).then(() => runTurn(opts));
      // #691: once the turn is over (or failed before its run began), a waiting steer decides.
      void work.catch(() => undefined).then(() => {
        turnsOpening -= 1;
        liveSettled();
      });
      previous = work;
      // The caller hears about a Stop at once; the drain above finishes in the background.
      return untilStopped(work, opts.signal);
    },
    runWorkflow(workflowId: string, opts: WorkflowRunOpts) {
      // Runs after (never alongside) the turn or run before it, in the same session.
      const work = previous.catch(() => undefined).then(() => runTrackWorkflow(workflowId, opts));
      previous = work;
      return untilStopped(work, opts.signal);
    },
    reattach(opts: WorkflowRunOpts) {
      return reattachSaved(opts);
    },
    async steer(text: string): Promise<SteerResult> {
      const t = text.trim();
      if (!t) return { ok: false, reason: "the message is empty" };
      if (!api.steer) return { ok: false, reason: "this chat's Hermes cannot take messages mid-run" };
      if (!liveTurn && turnsOpening > 0) await new Promise<void>((r) => liveWaiters.push(r));
      const live = liveTurn;
      if (!live) return { ok: false, reason: "no run is live" };
      if (!live.runId) return { ok: false, reason: STEER_TOO_OLD };
      try {
        return { ok: true, waiting: await api.steer(live.id, live.runId, t) };
      } catch (e) {
        const m = e instanceof Error ? e.message : String(e);
        if (/returned 409\b/.test(m)) return { ok: false, reason: "the run was already finishing" };
        // A 404 naming the session: Hermes restarted and the session is gone. Any other 404: the
        // bundled sidecar has no steer route.
        if (/returned 404\b/.test(m)) return { ok: false, reason: /no such session/i.test(m) ? "the Hermes session ended" : STEER_TOO_OLD };
        return { ok: false, reason: m };
      }
    },
    // #756 review: the chat replaced this provider. Once its current turn or run ends, close its
    // session in the sidecar, so a cloud session's route in core's proxy does not stay live. The
    // saved-session store is the chat's (the new provider may already use it), so it is untouched.
    release() {
      previous = previous
        .catch(() => undefined)
        .then(() => {
          const id = sessionId;
          sessionId = null;
          started.clear();
          if (id) return api.close?.(id).catch(() => undefined);
        });
    },
  };
}
