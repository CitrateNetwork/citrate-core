// =====================================================================
// citrate-core: setup card "control-level" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done when the member answered the setup question: the HIC level new agent sessions start at.
// Data source (Rule 7): core's `hic_default_get` over `<app data>/agent/hic-levels.json` (L2-WP04,
// src-tauri/src/lanes/l2/hic/ipc.rs), read through `bridge.hic.defaultGet` into the memory slice
// `l3.controlLevel` (refreshControlLevel; App.tsx reads it once the shell mounts, the chooser
// again when it opens). Core decides every level: the chooser prepares the change in core, shows
// core's consequences, and confirms the one-shot id (L2 lane file 3.2; L3 renders 3.2 to 3.4).
// Until the member answers, a session runs at HIC-1 (H-10); an unreadable store also means HIC-1
// (H-9). A preselected level is a suggestion, never an answer.
// 0.6.4 (owner: fewer prompts; ADR-2026-12-18-fewer-prompts): core preselects HIC-2, shown as "Auto
// for safe actions". Choosing it also turns on core's safe envelope over the workspace folder the
// card names (./../../agent/modes/workspaceAuto.ts): granted first when it is not yet, then the
// envelope, then the level. Data sources added: `workspace_default_status` / `_grant` and
// `hic_mode_safe_prepare` with that folder, `hic_envelope_grant_confirm`.
// =====================================================================
import { useEffect, useId, useRef, useState } from "react";
import { bridge, isUnavailable } from "../../bridge";
import { isHicLevel, type HicDefaultView, type HicLevel, type HicLevelConfirmation, type SettableHicLevel } from "../../agent/hic";
import { WORKSPACE_AUTO_COVERS, confirmWorkspaceAuto, desktopWorkspaceAutoIo, prepareWorkspaceAuto, type WorkspaceAutoPrepared } from "../../agent/modes/workspaceAuto";
import { createSlice } from "../../shell/slices/createSlice";
import { refreshAutoSafe } from "./autoSafe";
import { registerSlice } from "../../shell/slices/registry";
import type { CardProgress, SetupCardDef } from "../types";

export const CONTROL_LEVEL_SLICE_ID = "l3.controlLevel";

export interface ControlLevelState {
  view: HicDefaultView | null;
  /** Why the answer could not be read, in UI words. */
  error: string | null;
  readAt: number | null;
}

export const controlLevelSlice = registerSlice({
  id: CONTROL_LEVEL_SLICE_ID,
  lane: "L3",
  slice: createSlice<ControlLevelState>({ view: null, error: null, readAt: null }),
});

export const CONTROL_LEVEL_SOURCE = "core's HIC level store (hic_default_get)";

/** How long a fresh confirmation ignores Confirm (ms). */
export const CONFIRM_GUARD_MS = 500;

const LEVELS: readonly SettableHicLevel[] = ["0", "1", "2", "3"];
const LEVEL_COPY: Readonly<Record<SettableHicLevel, { name: string; what: string }>> = {
  "0": { name: "HIC-0, observe", what: "Your agent reads only. It proposes and changes nothing." },
  "1": { name: "HIC-1, ask each time", what: "Your agent proposes actions, and each one waits for your approval." },
  "2": { name: "HIC-2, Auto for safe actions", what: "Your agent reads, edits and uses local git in your workspace folder without asking. Anything that leaves this computer, money, keys and publishing still ask you. Recommended." },
  "3": { name: "HIC-3, sandboxed", what: "Your agent works without asking inside a sandbox and its own work folder. Nothing leaves it until you review it. If this computer cannot enforce the sandbox, your agent asks each time (HIC-1)." },
};

const levelName = (l: HicLevel) => (l === "X" ? "HIC-X (stopped)" : LEVEL_COPY[l].name);

/** A setup answer from core, checked; null when it is malformed. */
export function parseHicDefaultView(raw: unknown): HicDefaultView | null {
  const o = raw as Record<string, unknown> | null;
  if (!o || typeof o !== "object") return null;
  if (!isHicLevel(o.level) || !isHicLevel(o.preselect) || typeof o.answered !== "boolean") return null;
  const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : null);
  const str = (v: unknown) => (typeof v === "string" ? v : null);
  const v: HicDefaultView = { level: o.level, answered: o.answered, answeredAtMs: num(o.answeredAtMs), preselect: o.preselect, loadError: str(o.loadError) };
  if (typeof o.recordError === "string") v.recordError = o.recordError;
  return v;
}

const UNREADABLE = "The control level from core could not be read.";

function store(raw: unknown, now: number): void {
  const view = parseHicDefaultView(raw);
  controlLevelSlice.set({ view, error: view ? null : UNREADABLE, readAt: now });
}

/** Read the setup answer from core into the slice. Never throws. */
export async function refreshControlLevel(now: number = Date.now()): Promise<void> {
  try {
    store(await bridge.hic.defaultGet(), now);
  } catch (e) {
    const error = isUnavailable(e) ? "This build cannot read the control level (it has no HIC level store)." : UNREADABLE;
    controlLevelSlice.set({ view: null, error, readAt: now });
  }
}

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: CONTROL_LEVEL_SOURCE, pct: null });

const reason = (e: unknown) => (e instanceof Error && e.message ? e.message : String(e));

/** The chooser; the card's modal and the first-run step (src/setup/firstRun/HicStep.tsx) render it. */
export function ControlLevelBody({ onClose }: { onClose: () => void }) {
  const uid = useId();
  const st = controlLevelSlice.use();
  const [choice, setChoice] = useState<SettableHicLevel | null>(null);
  const [pending, setPending] = useState<HicLevelConfirmation | null>(null);
  // 0.6.4: for HIC-2, the workspace envelope core prepared beside the level (null for other levels).
  const [auto, setAuto] = useState<WorkspaceAutoPrepared | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The confirm step is read before it can be confirmed: focus moves to core's consequences, and a
  // confirm in the first moments (a held Enter, a double click on Review) is ignored.
  const readFrom = useRef(0);
  const summary = useRef<HTMLParagraphElement | null>(null);
  useEffect(() => {
    if (!pending) return;
    readFrom.current = Date.now() + CONFIRM_GUARD_MS;
    summary.current?.focus();
  }, [pending]);
  useEffect(() => {
    void refreshControlLevel();
  }, []);
  const pre = st.view && st.view.preselect !== "X" ? st.view.preselect : "1";
  const picked = choice ?? pre;
  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(`Core did not make this change: ${reason(e)}`);
    } finally {
      setBusy(false);
    }
  };
  const review = () =>
    run(async () => {
      // The workspace envelope first (it reads the folder and prepares nothing that changes), so a
      // refusal there shows before a level is prepared.
      const a = picked === "2" ? await prepareWorkspaceAuto(desktopWorkspaceAutoIo, null, { level: false }) : null;
      const c = await bridge.hic.defaultSetPrepare(picked);
      if (!c || typeof c.id !== "string" || !Array.isArray(c.consequences) || !c.consequences.every((x) => typeof x === "string")) {
        throw new Error("its reply could not be read");
      }
      setAuto(a);
      setPending(c);
    });
  const confirm = () =>
    run(async () => {
      if (!pending || Date.now() < readFrom.current) return;
      // HIC-2: the folder (when it needs a grant) and the envelope first; a refusal there leaves
      // the level unanswered and the chooser open with the reason.
      if (auto) await confirmWorkspaceAuto(desktopWorkspaceAutoIo, auto);
      const raw = await bridge.hic.defaultSetConfirm(pending.id);
      // A reply this build cannot read keeps the chooser open with the reason, never "done".
      if (!parseHicDefaultView(raw)) throw new Error("its reply could not be read");
      store(raw, Date.now());
      if (auto) void refreshAutoSafe();
      onClose();
    });
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      {pending ? (
        <>
          <p ref={summary} tabIndex={-1} style={{ margin: 0, fontSize: 13 }}>
            From {levelName(pending.from)} to {levelName(pending.to)}. Core says this changes:
          </p>
          <ul style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
            {pending.consequences.map((c, i) => (
              <li key={i}>{c}</li>
            ))}
            {auto?.safe?.confirmation.consequences.map((c, i) => <li key={`e${i}`}>{c}</li>)}
          </ul>
          {auto && (
            <div data-testid="workspace-auto" style={{ border: "1px solid var(--line-1)", borderRadius: 8, padding: 10, display: "flex", flexDirection: "column", gap: 6, fontSize: 12.5 }}>
              <span>
                <strong>Folder:</strong> {auto.folder}
              </span>
              {auto.needsGrant && <span>Confirm also creates this folder if it is missing and lets your agent read and write it.</span>}
              <span>{WORKSPACE_AUTO_COVERS}</span>
            </div>
          )}
        </>
      ) : (
        <fieldset style={{ border: "none", margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
          <legend style={{ fontSize: 13, marginBottom: 6 }}>How much may your agent do before it asks you?</legend>
          {LEVELS.map((l) => (
            <label key={l} htmlFor={`${uid}-${l}`} style={{ display: "flex", gap: 8, alignItems: "flex-start", fontSize: 12.5 }}>
              <input id={`${uid}-${l}`} type="radio" name={`${uid}-level`} value={l} checked={picked === l} onChange={() => setChoice(l)} />
              <span>
                <strong>{LEVEL_COPY[l].name}</strong>. {LEVEL_COPY[l].what}
              </span>
            </label>
          ))}
        </fieldset>
      )}
      {error && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          {error}
        </p>
      )}
      <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
        {pending ? (
          <>
            <button key="back" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => { setPending(null); setAuto(null); }}>
              Back
            </button>
            <button key="confirm" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void confirm()}>
              Confirm this level
            </button>
          </>
        ) : (
          <>
            <button key="not-now" className="btn btn-ghost btn-sm" onClick={onClose}>
              Not now
            </button>
            <button key="review" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void review()}>
              Review this level
            </button>
          </>
        )}
      </div>
    </div>
  );
}

export const controlLevelCard: SetupCardDef = {
  id: "control-level",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Agent",
  title: "Choose your control level",
  why: "You decide how much your agent may do before it asks you.",
  teach: { changes: "Sets the level for every agent session on this computer that has no level of its own, including ones running now. Signing, key operations, money, publishing and changes to your agent's own permissions always ask you, at every level. You can change it here any time." },
  order: 5,
  agentOfferable: true,
  progress: ({ slices }) => {
    const st = slices[CONTROL_LEVEL_SLICE_ID] as Partial<ControlLevelState> | undefined;
    if (!st || typeof st !== "object") return at("unavailable", "Your control level could not be read.");
    if (st.readAt == null) return at("unavailable", "Your control level has not been read yet.");
    if (typeof st.error === "string" && st.error) return at("unavailable", st.error);
    const v = parseHicDefaultView(st.view);
    if (!v) return at("unavailable", UNREADABLE);
    if (v.loadError) return at("unavailable", "Core could not read your saved level, so your agent runs at HIC-1 (asks each time) for now.");
    if (v.answered) return at("done", `Agent sessions without a level of their own run at ${levelName(v.level)}.`);
    return at("todo", "Not chosen yet. Until you choose, your agent asks you before every action (HIC-1).");
  },
  action: { kind: "modal", label: "Choose a level", body: ControlLevelBody },
};
