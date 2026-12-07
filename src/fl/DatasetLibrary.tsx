// =====================================================================
// citrate-core 0.6.0 (L8-WP09a): the datasets on this device, their version chains, and
// cleaning with a diff.
//
// Data source (Rule 7): core's sealed dataset store (fl_datasets.rs) through the FlDatasetsDomain
// bridge: fl_dataset_list (every dataset, its versions oldest first, and whether its hash chain
// checks), fl_dataset_clean_preview (what a clean would change, writes nothing) and
// fl_dataset_clean_apply (only after the member accepts the diff; core recomputes the result and
// refuses one whose content hash differs). Accepting writes version N+1 and keeps N.
// =====================================================================
import { useState } from "react";
import type { FlCleanOp, FlCleanPreview, FlDataset, FlDatasetList, FlDatasetsDomain, FlDatasetVersion } from "./datasetTypes";
import { Card, Chip, KV, Note, shortHex } from "./primitives";

export function latestVersion(d: FlDataset): FlDatasetVersion | null {
  return d.versions.length ? d.versions[d.versions.length - 1] : null;
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** The left-pane rows: every dataset on this device, with its newest version and chain state. */
export function DatasetRows({ list, selected, onSelect }: { list: FlDatasetList; selected: string | null; onSelect: (id: string) => void }) {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }} data-testid="ds-list">
      {list.datasets.map((d) => {
        const v = latestVersion(d);
        const cur = d.id === selected;
        return (
          <button
            key={d.id}
            type="button"
            className="fl-card"
            aria-current={cur ? "page" : undefined}
            onClick={() => onSelect(d.id)}
            style={{ padding: "10px 12px", textAlign: "left", display: "flex", flexDirection: "column", gap: 4, color: "var(--tx-1)", border: cur ? "1px solid var(--accent-deep)" : undefined, cursor: "pointer" }}
          >
            <b style={{ fontWeight: 500, fontSize: 13 }}>{d.name}</b>
            <span style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              <Chip>{d.dataClass}</Chip>
              {v ? <Chip>v{v.version}</Chip> : <Chip tone="warn">no version opens</Chip>}
              {!d.chainOk && <Chip tone="warn">chain does not check</Chip>}
            </span>
          </button>
        );
      })}
      {list.unreadable.length > 0 && (
        <span style={{ fontSize: 12, color: "var(--warn)" }}>
          {list.unreadable.length} dataset folder{list.unreadable.length === 1 ? "" : "s"} could not be read: {list.unreadable.join(", ")}
        </span>
      )}
    </div>
  );
}

/** Every version of `d`, newest first, each with the hash of the one before it. */
export function VersionChain({ d }: { d: FlDataset }) {
  const vs = [...d.versions].reverse();
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="ds-chain">
      {!d.chainOk && (
        <p role="alert" style={{ margin: 0, fontSize: 12.5, color: "var(--warn)" }}>
          The version chain does not check: {d.chainProblem ?? "a version does not name the one before it"}. Do not offer this dataset to a round until it is fixed.
        </p>
      )}
      {vs.map((v) => (
        <Card key={v.version} testid={`ds-v${v.version}`}>
          <span style={{ display: "flex", gap: 8, alignItems: "baseline", flexWrap: "wrap" }}>
            <b style={{ fontWeight: 500, fontSize: 13 }}>Version {v.version}</b>
            <span className="fl-faint" style={{ fontSize: 11.5 }}>{new Date(v.createdAtMs).toISOString().slice(0, 16).replace("T", " ")} UTC</span>
            {v.containsPersonalData && <Chip tone="warn">contains personal data</Chip>}
          </span>
          <KV
            rows={[
              { k: "Rows", v: v.rows.toLocaleString("en-US"), mono: true },
              { k: "Sources", v: v.sources.toLocaleString("en-US"), mono: true },
              { k: "License", v: v.license ?? (v.unknownLicenseSources > 0 ? `not set (${v.unknownLicenseSources} source${v.unknownLicenseSources === 1 ? "" : "s"} state none)` : "not set") },
              { k: "Manifest hash", v: <span className="mono" title={v.manifestHash}>{shortHex(v.manifestHash, 10, 6)}</span> },
              { k: "Previous", v: v.prev ? <span className="mono" title={v.prev}>{shortHex(v.prev, 10, 6)}</span> : "none (first version)" },
            ]}
          />
        </Card>
      ))}
    </div>
  );
}

const CLEAN_STEPS: { op: FlCleanOp; label: string }[] = [
  { op: { op: "dedupe" }, label: "Remove duplicate rows" },
  { op: { op: "normalize" }, label: "Normalize whitespace and line endings" },
  { op: { op: "redact-secrets" }, label: "Redact keys, tokens and seed phrases" },
];

/** What a changed row's old text shows when the clean redacts secrets: the old text holds the
 * key, token or seed phrase being removed, so it is not put on screen (review of #1206). */
export const SECRET_HIDDEN = "(the old text is not shown: it holds a key, token or seed phrase this step redacts)";

/** Clean the newest version: pick steps, see the diff, accept (new version) or reject (nothing). */
export function CleanPane({ ds, d, onApplied, toast }: { ds: FlDatasetsDomain; d: FlDataset; onApplied: (v: FlDatasetVersion) => void; toast: (m: string) => void }) {
  const [picked, setPicked] = useState<Set<number>>(new Set([0]));
  const [preview, setPreview] = useState<FlCleanPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const base = latestVersion(d);
  if (!base) return <Note>This dataset has no version that opens, so there is nothing to clean.</Note>;
  const ops = CLEAN_STEPS.filter((_, i) => picked.has(i)).map((s) => s.op);
  const hidesSecrets = preview !== null && preview.ops.some((o) => o.op === "redact-secrets");

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setErr(null);
    try {
      await f();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10 }} data-testid="ds-clean">
      {preview === null ? (
        <>
          <span style={{ fontSize: 13 }}>Clean version {base.version}. You see every change as a diff first; accepting saves version {base.version + 1} and keeps version {base.version}.</span>
          <fieldset style={{ border: "none", padding: 0, margin: 0, display: "flex", flexDirection: "column", gap: 6 }}>
            <legend className="sr-only">Cleaning steps</legend>
            {CLEAN_STEPS.map((s, i) => (
              <label key={s.label} style={{ display: "flex", gap: 8, alignItems: "center", fontSize: 13 }}>
                <input
                  type="checkbox"
                  checked={picked.has(i)}
                  onChange={(e) => {
                    const n = new Set(picked);
                    if (e.target.checked) n.add(i);
                    else n.delete(i);
                    setPicked(n);
                  }}
                />
                {s.label}
              </label>
            ))}
          </fieldset>
          <span>
            <button type="button" className="btn btn-primary btn-sm" disabled={busy || ops.length === 0} onClick={() => void run(async () => setPreview(await ds.cleanPreview(d.id, base.version, ops)))}>
              Show the changes
            </button>
          </span>
        </>
      ) : (
        <Card testid="ds-clean-diff">
          <b style={{ fontWeight: 600, fontSize: 13 }}>
            {preview.removed} row{preview.removed === 1 ? "" : "s"} removed, {preview.changed} changed, {preview.kept} kept
          </b>
          <div style={{ display: "flex", flexDirection: "column", gap: 4, maxHeight: 260, overflow: "auto" }}>
            {preview.diff.map((r) => (
              <div key={`${r.index}-${r.kind}`} className="mono" style={{ fontSize: 11.5, whiteSpace: "pre-wrap", wordBreak: "break-word" }} data-kind={r.kind}>
                <span style={{ color: "var(--danger)" }}>
                  − row {r.index}: {hidesSecrets && r.kind === "changed" ? SECRET_HIDDEN : r.before}
                </span>
                {r.after !== null && (
                  <>
                    {"\n"}
                    <span style={{ color: "var(--ok)" }}>
                      + row {r.index}: {r.after}
                    </span>
                  </>
                )}
              </div>
            ))}
          </div>
          {preview.untrusted && <Note>Some rows came from the web; they are other people's content.</Note>}
          <span style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  const v = await ds.cleanApply(d.id, preview.baseVersion, preview.ops, preview.resultContentHash);
                  setPreview(null);
                  toast(`Saved version ${v.version}; version ${preview.baseVersion} is kept.`);
                  onApplied(v);
                })
              }
            >
              Accept and save version {preview.baseVersion + 1}
            </button>
            <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => setPreview(null)}>
              Reject
            </button>
          </span>
        </Card>
      )}
      {err && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          {err}
        </p>
      )}
    </div>
  );
}
