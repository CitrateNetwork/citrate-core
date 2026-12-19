// =====================================================================
// citrate-core: the autonomy mode switch (0.6.3 AI-5), on Agent settings, 1 · Switches.
//
// A visible switch between Ask each time, Auto for safe actions and Approve the plan, the live
// default envelope (what it covers, when it ends) and a revoke. Every change is prepared in core
// first, shown with core's consequences (or the plan as core read it), and confirmed after a short
// guard, the pattern of the control level chooser (src/setup/cards/controlLevel.tsx). Nothing here
// decides: core composes the terms, checks them against the grants again at confirm, and records.
// Data sources (Rule 7): see ./autonomyModes.ts.
// =====================================================================
import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { HicDefaultView, HicEnvelopeView } from "../hic";
import {
  DEFAULT_SAFE_HOURS,
  MODE_COPY,
  MODES_TODAY,
  PLAN_CARD_TITLE,
  PLAN_FORMAT_HINT,
  PLAN_TEMPLATE,
  SAFE_HOURS,
  confirmSwitch,
  endsText,
  modeOf,
  planCardBody,
  preparePlan,
  prepareSafe,
  switchToAsk,
  type AutonomyMode,
  type ModesIo,
  type PreparedSwitch,
} from "./autonomyModes";

/** How long a fresh confirmation ignores Confirm (ms), as the level chooser. */
export const MODE_CONFIRM_GUARD_MS = 500;

const MODES: readonly AutonomyMode[] = ["ask", "safe", "plan"];
const reason = (e: unknown) => (e instanceof Error && e.message ? e.message : String(e));

export function AutonomyModesPanel({ io }: { io: ModesIo }) {
  const uid = useId();
  const [def, setDef] = useState<HicDefaultView | null>(null);
  const [envs, setEnvs] = useState<HicEnvelopeView[]>([]);
  const [readError, setReadError] = useState<string | null>(null);
  const [choice, setChoice] = useState<AutonomyMode | null>(null);
  const [hours, setHours] = useState(DEFAULT_SAFE_HOURS);
  const [planText, setPlanText] = useState(PLAN_TEMPLATE);
  const [pending, setPending] = useState<PreparedSwitch | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const readFrom = useRef(0);
  const summary = useRef<HTMLHeadingElement | null>(null);

  const refresh = useCallback(async () => {
    try {
      const [d, e] = await Promise.all([io.defaultGet(), io.envelopeList()]);
      setDef(d);
      setEnvs(Array.isArray(e) ? e : []);
      setReadError(null);
    } catch (e) {
      setReadError(`Your mode could not be read from core: ${reason(e)}`);
    }
  }, [io]);
  useEffect(() => {
    void refresh();
  }, [refresh]);
  useEffect(() => {
    if (!pending) return;
    readFrom.current = io.now() + MODE_CONFIRM_GUARD_MS;
    summary.current?.focus();
  }, [pending, io]);

  const now = io.now();
  const current = modeOf(def, envs, now);
  const picked = choice ?? current.mode;
  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setDone(null);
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
      if (picked === "ask") {
        await switchToAsk(io);
        setChoice(null);
        setDone("Your agent asks you before each action again.");
        await refresh();
        return;
      }
      setPending(picked === "safe" ? await prepareSafe(io, hours, def) : await preparePlan(io, planText, def));
    });
  const confirm = () =>
    run(async () => {
      if (!pending || io.now() < readFrom.current) return;
      await confirmSwitch(io, pending);
      setPending(null);
      setChoice(null);
      setDone(pending.kind === "safe" ? "Auto for safe actions is on." : "Your plan is approved.");
      await refresh();
    });
  const revoke = (id: string) =>
    run(async () => {
      await io.envelopeRevoke(id);
      setDone("Revoked. Your agent asks you again before its next action. A command already running is not stopped; it finishes.");
      await refresh();
    });

  const box = { border: "1px solid var(--line-1)", borderRadius: 8, padding: 12, display: "flex", flexDirection: "column" as const, gap: 8 };
  return (
    <section className="surface" data-testid="autonomy-modes" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }} aria-labelledby={`${uid}-h`}>
      <span className="eyebrow" id={`${uid}-h`}>
        How your agent asks
      </span>
      {readError ? (
        <p role="alert" style={{ margin: 0, fontSize: 12.5, color: "var(--warn)" }}>
          {readError}
        </p>
      ) : (
        <p data-testid="autonomy-mode-now" style={{ margin: 0, fontSize: 13 }}>
          Now: <strong>{MODE_COPY[current.mode].name}</strong>
          {current.envelope ? `, ${endsText(current.envelope.expiresAtMs, now)}` : ""}
          {def?.level === "2" && !current.envelope ? ". Your limits have ended, so your agent asks each time." : "."}
          {/* 0.6.4: core renews the safe mode while the member uses Core (hic_mode_safe_renew). */}
          {current.mode === "safe" ? " It renews while you use Core; Revoke below ends it at once." : ""}
        </p>
      )}

      {pending ? (
        <div style={box} data-testid="autonomy-mode-confirm">
          {pending.kind === "plan" ? (
            <>
              <h3 ref={summary} tabIndex={-1} style={{ margin: 0, fontSize: 14 }}>
                {PLAN_CARD_TITLE}
              </h3>
              <p style={{ margin: 0, fontSize: 12.5 }}>{planCardBody(pending.plan.plan.hours)}</p>
              <p style={{ margin: 0, fontSize: 12.5 }}>
                <strong>Goal:</strong> {pending.plan.plan.goal}
              </p>
              <ol data-testid="plan-steps" style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
                {pending.plan.plan.steps.map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ol>
              <p style={{ margin: 0, fontSize: 12.5 }}>
                <strong>Folders:</strong> {pending.plan.plan.folders.join(", ")}
              </p>
              <p style={{ margin: 0, fontSize: 12.5 }}>
                <strong>Without asking:</strong> {pending.plan.plan.actions.join(", ")}
              </p>
              {pending.plan.plan.stillAsks.length > 0 && (
                <p data-testid="plan-still-asks" style={{ margin: 0, fontSize: 12.5 }}>
                  <strong>Still asks you:</strong> {pending.plan.plan.stillAsks.join(", ")}
                </p>
              )}
            </>
          ) : (
            <h3 ref={summary} tabIndex={-1} style={{ margin: 0, fontSize: 14 }}>
              Turn on Auto for safe actions for {pending.safe.hours === 1 ? "1 hour" : `${pending.safe.hours} hours`}?
            </h3>
          )}
          <p style={{ margin: 0, fontSize: 12.5 }}>Core says this changes:</p>
          <ul data-testid="mode-consequences" style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
            {(pending.kind === "plan" ? pending.plan.confirmation : pending.safe.confirmation).consequences.map((c, i) => (
              <li key={`e${i}`}>{c}</li>
            ))}
            {pending.level?.consequences.map((c, i) => <li key={`l${i}`}>{c}</li>)}
          </ul>
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
            <button className="btn btn-ghost btn-sm" disabled={busy} onClick={() => setPending(null)}>
              Back
            </button>
            <button className="btn btn-primary btn-sm" data-testid="mode-confirm" disabled={busy} onClick={() => void confirm()}>
              {pending.kind === "plan" ? "Approve the plan" : "Turn on"}
            </button>
          </div>
        </div>
      ) : (
        <>
          <fieldset style={{ border: "none", margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
            <legend style={{ fontSize: 13, marginBottom: 6 }}>Pick a mode</legend>
            {MODES.map((m) => (
              <label key={m} htmlFor={`${uid}-${m}`} style={{ display: "flex", gap: 8, alignItems: "flex-start", fontSize: 12.5 }}>
                <input id={`${uid}-${m}`} type="radio" name={`${uid}-mode`} value={m} checked={picked === m} onChange={() => setChoice(m)} />
                <span>
                  <strong>{MODE_COPY[m].name}</strong>. {MODE_COPY[m].what}
                </span>
              </label>
            ))}
          </fieldset>
          {picked === "safe" && (
            <label style={{ fontSize: 12.5, display: "flex", gap: 8, alignItems: "center" }}>
              For
              <select aria-label="How long" value={hours} onChange={(e) => setHours(Number(e.target.value))}>
                {SAFE_HOURS.map((h) => (
                  <option key={h} value={h}>
                    {h === 1 ? "1 hour" : `${h} hours`}
                  </option>
                ))}
              </select>
            </label>
          )}
          {picked === "plan" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
              <label htmlFor={`${uid}-plan`} style={{ fontSize: 12.5 }}>
                Write the plan
              </label>
              <textarea id={`${uid}-plan`} data-testid="plan-text" rows={9} value={planText} onChange={(e) => setPlanText(e.target.value)} style={{ font: "inherit", fontSize: 12.5 }} />
              <span style={{ fontSize: 11.5, color: "var(--tx-3)" }}>{PLAN_FORMAT_HINT}</span>
            </div>
          )}
          <div style={{ display: "flex", justifyContent: "flex-end" }}>
            <button className="btn btn-primary btn-sm" data-testid="mode-review" disabled={busy || (picked === current.mode && picked === "ask")} onClick={() => void review()}>
              {picked === "ask" ? "Switch to Ask each time" : picked === "safe" ? "Review" : "Check the plan"}
            </button>
          </div>
        </>
      )}

      {error && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          {error}
        </p>
      )}
      {done && (
        <p role="status" style={{ margin: 0, fontSize: 12, color: "var(--tx-2)" }}>
          {done}
        </p>
      )}

      {envs.filter((e) => e.expiresAtMs > now).length > 0 && (
        <div style={box} data-testid="envelope-list">
          <span style={{ fontSize: 12.5 }}>Limits in force</span>
          {envs
            .filter((e) => e.expiresAtMs > now)
            .map((e) => (
              <div key={e.id} style={{ display: "flex", justifyContent: "space-between", gap: 8, fontSize: 12 }}>
                <span>
                  {e.sessionId === null ? "Every new session" : `Session ${e.sessionId}`}: {e.actionClasses.join(", ")} in {e.scopeRoots.join(", ") || "no folder"}; {e.opsUsed} of {e.maxOps} actions used; {endsText(e.expiresAtMs, now)}
                </span>
                <button className="btn btn-ghost btn-sm" disabled={busy} onClick={() => void revoke(e.id)}>
                  Revoke
                </button>
              </div>
            ))}
        </div>
      )}
      <span style={{ fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.5 }}>{MODES_TODAY}</span>
    </section>
  );
}
