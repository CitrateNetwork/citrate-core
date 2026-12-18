// =====================================================================
// citrate-core: the Full autonomy panel (0.6.3 AI-7), on Agent settings, 1 · Switches, under the
// mode switch. Screen 1: the warning, the agents (only those with a signed profile), the hours, the
// messages box and the typed phrase. Screen 2: core's consequences and what always asks, then
// confirm after a short guard. While on: when it ends and Stop. Nothing here decides; core checks,
// records and enforces. Data sources (Rule 7): see ./fullAutonomy.ts.
// =====================================================================
import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { RuntimeProfileView } from "../hicRuntimeProfile";
import {
  DEFAULT_FULL_HOURS,
  FULL_HOURS,
  FULL_RUNTIMES,
  MESSAGES_LABEL,
  OFF,
  TYPED_PHRASE,
  WARN_BODY,
  WARN_TITLE,
  confirmBody,
  confirmTitle,
  leftText,
  pickable,
  typedOk,
  type FullAutonomyConfirmation,
  type FullAutonomyIo,
  type FullAutonomyView,
} from "./fullAutonomy";

/** How long a fresh confirmation ignores Confirm (ms), as the level chooser. */
export const FULL_CONFIRM_GUARD_MS = 500;

const reason = (e: unknown) => (e instanceof Error && e.message ? e.message : String(e));

export function FullAutonomyPanel({ io }: { io: FullAutonomyIo }) {
  const uid = useId();
  const [view, setView] = useState<FullAutonomyView>(OFF);
  const [profiles, setProfiles] = useState<Record<string, RuntimeProfileView>>({});
  const [picked, setPicked] = useState<string[]>([]);
  const [hours, setHours] = useState(DEFAULT_FULL_HOURS);
  const [messages, setMessages] = useState(false);
  const [typed, setTyped] = useState("");
  const [pending, setPending] = useState<FullAutonomyConfirmation | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const readFrom = useRef(0);
  const title = useRef<HTMLHeadingElement | null>(null);

  const refresh = useCallback(async () => {
    try {
      setView(await io.status());
    } catch (e) {
      setError(`Full autonomy could not be read from core: ${reason(e)}`);
    }
    const got: Record<string, RuntimeProfileView> = {};
    for (const r of FULL_RUNTIMES) {
      try {
        got[r.id] = await io.profile(r.id);
      } catch {
        // An unreadable profile cannot be picked; core refuses it too.
      }
    }
    setProfiles(got);
    setPicked((p) => p.filter((id) => pickable(got[id])));
  }, [io]);
  useEffect(() => {
    void refresh();
  }, [refresh]);
  useEffect(() => {
    if (!pending) return;
    readFrom.current = io.now() + FULL_CONFIRM_GUARD_MS;
    title.current?.focus();
  }, [pending, io]);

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
  const review = () => run(async () => setPending(await io.prepare({ runtimes: picked, hours, messages, typed })));
  const confirm = () =>
    run(async () => {
      if (!pending || io.now() < readFrom.current) return;
      setView(await io.confirm(pending.id));
      setPending(null);
      setTyped("");
      setDone("Full autonomy is on.");
    });
  const cancel = () =>
    run(async () => {
      if (pending) await io.discard(pending.id);
      setPending(null);
    });
  const stop = () =>
    run(async () => {
      const s = await io.stop();
      setView(s.view);
      setDone(s.recordError ? `Full autonomy is off. Its record could not be written: ${s.recordError}` : "Full autonomy is off. Your agent asks you again before it acts.");
    });

  const now = io.now();
  const box = { border: "1px solid var(--warn)", borderRadius: 8, padding: 12, display: "flex", flexDirection: "column" as const, gap: 8 };
  const p = { margin: 0, fontSize: 12.5 } as const;
  const ends = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return (
    <section className="surface" data-testid="full-autonomy" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }} aria-labelledby={`${uid}-h`}>
      <span className="eyebrow" id={`${uid}-h`}>
        Full autonomy
      </span>
      {view.on && view.endsAtMs ? (
        <div style={box} data-testid="full-autonomy-on">
          <p style={{ ...p, color: "var(--warn)" }}>
            <strong>Full autonomy is on</strong> for {view.runtimes.map((r) => FULL_RUNTIMES.find((x) => x.id === r.runtimeId)?.name ?? r.runtimeId).join(", ")} until {ends(view.endsAtMs)} ({leftText(view.endsAtMs, now)}).
            {view.messages ? " It may send messages as you." : " Sending messages as you still asks."}
          </p>
          <div style={{ display: "flex", justifyContent: "flex-end" }}>
            <button className="btn btn-primary btn-sm" data-testid="full-autonomy-stop" disabled={busy} onClick={() => void stop()}>
              Stop full autonomy
            </button>
          </div>
        </div>
      ) : pending ? (
        <div style={box} data-testid="full-autonomy-confirm">
          <h3 ref={title} tabIndex={-1} style={{ margin: 0, fontSize: 14 }}>
            {confirmTitle(pending.hours)}
          </h3>
          <p style={p}>{confirmBody(ends(now + pending.hours * 3_600_000))}</p>
          <p style={p}>Core says this changes:</p>
          <ul data-testid="full-autonomy-consequences" style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
            {pending.consequences.map((c, i) => (
              <li key={i}>{c}</li>
            ))}
          </ul>
          <p style={p}>Still asks you, always:</p>
          <ul data-testid="full-autonomy-always-asks" style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
            {pending.alwaysAsks.map((c, i) => (
              <li key={i}>{c}</li>
            ))}
          </ul>
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
            <button className="btn btn-ghost btn-sm" disabled={busy} onClick={() => void cancel()}>
              Cancel
            </button>
            <button className="btn btn-primary btn-sm" data-testid="full-autonomy-confirm-btn" disabled={busy} onClick={() => void confirm()}>
              Turn on full autonomy
            </button>
          </div>
        </div>
      ) : (
        <>
          <h3 style={{ margin: 0, fontSize: 14 }}>{WARN_TITLE}</h3>
          {WARN_BODY.map((t, i) => (
            <p key={i} style={p}>
              {t}
            </p>
          ))}
          <fieldset style={{ border: "none", margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 6 }}>
            <legend style={{ fontSize: 13, marginBottom: 4 }}>Which agents</legend>
            {FULL_RUNTIMES.map((r) => {
              const ok = pickable(profiles[r.id]);
              return (
                <label key={r.id} style={{ display: "flex", gap: 8, alignItems: "center", fontSize: 12.5, opacity: ok ? 1 : 0.6 }}>
                  <input
                    type="checkbox"
                    data-testid={`full-autonomy-runtime-${r.id}`}
                    disabled={!ok}
                    checked={picked.includes(r.id)}
                    onChange={(e) => setPicked((x) => (e.target.checked ? [...x, r.id] : x.filter((y) => y !== r.id)))}
                  />
                  {r.name}
                  {!ok && <span style={{ color: "var(--tx-3)" }}> (sign its profile first; Full autonomy stays inside it)</span>}
                </label>
              );
            })}
          </fieldset>
          <label style={{ fontSize: 12.5, display: "flex", gap: 8, alignItems: "center" }}>
            For
            <select aria-label="How long" value={hours} onChange={(e) => setHours(Number(e.target.value))}>
              {FULL_HOURS.map((h) => (
                <option key={h} value={h}>
                  {h === 1 ? "1 hour" : `${h} hours`}
                </option>
              ))}
            </select>
            , then it turns itself off.
          </label>
          <label style={{ fontSize: 12.5, display: "flex", gap: 8, alignItems: "center" }}>
            <input type="checkbox" data-testid="full-autonomy-messages" checked={messages} onChange={(e) => setMessages(e.target.checked)} />
            {MESSAGES_LABEL}
          </label>
          <label htmlFor={`${uid}-typed`} style={{ fontSize: 12.5 }}>
            Type <strong>{TYPED_PHRASE}</strong> to show you read this
          </label>
          <input id={`${uid}-typed`} data-testid="full-autonomy-typed" value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" spellCheck={false} style={{ font: "inherit", fontSize: 12.5 }} />
          <div style={{ display: "flex", justifyContent: "flex-end" }}>
            <button className="btn btn-primary btn-sm" data-testid="full-autonomy-review" disabled={busy || picked.length === 0 || !typedOk(typed)} onClick={() => void review()}>
              Review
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
    </section>
  );
}
