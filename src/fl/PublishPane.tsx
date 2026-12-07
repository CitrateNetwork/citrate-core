// =====================================================================
// citrate-core 0.6.0 (L8-WP09b): Datasets › Publish.
//
// Publishing is irreversible, so it is the member's explicit decision on a card that says a CID
// cannot be recalled, never automatic (the same rules as Hermes's fl_dataset_publish_propose,
// datasetPublishTool.ts):
//  1. core's fl_dataset_publish_preview names every reason it refuses (license, sources without a
//     license, the PII scan of exactly these rows, personal data, Public only in this build). Any
//     refusal is listed and there is no publish button;
//  2. the card states what leaves this device and that it cannot be undone;
//  3. core's fl_dataset_publish writes the publish version, adds the bundle to this node's IPFS
//     and pins it, refusing a result whose content hash differs from the previewed one;
//  4. the DatasetRegistry row says the contract's state on this network (contractWords). On r1007
//     the address book does not pin it, so the row says "Not available yet on this network".
// =====================================================================
import { useEffect, useState } from "react";
import type { FlDataset, FlDatasetsDomain, FlPublication, FlPublishPreview } from "./datasetTypes";
import { latestVersion } from "./DatasetLibrary";
import { Card, KV, Note } from "./primitives";

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export const CANNOT_RECALL = "A published CID cannot be recalled. Deleting the dataset later does not remove it from IPFS or from anyone who pinned it.";

export function PublishPane({ ds, d, registry, toast, onPublished }: { ds: FlDatasetsDomain; d: FlDataset; registry: string; toast: (m: string) => void; onPublished: (dataset: string) => void }) {
  const v = latestVersion(d);
  const [license, setLicense] = useState(v?.license ?? "");
  const [pubs, setPubs] = useState<FlPublication[] | null>(null);
  const [pubsErr, setPubsErr] = useState<string | null>(null);
  const [check, setCheck] = useState<FlPublishPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    setCheck(null);
    setLicense(latestVersion(d)?.license ?? "");
    ds.published(d.id).then(
      (p) => live && setPubs(p),
      (e) => live && setPubsErr(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [ds, d]);

  const registryRow = (
    <span style={{ fontSize: 12.5 }} data-testid="ds-registry">
      DatasetRegistry: {registry}
    </span>
  );
  if (!v) return <Note>This dataset has no version that opens, so there is nothing to publish.</Note>;
  const done = pubs?.find((p) => p.version === v.version) ?? null;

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
    <div style={{ display: "flex", flexDirection: "column", gap: 10 }} data-testid="ds-publish">
      {pubsErr && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          This dataset's publications could not be read: {pubsErr}
        </p>
      )}
      {done ? (
        <Card testid="ds-published">
          <b style={{ fontWeight: 500, fontSize: 13 }}>Version {v.version} is on IPFS</b>
          <KV
            rows={[
              { k: "CID", v: <span className="mono">{done.cid}</span> },
              { k: "Manifest hash", v: <span className="mono">{done.manifestHash}</span> },
              { k: "License", v: done.license },
              { k: "Privacy", v: done.privacy },
            ]}
          />
          <Note>{CANNOT_RECALL}</Note>
        </Card>
      ) : check === null ? (
        <>
          <span style={{ fontSize: 13 }}>
            Publish version {v.version} of {d.name} to IPFS on this node. Core checks the license of every source and scans exactly these rows for private information first.
          </span>
          {v.containsPersonalData && <Note>This version contains personal data, so it can never be published publicly. Clean it first.</Note>}
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12 }}>
            License (an SPDX id, for example CC-BY-4.0)
            <input className="input mono" data-testid="ds-license" maxLength={64} value={license} onChange={(e) => setLicense(e.target.value)} />
          </label>
          <span style={{ fontSize: 12 }}>Privacy: Public, anyone with the CID can read every row. Members-only and group publishing need encrypted group files, which this build does not write.</span>
          <span>
            <button type="button" className="btn btn-sm" disabled={busy || license.trim() === "" || pubs === null} onClick={() => void run(async () => setCheck(await ds.publishPreview(d.id, v.version, license.trim(), "public")))}>
              Check before publishing
            </button>
          </span>
        </>
      ) : check.refusals.length > 0 ? (
        <Card testid="ds-publish-refused">
          <b style={{ fontWeight: 600, fontSize: 13 }}>Core refuses publishing version {check.version}</b>
          <ul style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
            {check.refusals.map((r) => (
              <li key={r}>{r}</li>
            ))}
          </ul>
          <span>
            <button type="button" className="btn btn-ghost btn-sm" onClick={() => setCheck(null)}>
              Back
            </button>
          </span>
        </Card>
      ) : (
        <Card testid="ds-publish-card">
          <b style={{ fontWeight: 600, fontSize: 13 }}>Publish to IPFS (cannot be undone)</b>
          <KV
            rows={[
              { k: "Dataset", v: `${check.name} v${check.version}: ${check.rows.toLocaleString("en-US")} rows from ${check.sources} sources` },
              { k: "License", v: check.license },
              { k: "Privacy", v: "Public: anyone with the CID can read every row" },
              { k: "PII scan", v: "passed on this device for exactly these rows" },
              { k: "Writes", v: `version ${check.version + 1} (the publish manifest), then adds it to IPFS on this node (${check.bundleBytes.toLocaleString("en-US")} bytes)` },
              { k: "On chain", v: "nothing: a DatasetRegistry record, where this network has one, is a separate signature" },
            ]}
          />
          {check.untrusted && <Note>Some rows were written by other people (collected pages).</Note>}
          <Note>{CANNOT_RECALL}</Note>
          <span style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  const out = await ds.publish(d.id, check.version, check.license, "public", check.contentHash);
                  setPubs([...(pubs ?? []), out.publication]);
                  setCheck(null);
                  toast(`Published to IPFS: ${out.publication.cid}`);
                  onPublished(d.id);
                })
              }
            >
              Publish to IPFS
            </button>
            <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => setCheck(null)}>
              Cancel
            </button>
          </span>
        </Card>
      )}
      {registryRow}
      {err && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          {err}
        </p>
      )}
    </div>
  );
}
