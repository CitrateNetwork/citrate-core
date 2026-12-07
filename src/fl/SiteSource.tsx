// =====================================================================
// citrate-core 0.6.0 (L8-WP08b): Datasets › Build a dataset › Collect from a site.
//
// Everything is decided in core (fl_collect.rs): robots.txt, Citrate's allow and deny lists, the
// license, rate limits, provenance, and that only a plan the member approved runs, once. This view
// asks core for a plan (fl_collect_plan), shows it as the plan card with every refused page and
// its reason (planCardRows, the same rows as the Hermes plan card), and on the member's tap here
// records the decision (fl_collect_plan_decide, main window only) and runs it (fl_collect_run).
// Collected pages are added to an existing dataset on this device as a new version.
// =====================================================================
import { useEffect, useState } from "react";
import { flCollect, planCardRows, type FlCollectPlan, type FlRunReport } from "./collect";
import type { FlDataset, FlDatasetList } from "./datasetTypes";
import { KV, Note } from "./primitives";

export interface SiteSourceIo {
  mode: "tauri" | "sim";
  listDatasets(): Promise<FlDatasetList>;
  plan: typeof flCollect.plan;
  decide: typeof flCollect.decide;
  run: typeof flCollect.run;
}

export const SITE_NEEDS_DESKTOP = "Collecting from a site needs the desktop app. The web preview has no collector, so nothing is fetched.";
export const SITE_RULE = "A page whose robots.txt disallows collection, or that states no license, is refused, and so is a host on Citrate's deny list.";
/** At most this many addresses in one plan from this view. */
export const MAX_SITE_URLS = 50;

/** The addresses the member typed, one per line or separated by spaces, de-duplicated. */
export function parseUrls(text: string): string[] {
  const seen = new Set<string>();
  for (const t of text.split(/\s+/)) {
    const u = t.trim();
    if (u) seen.add(u);
  }
  return [...seen];
}

function latest(d: FlDataset): number | null {
  return d.versions.length ? d.versions[d.versions.length - 1].version : null;
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export async function desktopSiteSourceIo(): Promise<SiteSourceIo> {
  const { BRIDGE_MODE } = await import("../bridge/mode");
  const { tauriFlDatasets } = await import("../bridge/tauri/flDatasets");
  return { mode: BRIDGE_MODE, listDatasets: () => tauriFlDatasets.list(), plan: flCollect.plan, decide: flCollect.decide, run: flCollect.run };
}

export function SiteSource({ io, toast, onDone }: { io: SiteSourceIo | null; toast: (m: string) => void; onDone: (r: FlRunReport) => void }) {
  const [list, setList] = useState<FlDatasetList | null>(null);
  const [listErr, setListErr] = useState<string | null>(null);
  const [target, setTarget] = useState<string>("");
  const [text, setText] = useState("");
  const [plan, setPlan] = useState<FlCollectPlan | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    if (!io || io.mode !== "tauri") return;
    let live = true;
    io.listDatasets().then(
      (l) => {
        if (!live) return;
        setList(l);
        const first = l.datasets.find((d) => latest(d) !== null);
        if (first) setTarget(first.id);
      },
      (e) => live && setListErr(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [io]);

  if (!io || io.mode !== "tauri") return <Note>{SITE_NEEDS_DESKTOP}</Note>;

  const usable = (list?.datasets ?? []).filter((d) => latest(d) !== null);
  const urls = parseUrls(text);
  const chosen = usable.find((d) => d.id === target) ?? null;
  const base = chosen ? latest(chosen) : null;

  const check = async () => {
    if (!chosen || base === null || urls.length === 0 || urls.length > MAX_SITE_URLS) return;
    setBusy(true);
    setErr(null);
    try {
      const p = await io.plan(chosen.id, base, urls, null);
      if (p.pages === 0) {
        // Nothing can be collected: the plan is declined at once, and every refusal is shown.
        await io.decide(p.id, false).catch(() => undefined);
      }
      setPlan(p);
    } catch (e) {
      setErr("Could not plan the collection: " + errText(e));
    } finally {
      setBusy(false);
    }
  };

  const decide = async (approve: boolean) => {
    if (!plan) return;
    const p = plan;
    setBusy(true);
    setErr(null);
    try {
      await io.decide(p.id, approve);
      if (!approve) {
        setPlan(null);
        toast("Collection plan declined; nothing was fetched.");
        return;
      }
      const r = await io.run(p.id);
      setPlan(null);
      toast(r.version ? `Collected into ${r.version.dataset} v${r.version.version}.` : "Nothing was collected.");
      onDone(r);
    } catch (e) {
      setErr("The collection did not run: " + errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="ds-site">
      <span style={{ fontSize: 13 }}>Core fetches the pages you list, on this device, and adds them to one of your datasets as a new version. Links are not followed.</span>
      <span style={{ fontSize: 12.5 }}>{SITE_RULE}</span>
      {listErr ? (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          The datasets on this device could not be read: {listErr}
        </p>
      ) : list === null ? (
        <span className="fl-muted" style={{ fontSize: 12.5 }}>Reading the datasets on this device.</span>
      ) : usable.length === 0 ? (
        <Note>Collected pages are added to a dataset as a new version. Build one from a folder or from Hermes conversations first.</Note>
      ) : plan === null ? (
        <>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12 }}>
            Add to dataset
            <select className="input" data-testid="ds-site-target" value={target} onChange={(e) => setTarget(e.target.value)}>
              {usable.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name} (v{latest(d)})
                </option>
              ))}
            </select>
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12 }}>
            Page addresses, one per line (at most {MAX_SITE_URLS})
            <textarea className="input mono" data-testid="ds-site-urls" rows={4} value={text} onChange={(e) => setText(e.target.value)} placeholder="https://example.org/docs" />
          </label>
          {urls.length > MAX_SITE_URLS && <span style={{ fontSize: 12, color: "var(--warn)" }}>That is {urls.length} addresses; list at most {MAX_SITE_URLS}.</span>}
          <span>
            <button type="button" className="btn btn-primary btn-sm" data-testid="ds-site-check" disabled={busy || !chosen || urls.length === 0 || urls.length > MAX_SITE_URLS} onClick={() => void check()}>
              Check the pages
            </button>
          </span>
        </>
      ) : (
        <div className="fl-card" data-testid="ds-site-plan" style={{ padding: "10px 12px", display: "flex", flexDirection: "column", gap: 8 }}>
          <b style={{ fontWeight: 600, fontSize: 13 }}>
            {plan.pages === 0 ? "Nothing on that list can be collected" : `Collect ${plan.pages} web page${plan.pages === 1 ? "" : "s"} into a dataset`}
          </b>
          <KV rows={planCardRows(plan).map((r) => ({ k: r.k, v: r.v }))} />
          {plan.pages === 0 ? (
            <span>
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => setPlan(null)}>
                Change the list
              </button>
            </span>
          ) : (
            <span style={{ display: "flex", gap: 8 }}>
              <button type="button" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void decide(true)}>
                Collect {plan.pages} page{plan.pages === 1 ? "" : "s"}
              </button>
              <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => void decide(false)}>
                Decline
              </button>
            </span>
          )}
        </div>
      )}
      {err && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          {err}
        </p>
      )}
    </div>
  );
}

