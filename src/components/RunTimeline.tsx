// =====================================================================
// RunTimeline: the steps Hermes took for one reply, and what the answer read (FL design board 01).
//
// Rows come only from the reply's RunRecord (src/agent/runTimeline.ts), which the send path writes
// from the turn's real events. The running row is the only one that may animate (an opacity pulse,
// removed under prefers-reduced-motion by the .run-pulse rule in tokens.css). State is never told
// by colour alone: each row has a glyph and a visible word.
//
// 0.6.0 L4-WP16 (AR-E6.3): a finished run is one quiet line that names its steps in order and
// starts collapsed (a run that ends on screen folds into it); a live run stays open. A step with
// detail is its own card (<details>, the detail rendered through Markdown, so code shows in a code
// block). A refused or failed step is never hidden: while the run is collapsed it shows outside
// the fold.
// 0.6.4 (UX-DECLUTTER-064): in the chat's Simple view (src/components/chatView.ts) a finished run
// shows only its refused or failed steps, and nothing when there are none; a live run is the same
// card with Stop in both views.
// =====================================================================
import { useEffect, useRef, useState } from "react";
import { Markdown } from "./Markdown";
import { Unknown, UNKNOWN_GLYPH } from "../fl/primitives";
import { durationReason, formatDuration, receiptsOf, runSummary, stepLabel, STATE_WORD, type RunRecord, type RunStep } from "../agent/runTimeline";

const RING: Record<RunStep["state"], string> = {
  running: "var(--warn)",
  done: "var(--ok)",
  refused: "var(--danger)",
  failed: "var(--danger)",
  stopped: "var(--line-2)",
};
const GLYPH: Record<RunStep["state"], string> = { running: "", done: "✓", refused: "⊘", failed: "!", stopped: "–" };

function StepRow({ st }: { st: RunStep }) {
  const filled = st.state === "done" || st.state === "refused" || st.state === "failed";
  const dur = formatDuration(st.durationMs);
  const why = durationReason(st);
  // 0.6.4: a step that started and finished between two updates (a fast or refused tool call)
  // ran normally; it only has no measured time. A plain dash with the reason as its tooltip, not
  // a visible "unknown" label that reads like a fault.
  const together = st.timing === "events" && st.state !== "stopped" && st.state !== "running";
  const durTitle = st.timing === "model" ? "model time, reported by the model server" : st.timing === "core" ? "timed by Citrate Core" : "time between the events as this app received them";
  const label = (
    <>
      {stepLabel(st)}
      {st.state !== "done" && <span style={{ color: "var(--tx-3)" }}> · {STATE_WORD[st.state]}</span>}
      {st.state === "done" && <span className="sr-only"> · done</span>}
    </>
  );
  return (
    <li data-testid="run-step" data-state={st.state} data-kind={st.kind} style={{ display: "grid", gridTemplateColumns: "22px minmax(0,1fr) auto", gap: 8, padding: "5px 12px", alignItems: "start" }}>
      <span
        aria-hidden
        className={st.state === "running" ? "run-pulse" : undefined}
        style={{ width: 15, height: 15, marginTop: 2, borderRadius: 999, border: "1.6px solid " + RING[st.state], background: filled ? RING[st.state] : "transparent", display: "inline-flex", alignItems: "center", justifyContent: "center", color: "var(--srf-2)", fontSize: 9.5, lineHeight: 1 }}
      >
        {GLYPH[st.state]}
      </span>
      <span style={{ display: "flex", flexDirection: "column", gap: 2, minWidth: 0 }}>
        {st.detail ? (
          <details className="run-step-card">
            <summary style={{ fontSize: 12.5, color: "var(--tx-1)", cursor: "pointer" }}>{label}</summary>
            <div style={{ fontSize: 11.5, color: "var(--tx-2)", overflowWrap: "anywhere" }}>
              <Markdown text={st.detail} />
            </div>
          </details>
        ) : (
          <span style={{ fontSize: 12.5, color: "var(--tx-1)" }}>{label}</span>
        )}
        {st.block !== undefined && (
          <span style={{ fontSize: 11.5, color: "var(--tx-3)" }}>
            {st.block === null ? (
              <>
                Block: <Unknown reason={st.blockReason ?? "the block was not reported"} />
              </>
            ) : (
              `Read at block ${st.block.toLocaleString("en-US")}${st.blockSource ? ` (${st.blockSource})` : ""}`
            )}
          </span>
        )}
      </span>
      <span className="mono" data-testid="run-step-duration" title={dur ? durTitle : why ?? undefined} style={{ fontSize: 10.5, color: "var(--tx-3)", whiteSpace: "nowrap" }}>
        {dur ? dur : together && why ? <span title={why} aria-label={"no duration: " + why}>{UNKNOWN_GLYPH}</span> : why ? <Unknown reason={why} /> : null}
      </span>
    </li>
  );
}

/** The quiet line of a finished run: its step count and the first three steps by name. */
export function stepsLine(run: RunRecord): string {
  const n = run.steps.length;
  const names = run.steps.slice(0, 3).map(stepLabel);
  return `${n} ${n === 1 ? "step" : "steps"} · ${names.join(", ")}${n > 3 ? ", …" : ""}`;
}

/** The run card above a reply: live steps while it runs, collapsible once it has ended. */
export function RunTimeline({ run, onStop, simple = false }: { run: RunRecord; onStop?: () => void; simple?: boolean }) {
  const live = run.outcome === null;
  const [open, setOpen] = useState(live);
  // A run that ends while on screen folds into its quiet line.
  const wasLive = useRef(live);
  useEffect(() => {
    if (wasLive.current && !live) setOpen(false);
    wasLive.current = live;
  }, [live]);
  const { title, meta } = runSummary(run);
  if (run.steps.length === 0 && !live) return null;
  if (simple && !live) {
    // Simple view: a finished run is not shown, except the steps that were refused or failed.
    const bad = run.steps.filter((st) => st.state === "refused" || st.state === "failed");
    if (bad.length === 0) return null;
    return (
      <section data-testid="run-timeline" data-view="simple" aria-label="Steps that were refused or failed" style={{ border: "1px solid var(--line-1)", borderRadius: 8, background: "var(--srf-1)" }}>
        <ul data-testid="run-problems" style={{ listStyle: "none", margin: 0, padding: "4px 0" }}>
          {bad.map((st) => (
            <StepRow key={st.id} st={st} />
          ))}
        </ul>
      </section>
    );
  }
  const shown = live || open;
  const problems = shown ? [] : run.steps.filter((st) => st.state === "refused" || st.state === "failed");
  return (
    <section data-testid="run-timeline" aria-label="Steps Hermes took" style={{ border: "1px solid var(--line-1)", borderRadius: 8, background: "var(--srf-1)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 10, padding: "6px 12px", borderBottom: shown && run.steps.length > 0 ? "1px solid var(--line-1)" : "none", flexWrap: "wrap" }}>
        <span className="mono" style={{ fontSize: 10, letterSpacing: ".1em", textTransform: "uppercase", color: "var(--tx-2)" }}>
          {title}
        </span>
        <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
          {meta}
        </span>
        {!shown && (
          <span data-testid="run-summary" style={{ fontSize: 12, color: "var(--tx-2)", minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
            {stepsLine(run)}
          </span>
        )}
        <span style={{ flex: 1 }}></span>
        {live && onStop && (
          <button type="button" className="btn btn-sm btn-danger" data-testid="run-stop" onClick={onStop} aria-keyshortcuts="Escape">
            Stop · Esc
          </button>
        )}
        {!live && (
          <button type="button" className="btn btn-ghost btn-sm" data-testid="run-toggle" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
            {open ? "Hide steps" : "Show steps"}
          </button>
        )}
      </div>
      {shown && run.steps.length > 0 && (
        <ol aria-label="Steps" style={{ listStyle: "none", margin: 0, padding: "4px 0" }}>
          {run.steps.map((st) => (
            <StepRow key={st.id} st={st} />
          ))}
        </ol>
      )}
      {problems.length > 0 && (
        <ul data-testid="run-problems" aria-label="Steps that were refused or failed" style={{ listStyle: "none", margin: 0, padding: "4px 0", borderTop: "1px solid var(--line-1)" }}>
          {problems.map((st) => (
            <StepRow key={st.id} st={st} />
          ))}
        </ul>
      )}
    </section>
  );
}

/** What the answer read, under the reply. Chain reads name the block the read ran at. */
export function RunReceipts({ run }: { run: RunRecord | undefined }) {
  const receipts = receiptsOf(run);
  if (receipts.length === 0) return null;
  return (
    <details data-testid="run-receipts" style={{ fontSize: 12 }}>
      <summary className="btn btn-ghost btn-sm" style={{ display: "inline-flex" }}>
        Sources ({receipts.length})
      </summary>
      <ul style={{ margin: "4px 0 0", paddingLeft: 18, color: "var(--tx-2)", lineHeight: 1.6 }}>
        {receipts.map((r, i) => (
          <li key={i} data-testid="run-receipt" data-status={r.status}>
            {r.label} <span className="mono" style={{ color: "var(--tx-3)", fontSize: 11 }}>{r.tool}</span>
            {r.status === "refused" && " · refused, nothing was run"}
            {r.status === "failed" && " · the read failed"}
            {r.chain && r.status === "ok" && (r.block ? (
              ` · at block ${r.block.toLocaleString("en-US")}${r.blockSource ? ` (${r.blockSource})` : ""}`
            ) : (
              <>
                {" · block "}
                <Unknown reason={r.blockReason ?? "the block was not reported"} />
              </>
            ))}
          </li>
        ))}
      </ul>
    </details>
  );
}
