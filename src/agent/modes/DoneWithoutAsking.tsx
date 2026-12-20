// =====================================================================
// citrate-core: "Done without asking" (AUTONOMY-REVIEW 3.5 audit log; 0.6.3 AI-5, reused by AI-7).
//
// Every action the HIC engine allowed without a card is recorded in core's outbox before it ran
// (H-8): a `hic.decision` whose decision is `auto_within_budget` (inside an envelope, which is what
// a mode grants) or `auto_in_sandbox` (inside the sandbox), and spending inside a budget the member
// set (`escalation.spend` and `faucet.topup` with `auto_within_budget`). This lists those, newest
// first, with what the record names. Reads (`auto_read_only`) are left out: they change nothing.
// One call returns at most core's LIST_MAX (500) records with no paging, so a full window says
// plainly that older records are not shown, and a list longer than shown says how many were found.
// Data source (Rule 7): `hic_records_list`, core's hash-chained outbox (src-tauri/src/hic_records.rs).
// A failed read says so; it never shows an empty list in its place.
// =====================================================================
import { useEffect, useState } from "react";
import type { HicRecordRow } from "../../surfaces/hermes/ControlsRecords";
import { BRIDGE_MODE } from "../../bridge/mode";
import { invoke } from "../../bridge/tauri/invoke";

/** Decisions that ran without asking the member. */
export const DONE_WITHOUT_ASKING: readonly string[] = ["auto_within_budget", "auto_in_sandbox"];
/** Spending the member set a budget for; inside it, it runs without asking. */
export const SPEND_KINDS: readonly string[] = ["escalation.spend", "faucet.topup"];
/** How many outbox records are read to find them: the most one `hic_records_list` call returns. */
export const DONE_RECORDS_LIMIT = 500;
/** How many are shown. */
export const DONE_SHOWN = 50;

/** The app's read (stable, so the view reads once per mount); null outside the desktop app. */
export const appDoneRecords: ((limit: number) => Promise<HicRecordRow[]>) | null =
  BRIDGE_MODE === "tauri" ? (limit) => invoke<HicRecordRow[]>("hic_records_list", { limit }) : null;

const isSpend = (r: HicRecordRow) => SPEND_KINDS.includes(r.event.kind) && r.event.decision === "auto_within_budget";
const isDone = (r: HicRecordRow) => (r.event.kind === "hic.decision" && DONE_WITHOUT_ASKING.includes(r.event.decision)) || isSpend(r);

/** Every record of an action done without asking, newest first. */
export const allDoneWithoutAsking = (rows: readonly HicRecordRow[]): HicRecordRow[] => rows.filter(isDone).sort((a, b) => b.recordId - a.recordId);

export const doneWithoutAsking = (rows: readonly HicRecordRow[]): HicRecordRow[] => allDoneWithoutAsking(rows).slice(0, DONE_SHOWN);

const when = (ms: number) => new Date(ms).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
const basis = (r: HicRecordRow) => (isSpend(r) ? "within your spend budget" : r.event.decision === "auto_in_sandbox" ? "in the sandbox" : "inside your limits");

type Read = { rows: HicRecordRow[]; found: number; full: boolean };

export function DoneWithoutAsking({ records }: { records: ((limit: number) => Promise<HicRecordRow[]>) | null }) {
  const [read, setRead] = useState<Read | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    if (!records) return;
    let live = true;
    records(DONE_RECORDS_LIMIT).then(
      (r) => {
        if (!live) return;
        const got = Array.isArray(r) ? r : [];
        const all = allDoneWithoutAsking(got);
        setRead({ rows: all.slice(0, DONE_SHOWN), found: all.length, full: got.length >= DONE_RECORDS_LIMIT });
      },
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
      ) : read === null ? (
        <p style={para}>Reading the records…</p>
      ) : read.rows.length === 0 ? (
        <p style={para}>{read.full ? "Nothing in the newest records." : "Nothing yet."} Each action your agent takes without asking is recorded here before it runs.</p>
      ) : (
        <ul style={{ margin: 0, paddingLeft: 18, fontSize: 12, display: "flex", flexDirection: "column", gap: 4 }}>
          {read.rows.map((r) => (
            <li key={r.recordId}>
              <span className="mono" style={{ color: "var(--tx-3)" }}>
                {when(r.atMs)}
              </span>{" "}
              {r.event.subject} <span style={{ color: "var(--tx-3)" }}>({basis(r)})</span>
            </li>
          ))}
        </ul>
      )}
      {read && read.found > read.rows.length && (
        <p style={para} data-testid="done-count">
          Showing the newest {read.rows.length} of {read.found} found.
        </p>
      )}
      {read?.full && (
        <p style={para} data-testid="done-older">
          Older records are not shown: this reads the newest {DONE_RECORDS_LIMIT} records, the most one read returns.
        </p>
      )}
    </section>
  );
}
