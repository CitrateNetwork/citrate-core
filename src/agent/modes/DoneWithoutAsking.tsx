// =====================================================================
// citrate-core: "Done without asking" (AUTONOMY-REVIEW 3.5 audit log; 0.6.3 AI-5, reused by AI-7).
//
// Every action the HIC engine allowed without a card is recorded in core's outbox before it ran
// (H-8): a `hic.decision` whose decision is `auto_within_budget` (inside an envelope, which is what
// a mode grants) or `auto_in_sandbox` (inside the sandbox). This lists those, newest first, with
// the tool and folder the record names. Reads (`auto_read_only`) are left out: they change nothing.
// Data source (Rule 7): `hic_records_list`, core's hash-chained outbox (src-tauri/src/hic_records.rs).
// A failed read says so; it never shows an empty list in its place.
// =====================================================================
import { useEffect, useState } from "react";
import type { HicRecordRow } from "../../surfaces/hermes/ControlsRecords";
import { BRIDGE_MODE } from "../../bridge/mode";
import { invoke } from "../../bridge/tauri/invoke";

/** Decisions that ran without asking the member. */
export const DONE_WITHOUT_ASKING: readonly string[] = ["auto_within_budget", "auto_in_sandbox"];
/** How many outbox records are read to find them. */
export const DONE_RECORDS_LIMIT = 200;
/** How many are shown. */
export const DONE_SHOWN = 50;

/** The app's read (stable, so the view reads once per mount); null outside the desktop app. */
export const appDoneRecords: ((limit: number) => Promise<HicRecordRow[]>) | null =
  BRIDGE_MODE === "tauri" ? (limit) => invoke<HicRecordRow[]>("hic_records_list", { limit }) : null;

export const doneWithoutAsking = (rows: readonly HicRecordRow[]): HicRecordRow[] =>
  rows
    .filter((r) => r.event.kind === "hic.decision" && DONE_WITHOUT_ASKING.includes(r.event.decision))
    .sort((a, b) => b.recordId - a.recordId)
    .slice(0, DONE_SHOWN);

const when = (ms: number) => new Date(ms).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
const basis = (d: string) => (d === "auto_in_sandbox" ? "in the sandbox" : "inside your limits");

export function DoneWithoutAsking({ records }: { records: ((limit: number) => Promise<HicRecordRow[]>) | null }) {
  const [rows, setRows] = useState<HicRecordRow[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    if (!records) return;
    let live = true;
    records(DONE_RECORDS_LIMIT).then(
      (r) => live && setRows(doneWithoutAsking(Array.isArray(r) ? r : [])),
      (e) => live && setErr(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      live = false;
    };
  }, [records]);
  const para = { margin: 0, fontSize: 12, color: "var(--tx-3)" } as const;
  return (
    <section className="surface" data-testid="done-without-asking" data-source="hic_records_list" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 8 }}>
      <span className="eyebrow">Done without asking</span>
      {!records ? (
        <p style={para}>These records live in the desktop app.</p>
      ) : err ? (
        <p role="alert" style={{ ...para, color: "var(--warn)" }}>
          The records could not be read (hic_records_list): {err}
        </p>
      ) : rows === null ? (
        <p style={para}>Reading the records…</p>
      ) : rows.length === 0 ? (
        <p style={para}>Nothing yet. Each action your agent takes without asking is recorded here before it runs.</p>
      ) : (
        <ul style={{ margin: 0, paddingLeft: 18, fontSize: 12, display: "flex", flexDirection: "column", gap: 4 }}>
          {rows.map((r) => (
            <li key={r.recordId}>
              <span className="mono" style={{ color: "var(--tx-3)" }}>
                {when(r.atMs)}
              </span>{" "}
              {r.event.subject} <span style={{ color: "var(--tx-3)" }}>({basis(r.event.decision)})</span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
