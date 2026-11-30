// =====================================================================
// citrate-core — agent slice (CX-S6 / Agent suite redesign, Pass 1)
//
// State for the Agent surface: the Hermes harness (status + skills + pending approvals),
// a session run-log, and the multi-runtime roster the surface is shaped for. Hermes is the
// ONE wired runtime (bridge.agentHarness — keyless; every chain effect stops at the
// Signature Ceremony). OpenClaw / Grok are runtime ADAPTERS the UI exposes; attaching one
// records it honestly as "adapter pending" — Start reports a plain error, never a fabricated
// running agent (Rule 1). Errors from the bridge (honest Unavailable in a packaged build that
// hasn't wired the tauri seam, honest-empty in sim) are CAUGHT into `error`, never thrown at
// render. Owned by lane s6.
// =====================================================================
import { createSlice } from "./createSlice";
import { bridge } from "../../bridge";
import { confirmRunning, withHermesStart } from "./hermesRunning";
import { setHermesIntent } from "./agentRuntimeIntent";
import type { AgentSkill, AgentApproval, AgentHarnessStatus, RegistrySkill } from "../../bridge/domains";

export type RuntimeId = "hermes" | "openclaw" | "grok";

export interface RuntimeOption {
  id: RuntimeId;
  label: string;
  glyph: string;
  sub: string;
  /** A wired runtime has a real bridge (hermes). Adapters are UI-shaped, backend pending. */
  wired: boolean;
}

export interface AttachedRuntime extends RuntimeOption {
  /** off → starting → running, or error with a plain-language reason. */
  state: "off" | "starting" | "running" | "error";
  error: string | null;
}

export interface AgentRun {
  id: string;
  name: string;
  detail: string;
  status: "running" | "done" | "awaiting" | "failed";
  ts: number;
}

export interface AgentState {
  /** The Hermes harness status (running / skills count / pending approvals). */
  status: AgentHarnessStatus;
  skills: AgentSkill[];
  /** Skills read from the on-chain SkillRegistry (0x896cd293… on 40204) — Hermes ships WITH these. */
  registrySkills: RegistrySkill[];
  approvals: AgentApproval[];
  /** Session run-log (newest first). */
  runs: AgentRun[];
  /** The runtimes attached to this node. Hermes is present by default (bundled). */
  attached: AttachedRuntime[];
  /** The currently-selected runtime row in the roster. */
  selected: RuntimeId;
  /** A harness read is in flight. */
  loading: boolean;
  /** A start/stop is in flight (for the selected wired runtime). */
  busy: boolean;
  /** The last harness error (honest Unavailable / bridge error), or null. */
  error: string | null;
}

/** The runtimes the attach picker offers. Only Hermes is wired in this build. */
export const RUNTIME_OPTIONS: RuntimeOption[] = [
  { id: "hermes", label: "Hermes", glyph: "HE", sub: "bundled · keyless sidecar on your node", wired: true },
  { id: "openclaw", label: "OpenClaw", glyph: "OC", sub: "attaches over MCP · adapter pending", wired: false },
  { id: "grok", label: "Grok bot", glyph: "GK", sub: "xAI key · adapter pending", wired: false },
];

const HERMES: AttachedRuntime = { ...RUNTIME_OPTIONS[0], state: "off", error: null };

const initial: AgentState = {
  status: { running: false, skills: 0, pendingApprovals: 0 },
  skills: [],
  registrySkills: [],
  approvals: [],
  runs: [],
  attached: [HERMES],
  selected: "hermes",
  loading: false,
  busy: false,
  error: null,
};

export const agentSlice = createSlice<AgentState>(initial);

const message = (e: unknown): string =>
  e instanceof Error ? e.message : typeof e === "string" ? e : String(e);

// A stable, monotonic id without Date.now()/Math.random() in the module body —
// the run-log only needs uniqueness within a session.
let runSeq = 0;
const nextId = (): string => `run-${++runSeq}`;

function setHermes(patch: Partial<AttachedRuntime>): void {
  agentSlice.set((s) => ({
    attached: s.attached.map((r) => (r.id === "hermes" ? { ...r, ...patch } : r)),
  }));
}

/** Load the harness status + skills + pending approvals. Honest on empty/unavailable. */
export async function refreshAgent(): Promise<void> {
  agentSlice.set({ loading: true });
  try {
    const status = await bridge.agentHarness.status();
    const [skills, approvals] = status.running
      ? await Promise.all([bridge.agentHarness.skills(), bridge.agentHarness.pendingApprovals()])
      : [[], []];
    agentSlice.set({ status, skills, approvals, loading: false, error: null });
    setHermes({ state: status.running ? "running" : "off", error: null });
  } catch (e) {
    // Honest: a build that hasn't wired the tauri harness seam throws Unavailable.
    agentSlice.set({ loading: false, error: message(e), skills: [], approvals: [] });
    setHermes({ state: "off", error: message(e) });
  }
  // The on-chain SkillRegistry is a live chain read, independent of the sidecar's run-state —
  // Hermes ships WITH these skills whether or not the harness is running. A read failure is
  // isolated (its own catch) so an RPC hiccup never clobbers the harness state above.
  await refreshRegistrySkills();
}

/** Read the on-chain SkillRegistry (chain read; independent of the running sidecar). */
export async function refreshRegistrySkills(): Promise<void> {
  try {
    const registrySkills = await bridge.agentHarness.registrySkills();
    agentSlice.set({ registrySkills });
  } catch {
    // Honest-empty on an RPC/decode failure — never fabricate a skill (Rule 1).
    agentSlice.set({ registrySkills: [] });
  }
}

/** Start the Hermes harness. Adapters that aren't wired report an honest error instead.
 *
 *  Idempotent + boot-aware: a second tap while it is coming up is a no-op (not an error), the Rust
 *  `AlreadyRunning` guard is treated as success (the sidecar is up), and we POLL status until it
 *  reports running rather than reading once — the sidecar needs a beat to boot, so a single immediate
 *  read used to show "off" until the user left and came back. */
export async function startRuntime(id: RuntimeId): Promise<string | null> {
  const rt = agentSlice.get().attached.find((r) => r.id === id);
  if (!rt) return `no ${id} runtime is attached`;
  if (!rt.wired) {
    agentSlice.set((s) => ({
      attached: s.attached.map((r) =>
        r.id === id ? { ...r, state: "error", error: `The ${rt.label} adapter isn't available in this build yet — Hermes is the wired runtime. This is where its error + Retry would live.` } : r,
      ),
    }));
    return `the ${rt.label} adapter isn't available in this build yet`;
  }
  // L1-WP08: the member's Start (and a restart) means "run Hermes", also at the next launch.
  if (id === "hermes") setHermesIntent("run");
  // Idempotent: ignore a tap while a spawn is in flight or it is already up.
  if (agentSlice.get().busy || rt.state === "starting" || rt.state === "running") {
    return `the app already has ${rt.label} starting or running`;
  }
  // Claim the start BEFORE any await, so a second tap during the snapshot read is a no-op.
  agentSlice.set({ busy: true });
  setHermes({ state: "starting", error: null });
  // Hermes reads the saved web search and learning settings when it starts: snapshot them first
  // (writes are held from here on) and commit the snapshot only once the start is confirmed.
  return withHermesStart((snapshot) => spawnHermes(snapshot));
}

/** Resolves to the reason the start was refused or didn't come up, or null once Hermes runs. */
async function spawnHermes(snapshot: Parameters<typeof confirmRunning>[0]): Promise<string | null> {
  // Whether this call started a new Hermes (not one that was already running).
  let spawned = true;
  try {
    await bridge.agentHarness.start();
  } catch (e) {
    // "already running" is success, not an error — the sidecar is up (double-start guard).
    spawned = false;
    if (!/already running/i.test(message(e))) {
      agentSlice.set({ busy: false, error: message(e) });
      setHermes({ state: "error", error: message(e) });
      return message(e);
    }
  }
  // Poll until the sidecar actually reports running (boot takes a beat), then load skills/approvals.
  for (let i = 0; i < 15; i++) {
    try {
      const status = await bridge.agentHarness.status();
      if (status.running) {
        agentSlice.set({ busy: false });
        // A new Hermes read the saved sidecar settings at start (K2: the Controls restart notice).
        if (spawned) confirmRunning(snapshot);
        await refreshAgent();
        return null;
      }
    } catch {
      /* transient during boot — keep polling */
    }
    await new Promise((r) => setTimeout(r, 800));
  }
  // Never came up within the window — honest soft state, leave it retryable.
  agentSlice.set({ busy: false });
  setHermes({ state: "off", error: "Hermes did not report running — tap Start to retry." });
  return "Hermes did not report running";
}

/** Stop the Hermes harness. Pending approvals stay unexecuted (surfaced by the UI). Resolves to the
 *  reason the stop was refused, or null. */
export async function stopRuntime(id: RuntimeId): Promise<string | null> {
  const rt = agentSlice.get().attached.find((r) => r.id === id);
  if (!rt || !rt.wired) {
    agentSlice.set((s) => ({ attached: s.attached.map((r) => (r.id === id ? { ...r, state: "off", error: null } : r)) }));
    return null;
  }
  // L1-WP08: the member's Stop is kept: Hermes does not start by itself at the next launch.
  if (id === "hermes") setHermesIntent("stopped");
  agentSlice.set({ busy: true });
  try {
    await bridge.agentHarness.stop();
  } catch (e) {
    agentSlice.set({ busy: false, error: message(e) });
    return message(e);
  }
  agentSlice.set({ busy: false });
  await refreshAgent();
  return null;
}

/** The outcome of a Hermes restart, confirmed against the harness status. */
export type HermesRestartResult = { ok: true } | { ok: false; stage: "stop" | "start"; error: string };

/**
 * Restart Hermes and report whether it really happened. `stopRuntime` and `startRuntime` keep their
 * contract (they catch into the slice for the Agent page), so this checks the harness status after
 * each step: Hermes must report not running after the stop, and running after the start. A failed
 * status read counts as a failure. Used where a saved sidecar setting only applies after a restart
 * (Hermes › Controls), so "applied" is never claimed for a restart that did not happen.
 */
export async function restartHermesConfirmed(): Promise<HermesRestartResult> {
  // Hold writes to Hermes's start-time settings for the whole stop + start.
  return withHermesStart(() => restartSteps());
}

async function restartSteps(): Promise<HermesRestartResult> {
  agentSlice.set({ error: null });
  setHermes({ error: null });
  const hermesError = () => agentSlice.get().attached.find((r) => r.id === "hermes")?.error ?? null;

  await stopRuntime("hermes");
  try {
    const st = await bridge.agentHarness.status();
    if (st.running) return { ok: false, stage: "stop", error: agentSlice.get().error ?? "Hermes is still running." };
  } catch (e) {
    return { ok: false, stage: "stop", error: message(e) };
  }

  await startRuntime("hermes");
  try {
    const st = await bridge.agentHarness.status();
    if (!st.running) return { ok: false, stage: "start", error: hermesError() ?? agentSlice.get().error ?? "Hermes did not report running." };
  } catch (e) {
    return { ok: false, stage: "start", error: message(e) };
  }
  return { ok: true };
}

/** Attach a runtime to the node (adds a roster row). Duplicate-attach is guarded. */
export function attachRuntime(id: RuntimeId): void {
  const opt = RUNTIME_OPTIONS.find((o) => o.id === id);
  if (!opt) return;
  agentSlice.set((s) => (s.attached.some((r) => r.id === id) ? {} : { attached: [...s.attached, { ...opt, state: "off", error: null }], selected: id }));
}

/** Select a roster row. */
export function selectRuntime(id: RuntimeId): void {
  agentSlice.set({ selected: id });
}

/**
 * Run a skill behind the mandatory approval flow. The bridge returns {ok}; anything that
 * touches the chain, code, or shell surfaces as a pending approval (refetched here), never
 * silently executed.
 */
export async function runAgentSkill(name: string, argsJson: string): Promise<void> {
  const id = nextId();
  const run: AgentRun = { id, name, detail: argsJson || "no arguments", status: "running", ts: 0 };
  agentSlice.set((s) => ({ runs: [run, ...s.runs].slice(0, 12) }));
  try {
    const { ok } = await bridge.agentHarness.runSkill(name, argsJson);
    const status = await bridge.agentHarness.status();
    const approvals = status.running ? await bridge.agentHarness.pendingApprovals() : [];
    const awaiting = approvals.length > agentSlice.get().approvals.length;
    agentSlice.set((s) => ({
      status,
      approvals,
      runs: s.runs.map((r) => (r.id === id ? { ...r, status: awaiting ? "awaiting" : ok ? "done" : "failed" } : r)),
    }));
  } catch (e) {
    agentSlice.set((s) => ({
      error: message(e),
      runs: s.runs.map((r) => (r.id === id ? { ...r, status: "failed", detail: message(e) } : r)),
    }));
  }
}

/** Drop a resolved approval from the local list after the human acts at the ceremony. */
export function clearApproval(approvalId: string): void {
  agentSlice.set((s) => ({ approvals: s.approvals.filter((a) => a.id !== approvalId) }));
}

/** Reject THIS effect (hermes_resolve(false, id)), drop it locally, and re-read the real state.
 *  PBA-L7b-003: bound to `approvalId` — a stale item (the head moved) is refused by the sidecar
 *  rather than rejecting whatever is now at the head; the refresh below shows the real queue. */
export async function rejectApproval(approvalId: string): Promise<void> {
  try {
    await bridge.agentHarness.resolve(false, approvalId);
  } catch {
    /* best-effort — a stale id resolves nothing; the sidecar head unblocks on its own timeout */
  }
  clearApproval(approvalId);
  await refreshAgent();
}

/** Record a session run row (e.g. a contract deploy handed to the ceremony). */
export function noteRun(name: string, detail: string, status: AgentRun["status"]): void {
  agentSlice.set((s) => ({ runs: [{ id: nextId(), name, detail, status, ts: 0 }, ...s.runs].slice(0, 12) }));
}
