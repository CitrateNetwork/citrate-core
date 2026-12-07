// =====================================================================
// citrate-core: Groups › Rounds › Datasets (FL design board 08)
//
// Local first: nothing is shared unless a version is published. What this build has is core's
// training-set builder for verified Hermes conversations (fl_trajectories.rs: the consent switch,
// off by default, the count of assembled sets, and a build that returns path, sha256 and rows).
// Local files (L8-WP08a): a folder the member picks is read in place by core's fl_dataset_create
// (source folder), only inside an active read grant; the grant card opens first when none covers
// it (folderSource.ts). Version 1 is sealed on this device; nothing is uploaded.
// Collect from a site (L8-WP08b, SiteSource.tsx): core plans and checks the pages (robots.txt,
// allow and deny lists, license), the plan card lists every refused page with its reason, and only
// the member's tap here runs it; the pages are added to a dataset as a new version.
// Clean and publish run through Hermes (L8-WP16b: these panes say how):
//  - Clean with Hermes: fl_dataset_clean_propose shows each change as a HIC-1 diff card the member
//    accepts or rejects; accepting writes a new version and keeps the old one.
//  - Publish: fl_dataset_publish_propose, after core's gate (every source's license and the PII
//    scan of exactly those rows); the DatasetRegistry record opens in the wallet only where the
//    address book pins DatasetRegistry. There is no publish button on this pane.
// Versions (L8-WP09a, DatasetLibrary.tsx): every dataset in the sealed store (fl_dataset_list)
// with its version chain; a clean can also be previewed here as a diff, and accepting writes
// version N+1 and keeps N.
// Publish (L8-WP09b, PublishPane.tsx): core's publish gate (license, PII scan of these rows,
// personal data, Public only) names every refusal; when it passes, the member decides on a card
// that says a CID cannot be recalled, and core adds the bundle to this node's IPFS. The
// DatasetRegistry row is the contract's state on this network.
// =====================================================================
import { useEffect, useState } from "react";
import type { FlRoundsDomain, FlTrainingSet, FlTrajectoryStatus } from "../bridge/domains";
import { ModalDialog } from "../shell/ModalDialog";
import { contractWords, NOT_AVAILABLE, type FlNetworkState } from "./networkState";
import { Card, Chip, Eyebrow, KV, Note, shortHex, Unknown } from "./primitives";
import { TrajectoryConsent } from "./TrajectoryConsent";
import type { FlDatasetCreateOutcome } from "./datasetTypes";
import {
  DATA_CLASS_RE,
  desktopFolderSourceIo,
  folderConsentStatement,
  folderName,
  folderReadGranted,
  FOLDER_NEEDS_DESKTOP,
  type FolderSourceIo,
} from "./folderSource";
import { runForAgent, type FlRunReport } from "./collect";
import { desktopSiteSourceIo, SiteSource, type SiteSourceIo } from "./SiteSource";
import { bridge } from "../bridge";
import type { FlDatasetList, FlDatasetsDomain } from "./datasetTypes";
import { CleanPane, DatasetRows, VersionChain } from "./DatasetLibrary";
import { PublishPane } from "./PublishPane";

export type BuildSource = "files" | "traj" | "scrape";

export interface DatasetsViewProps {
  state: FlNetworkState;
  fl: FlRoundsDomain;
  toast: (m: string) => void;
  go: (route: string) => void;
  /** The Local files source (L8-WP08a); the desktop IO is used when not given. */
  folder?: FolderSourceIo;
  /** The Collect from a site source (L8-WP08b); the desktop IO is used when not given. */
  site?: SiteSourceIo;
  /** The sealed dataset store (L8-WP09a); the bridge's is used when not given. */
  ds?: FlDatasetsDomain;
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function DatasetsView({ state, fl, toast, go, folder, site, ds: dsGiven }: DatasetsViewProps) {
  const ds = dsGiven ?? bridge.flDatasets;
  const [st, setSt] = useState<FlTrajectoryStatus | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [built, setBuilt] = useState<FlTrainingSet | null>(null);
  const [pane, setPane] = useState<"overview" | "clean" | "publish">("overview");
  const [build, setBuild] = useState<BuildSource | null>(null);
  const [busy, setBusy] = useState(false);
  const [fio, setFio] = useState<FolderSourceIo | null>(folder ?? null);
  const [folderPath, setFolderPath] = useState<string | null>(null);
  const [dsName, setDsName] = useState("");
  const [dataClass, setDataClass] = useState("documents");
  const [grantAsk, setGrantAsk] = useState(false);
  const [buildErr, setBuildErr] = useState<string | null>(null);
  const [created, setCreated] = useState<FlDatasetCreateOutcome | null>(null);
  const [sio, setSio] = useState<SiteSourceIo | null>(site ?? null);
  const [collected, setCollected] = useState<FlRunReport | null>(null);
  const [lib, setLib] = useState<FlDatasetList | null>(null);
  const [libErr, setLibErr] = useState<string | null>(null);
  const [sel, setSel] = useState<string | null>(null);

  const loadLib = (want?: string) =>
    ds.list().then(
      (l) => {
        setLib(l);
        setLibErr(null);
        setSel((cur) => {
          const pick = want ?? cur;
          return pick && l.datasets.some((d) => d.id === pick) ? pick : (l.datasets[0]?.id ?? null);
        });
      },
      (e) => setLibErr(errText(e)),
    );
  useEffect(() => {
    void loadLib();
  }, [ds]);

  const refresh = () =>
    fl.trajectoryStatus().then(
      (s) => {
        setSt(s);
        setErr(s.loadError);
      },
      (e) => setErr(e instanceof Error ? e.message : String(e)),
    );
  useEffect(() => {
    void refresh();
  }, []);
  useEffect(() => {
    if (folder) return;
    let live = true;
    desktopFolderSourceIo().then(
      (x) => live && setFio(x),
      () => live && setFio(null),
    );
    return () => {
      live = false;
    };
  }, [folder]);
  useEffect(() => {
    if (site) return;
    let live = true;
    desktopSiteSourceIo().then(
      (x) => live && setSio(x),
      () => live && setSio(null),
    );
    return () => {
      live = false;
    };
  }, [site]);

  const onCollected = (r: FlRunReport) => {
    setCollected(r);
    void loadLib(r.version?.dataset);
    setCreated(null);
    setBuilt(null);
    setBuild(null);
    setPane("overview");
  };

  const pickFolder = async () => {
    if (!fio) return;
    setBuildErr(null);
    try {
      const p = await fio.pickFolder();
      if (!p) return;
      setFolderPath(p);
      setDsName(folderName(p));
      setGrantAsk(false);
    } catch (e) {
      setBuildErr("Could not open the folder picker: " + errText(e));
    }
  };

  const createFromFolder = async (x: FolderSourceIo, path: string) => {
    const name = dsName.trim();
    const out = await x.create({ name, dataClass, source: { kind: "folder", path }, consentStatement: folderConsentStatement(name, path) });
    setCreated(out);
    setCollected(null);
    void loadLib(out.version.dataset);
    setBuilt(null);
    setBuild(null);
    setFolderPath(null);
    setPane("overview");
    toast("Dataset built on this device from the folder.");
  };

  const buildFromFolder = async (grantFirst: boolean) => {
    if (!fio || !folderPath) return;
    const x = fio;
    const path = folderPath;
    setBusy(true);
    setBuildErr(null);
    try {
      if (grantFirst) {
        await x.grantRead(path);
        setGrantAsk(false);
      } else if (!folderReadGranted(await x.grantsView(), path)) {
        setGrantAsk(true);
        return;
      }
      await createFromFolder(x, path);
    } catch (e) {
      setBuildErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const doBuild = async () => {
    setBusy(true);
    setErr(null);
    try {
      setBuilt(await fl.buildTrainingSet(500));
      setBuild(null);
      toast("Training set built on this device.");
      await refresh();
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const count = st?.datasets ?? null;
  const registry = contractWords(state.contracts.DatasetRegistry).text;
  const consentOn = st?.settings.enabled === true;
  const folderReady = fio?.mode === "tauri" && folderPath !== null && dsName.trim() !== "" && dsName.trim().length <= 120 && DATA_CLASS_RE.test(dataClass);
  const selD = lib?.datasets.find((d) => d.id === sel) ?? null;
  const buildOff = busy || (build === "traj" ? !consentOn : build === "files" ? !folderReady || grantAsk : true);

  return (
    <div className="fl-cols" data-testid="datasets">
      <aside aria-label="Datasets" style={{ flex: "0 0 280px", borderRight: "1px solid var(--line-1)", padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <Eyebrow>On this device</Eyebrow>
          <span style={{ flex: 1 }} />
          <button type="button" className="btn btn-primary btn-sm" onClick={() => setBuild("traj")}>
            Build a dataset
          </button>
        </div>
        {err && (
          <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
            {err}
          </p>
        )}
        {st === null && !err ? (
          <span className="fl-muted" style={{ fontSize: 12.5 }}>
            Reading the datasets on this device.
          </span>
        ) : count === null ? (
          <span style={{ fontSize: 12.5 }}>
            Datasets: <Unknown reason="the training data store was not read" />
          </span>
        ) : count === 0 && !built && !(lib && lib.datasets.length > 0) ? (
          <Card testid="datasets-empty">
            <b style={{ fontWeight: 500, fontSize: 13 }}>No datasets yet</b>
            <span className="fl-muted" style={{ fontSize: 12 }}>
              Build one from verified Hermes conversations on this device.
            </span>
          </Card>
        ) : (
          <button type="button" className="fl-card" aria-current="page" style={{ padding: "10px 12px", textAlign: "left", display: "flex", flexDirection: "column", gap: 4, color: "var(--tx-1)", border: "1px solid var(--accent-deep)", cursor: "default" }}>
            <b style={{ fontWeight: 500, fontSize: 13 }}>Verified Hermes conversations</b>
            <span style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              <Chip>License not set</Chip>
              <Chip tone="ok">Redacted</Chip>
            </span>
            <span className="fl-muted" style={{ fontSize: 12 }}>
              {count ?? 0} training set{count === 1 ? "" : "s"} assembled on this device
            </span>
          </button>
        )}
        {lib && lib.datasets.length > 0 && <DatasetRows list={lib} selected={sel} onSelect={(id) => setSel(id)} />}
        {libErr && (
          <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
            The dataset store could not be read: {libErr}
          </p>
        )}
        <Note>Local first. Nothing is shared unless you publish a version.</Note>
      </aside>

      <section className="fl-main" aria-labelledby="ds-h">
        <div style={{ display: "flex", alignItems: "baseline", gap: 10, flexWrap: "wrap" }}>
          <h1 id="ds-h" className="fl-disp" style={{ fontSize: 22 }}>
            {created ? "Dataset from a folder" : selD && !built && !collected ? selD.name : built || (count ?? 0) > 0 ? "Verified Hermes conversations" : "Datasets"}
          </h1>
          {built && <span className="mono fl-faint" style={{ fontSize: 11.5 }}>sha256 {shortHex(built.sha256, 10, 6)}</span>}
        </div>
        <div role="tablist" aria-label="Dataset" style={{ display: "flex", gap: 4, borderBottom: "1px solid var(--line-1)" }}>
          {(
            [
              ["overview", "Overview"],
              ["clean", "Clean with Hermes"],
              ["publish", "Publish"],
            ] as const
          ).map(([id, label]) => (
            <button key={id} type="button" role="tab" aria-selected={pane === id} className="btn btn-sm btn-ghost" style={{ border: "none", borderBottom: pane === id ? "2px solid var(--accent)" : "2px solid transparent", borderRadius: 0 }} onClick={() => setPane(id)}>
              {label}
            </button>
          ))}
        </div>
        {pane === "overview" &&
          (collected ? (
            <>
              <KV
                rows={[
                  { k: "Dataset", v: collected.version ? <span className="mono">{`${collected.version.dataset} v${collected.version.version}`}</span> : "unchanged" },
                  { k: "Pages fetched", v: collected.pagesFetched.toLocaleString("en-US"), mono: true },
                  ...(collected.version ? [{ k: "Rows in this version", v: collected.version.rows.toLocaleString("en-US"), mono: true }] : []),
                ]}
              />
              <span className="fl-muted" style={{ fontSize: 12.5 }} data-testid="ds-collect-summary">
                {runForAgent(collected)}
              </span>
            </>
          ) : created ? (
            <>
              <KV
                rows={[
                  { k: "Dataset", v: <span className="mono">{created.version.dataset}</span> },
                  { k: "Version", v: String(created.version.version), mono: true },
                  { k: "Rows", v: created.version.rows.toLocaleString("en-US"), mono: true },
                  { k: "Files read", v: created.version.sources.toLocaleString("en-US"), mono: true },
                  { k: "Files without a stated license", v: created.version.unknownLicenseSources.toLocaleString("en-US"), mono: true },
                  { k: "Content hash", v: <span className="mono">{created.version.contentHash}</span> },
                ]}
              />
              {created.skipped.length > 0 && (
                <span className="fl-muted" style={{ fontSize: 12 }}>
                  Left out: {created.skipped.slice(0, 20).join(", ")}
                  {created.skipped.length > 20 ? ` and ${created.skipped.length - 20} more` : ""}
                </span>
              )}
              <Note>Read in place from the folder and sealed on this device as version 1. Nothing was uploaded.</Note>
            </>
          ) : built ? (
            <>
              <KV
                rows={[
                  { k: "Rows", v: built.examples.toLocaleString("en-US"), mono: true },
                  { k: "Files read", v: built.filesRead.toLocaleString("en-US"), mono: true },
                  { k: "Skipped lines", v: built.skippedLines.toLocaleString("en-US"), mono: true },
                  { k: "Over the cap", v: built.overCap.toLocaleString("en-US"), mono: true },
                  { k: "Privacy label", v: "Redacted, verified conversations only" },
                  { k: "License", v: "Not set" },
                  { k: "Saved at", v: <span className="mono">{built.path}</span> },
                  { k: "SHA-256", v: <span className="mono">{built.sha256}</span> },
                ]}
              />
              <Note>A training set from Hermes conversations is kept one per build. Datasets built from a folder or a site keep a version chain.</Note>
              <div style={{ display: "flex", gap: 8 }}>
                <button type="button" className="btn btn-ghost" onClick={() => go("groups/rounds")}>
                  Offer to rounds
                </button>
              </div>
            </>
          ) : (count ?? 0) > 0 ? (
            <p className="fl-muted" style={{ margin: 0, fontSize: 13 }}>
              {count} training set{count === 1 ? " is" : "s are"} assembled on this device. Build again to see a set's rows and hash here.
            </p>
          ) : selD ? null : (
            <p className="fl-muted" style={{ margin: 0, fontSize: 13 }}>
              No datasets yet. Build a dataset to start.
            </p>
          ))}
        {pane === "clean" && (
          <Card testid="clean-hermes">
            <b style={{ fontWeight: 500, fontSize: 13 }}>Clean with Hermes</b>
            <span className="fl-muted" style={{ fontSize: 12.5 }}>
              Ask Hermes to clean a version. Hermes shows each change as a diff you accept or reject, and accepting saves a new version while keeping the old one.
            </span>
          </Card>
        )}
        {pane === "overview" && selD && <VersionChain d={selD} />}
        {pane === "clean" &&
          (selD ? (
            <CleanPane
              ds={ds}
              d={selD}
              toast={toast}
              onApplied={(v) => {
                void loadLib(v.dataset);
              }}
            />
          ) : libErr ? (
            <Note>The dataset store could not be read, so there is nothing to clean: {libErr}</Note>
          ) : lib === null ? (
            <span className="fl-muted" style={{ fontSize: 13 }}>Reading the datasets on this device.</span>
          ) : (
            <Note>Build a dataset first: cleaning works on a dataset's newest version, from a folder or a site.</Note>
          ))}
        {pane === "publish" && (
          <Card testid="publish-hermes">
            <b style={{ fontWeight: 500, fontSize: 13 }}>DatasetRegistry: {registry}</b>
            <span className="fl-muted" style={{ fontSize: 12.5 }}>
              Ask Hermes to publish a version. First this app checks every source's license and scans exactly those rows for private information; any problem stops it, with the reason. Publishing uploads the version with its license and privacy label and pins it, and the DatasetRegistry record opens in your wallet to sign where this network has DatasetRegistry. You can't unpublish a CID once others pin it.
            </span>
          </Card>
        )}
        {pane === "publish" &&
          (selD ? (
            <PublishPane ds={ds} d={selD} registry={registry} toast={toast} onPublished={(id) => void loadLib(id)} />
          ) : (
            <Card testid="publish-unavailable">
              <b style={{ fontWeight: 500, fontSize: 13 }}>DatasetRegistry: {registry}</b>
              <span className="fl-muted" style={{ fontSize: 12.5 }}>
                {libErr ? `The dataset store could not be read, so there is nothing to publish: ${libErr}` : lib === null ? "Reading the datasets on this device." : "Build a dataset first: publishing works on a dataset's newest version."} You can't unpublish a CID once others pin it.
              </span>
            </Card>
          ))}
      </section>

      {build && (
        <ModalDialog
          labelledBy="ds-build-h"
          focusKey={"build-" + build}
          register="charter"
          zIndex={55}
          onEscape={() => setBuild(null)}
          panelStyle={{ width: "min(560px, 100%)", maxHeight: "calc(100vh - 48px)", overflow: "auto", background: "var(--srf-2)", color: "var(--tx-1)", border: "1px solid var(--line-2)", borderRadius: 8, display: "flex", flexDirection: "column" }}
        >
          <div style={{ display: "flex", alignItems: "center", padding: "12px 18px", borderBottom: "1px solid var(--line-1)" }}>
            <h2 id="ds-build-h" style={{ margin: 0, fontSize: 15, fontWeight: 600 }}>
              Build a dataset
            </h2>
            <span style={{ flex: 1 }} />
            <button type="button" className="btn btn-ghost btn-sm" data-autofocus onClick={() => setBuild(null)}>
              Close
            </button>
          </div>
          <div style={{ padding: "14px 18px", display: "flex", flexDirection: "column", gap: 12 }}>
            <div role="radiogroup" aria-label="Source" style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
              {(
                [
                  ["files", "Local files"],
                  ["traj", "Hermes conversations"],
                  ["scrape", "Collect from a site"],
                ] as const
              ).map(([id, label]) => (
                <button key={id} type="button" role="radio" aria-checked={build === id} className={build === id ? "btn btn-sm btn-secondary" : "btn btn-sm btn-ghost"} onClick={() => setBuild(id)}>
                  {label}
                </button>
              ))}
            </div>
            {build === "files" &&
              (fio?.mode !== "tauri" ? (
                <Note>{FOLDER_NEEDS_DESKTOP}</Note>
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="ds-folder">
                  <span style={{ fontSize: 13 }}>Core reads the text, Markdown and JSON files in a folder in place. Hidden files and links are skipped, and nothing leaves this device.</span>
                  <span style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                    <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void pickFolder()}>
                      Choose a folder
                    </button>
                    {folderPath && <span className="mono" style={{ fontSize: 12 }}>{folderPath}</span>}
                  </span>
                  {folderPath && (
                    <>
                      <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12 }}>
                        Dataset name
                        <input className="input" data-testid="ds-name" maxLength={120} value={dsName} onChange={(e) => setDsName(e.target.value)} />
                      </label>
                      <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12 }}>
                        Data class (lowercase letters, digits and dashes; a round names the class it trains on)
                        <input className="input mono" data-testid="ds-data-class" maxLength={48} value={dataClass} onChange={(e) => setDataClass(e.target.value)} />
                      </label>
                      <span style={{ fontSize: 12.5 }} data-testid="ds-consent">
                        You agree: {folderConsentStatement(dsName.trim(), folderPath)}
                      </span>
                    </>
                  )}
                  {grantAsk && folderPath && (
                    <div className="fl-card" data-testid="ds-grant-card" style={{ padding: "10px 12px", display: "flex", flexDirection: "column", gap: 8 }}>
                      <b style={{ fontWeight: 600, fontSize: 13 }}>Grant read access to this folder first</b>
                      <span style={{ fontSize: 12.5 }}>
                        <span className="mono">{folderPath}</span> is not in a folder you granted for reading. Granting adds it, read only, to your folder grants, which Hermes also uses. You can revoke it in Hermes › Controls › Terminal &amp; folders.
                      </span>
                      <span style={{ display: "flex", gap: 8 }}>
                        <button type="button" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void buildFromFolder(true)}>
                          Grant read access
                        </button>
                        <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => setGrantAsk(false)}>
                          Not now
                        </button>
                      </span>
                    </div>
                  )}
                </div>
              ))}
            {buildErr && (
              <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
                {buildErr}
              </p>
            )}
            {build === "scrape" && <SiteSource io={sio} toast={toast} onDone={onCollected} />}
            {build === "traj" && (
              <>
                <span style={{ fontSize: 13 }}>Use verified Hermes conversations from this device. Training on them needs your consent, which is off by default.</span>
                <TrajectoryConsent fl={fl} toast={toast} onStatus={setSt} onBuilt={(b) => { setBuilt(b); setBuild(null); }} />
              </>
            )}
          </div>
          <div style={{ display: "flex", gap: 8, justifyContent: "flex-end", padding: "12px 18px", borderTop: "1px solid var(--line-1)" }}>
            <button type="button" className="btn btn-ghost" onClick={() => setBuild(null)}>
              Cancel
            </button>
            {build !== "scrape" && <button type="button" className="btn btn-primary" data-testid="ds-build" disabled={buildOff} onClick={() => void (build === "files" ? buildFromFolder(false) : doBuild())}>
              Build locally
            </button>}
          </div>
        </ModalDialog>
      )}
    </div>
  );
}

export const DATASET_REGISTRY_WORDS = NOT_AVAILABLE;
