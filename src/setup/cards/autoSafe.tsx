// =====================================================================
// citrate-core: setup card "auto-safe" (0.6.4, owner: fewer prompts; ADR-2026-12-18-fewer-prompts).
//
// A member who answered the control level before 0.6.4 is never moved to Auto for safe actions
// silently. This card suggests it, names the folder (the workspace), shows core's consequences, and
// turns it on only on the member's confirm (after the chooser's short guard). It is dismissed with
// the setup checklist's own dismiss, which persists (src/setup/setupSlice.ts), so it shows once.
// Done while core has the safe mode on; when the mode ended it says so and offers it again.
// Data source (Rule 7): core's `hic_default_get` (`<app data>/agent/hic-levels.json`) and
// `hic_envelope_list` (the sealed `<app data>/agent/hic-envelopes.json`), read through `bridge.hic`
// into the memory slice `l3.autoSafe` (refreshAutoSafe; App.tsx reads it with the other card
// sources). The turn-on path is ../../agent/modes/workspaceAuto.ts.
// =====================================================================
import { useEffect, useRef, useState } from "react";
import { bridge } from "../../bridge";
import type { HicDefaultView, HicEnvelopeView } from "../../agent/hic";
import { endsText, modeOf } from "../../agent/modes/autonomyModes";
import { WORKSPACE_AUTO_COVERS, confirmWorkspaceAuto, desktopWorkspaceAutoIo, prepareWorkspaceAuto, type WorkspaceAutoPrepared } from "../../agent/modes/workspaceAuto";
import { createSlice } from "../../shell/slices/createSlice";
import { registerSlice } from "../../shell/slices/registry";
import type { CardProgress, SetupCardDef } from "../types";

export const AUTO_SAFE_SLICE_ID = "l3.autoSafe";

export interface AutoSafeState {
  def: HicDefaultView | null;
  envelopes: HicEnvelopeView[];
  error: string | null;
  readAt: number | null;
}

export const autoSafeSlice = registerSlice({
  id: AUTO_SAFE_SLICE_ID,
  lane: "L3",
  slice: createSlice<AutoSafeState>({ def: null, envelopes: [], error: null, readAt: null }),
});

export const AUTO_SAFE_SOURCE = "core's HIC level and envelope stores (hic_default_get, hic_envelope_list)";
const UNREADABLE = "Your agent's mode could not be read from core.";

/** Read the default level and the live envelopes into the slice. Never throws. */
/** `readDef` lets the app reuse the control level card's fresh read of the default level (one
 *  `hic_default_get` per refresh); on its own it asks core. */
export async function refreshAutoSafe(now: number = Date.now(), readDef: () => Promise<HicDefaultView> = () => bridge.hic.defaultGet()): Promise<void> {
  try {
    const [d, e] = await Promise.all([readDef(), bridge.hic.envelopeList()]);
    autoSafeSlice.set({ def: d, envelopes: Array.isArray(e) ? e : [], error: null, readAt: now });
  } catch {
    autoSafeSlice.set({ def: null, envelopes: [], error: UNREADABLE, readAt: now });
  }
}

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: AUTO_SAFE_SOURCE, pct: null });
/** How long a fresh suggestion ignores Turn on (ms), as the control level chooser. */
export const AUTO_SAFE_GUARD_MS = 500;

const reason = (e: unknown) => (e instanceof Error && e.message ? e.message : String(e));

/** The suggestion: core's prepared change, the folder, what it covers, and Turn on / Not now. */
export function AutoSafeBody({ onClose }: { onClose: () => void }) {
  const [prepared, setPrepared] = useState<WorkspaceAutoPrepared | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const readFrom = useRef(0);
  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const d = await bridge.hic.defaultGet();
        const p = await prepareWorkspaceAuto(desktopWorkspaceAutoIo, d);
        if (!live) return;
        readFrom.current = Date.now() + AUTO_SAFE_GUARD_MS;
        setPrepared(p);
      } catch (e) {
        if (live) setError(`Core did not prepare this: ${reason(e)}`);
      }
    })();
    return () => {
      live = false;
    };
  }, []);
  const turnOn = async () => {
    if (!prepared || Date.now() < readFrom.current) return;
    setBusy(true);
    setError(null);
    try {
      await confirmWorkspaceAuto(desktopWorkspaceAutoIo, prepared);
      await refreshAutoSafe();
      onClose();
    } catch (e) {
      setError(`Core did not make this change: ${reason(e)}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10, fontSize: 12.5 }}>
      <p style={{ margin: 0, fontSize: 13 }}>Let your agent do safe work in your workspace without asking each time.</p>
      {prepared && (
        <>
          <span>
            <strong>Folder:</strong> {prepared.folder}
          </span>
          {prepared.needsGrant && <span>Turn on also creates this folder if it is missing and lets your agent read and write it.</span>}
          <span>{WORKSPACE_AUTO_COVERS}</span>
          <span>Core says this changes:</span>
          <ul style={{ margin: 0, paddingLeft: 18 }}>
            {prepared.safe?.confirmation.consequences.map((c, i) => <li key={`e${i}`}>{c}</li>)}
            {prepared.level?.consequences.map((c, i) => <li key={`l${i}`}>{c}</li>)}
          </ul>
          <span style={{ color: "var(--tx-3)" }}>You can switch back to Ask each time, or Revoke, in Agent settings under How your agent asks.</span>
        </>
      )}
      {error && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          {error}
        </p>
      )}
      <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
        <button className="btn btn-ghost btn-sm" disabled={busy} onClick={onClose}>
          Not now
        </button>
        <button className="btn btn-primary btn-sm" disabled={busy || !prepared} onClick={() => void turnOn()}>
          Turn on
        </button>
      </div>
    </div>
  );
}

export const autoSafeCard: SetupCardDef = {
  id: "auto-safe",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Agent",
  title: "Fewer questions from your agent",
  why: "Your agent edits and uses local git in your workspace without asking you each time.",
  teach: { changes: "Turns on Auto for safe actions over your workspace folder. Anything that leaves this computer, deletes, installs, money, keys, publishing and changes to your agent's own permissions still ask you. Revoke it any time in Agent settings." },
  order: 6,
  requires: ["control-level"],
  agentOfferable: false,
  progress: ({ slices, now }) => {
    const st = slices[AUTO_SAFE_SLICE_ID] as Partial<AutoSafeState> | undefined;
    if (!st || typeof st !== "object" || st.readAt == null) return at("unavailable", "Your agent's mode has not been read yet.");
    if (typeof st.error === "string" && st.error) return at("unavailable", st.error);
    const d = st.def ?? null;
    if (!d) return at("unavailable", UNREADABLE);
    const envs = Array.isArray(st.envelopes) ? st.envelopes : [];
    const m = modeOf(d, envs, now);
    if (m.mode === "safe" && m.envelope) return at("done", `Auto for safe actions is on, ${endsText(m.envelope.expiresAtMs, now)}; it renews while you use Core.`);
    if (d.level === "2" && !m.envelope) return at("todo", "Auto for safe actions ended, so your agent asks you before each change. Turn it on again.");
    return at("todo", "Your agent asks you before each change. Let it edit and use local git in your workspace without asking.");
  },
  action: { kind: "modal", label: "Review", body: AutoSafeBody },
};
