// L8-WP08b: Datasets › Build a dataset › Collect from a site is live. Core builds and checks the
// plan (fl_collect_plan); the plan card lists every refused page with its reason; only the
// member's tap here approves it (fl_collect_plan_decide), and then core runs it (fl_collect_run).
// Core's answers are faked in their shape; the collector's safety rules are core's own tests
// (fl_collect_tests.rs, the WP01 required list).
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import realBook from "../../src-tauri/addresses/40204.json";
import type { FlRoundsDomain, FlTrajectoryStatus } from "../bridge/domains";
import type { FlCollectPlan, FlRunReport, FlSourceCheck } from "./collect";
import type { FlDatasetList } from "./datasetTypes";
import { readFlNetworkState } from "./networkState";
import { DatasetsView } from "./Datasets";
import { parseUrls, type SiteSourceIo } from "./SiteSource";
import type { FolderSourceIo } from "./folderSource";

const reads = { codeSize: async () => 1000, viewCall: async () => "0x" + "0".repeat(64) };
const status = (): FlTrajectoryStatus => ({ settings: { enabled: false, changedAtMs: null }, recordedFiles: 0, datasets: 0, appliesOnRestart: false, loadError: null });
const fl = { trajectoryStatus: vi.fn(async () => status()), setTrajectoryConsent: vi.fn(), buildTrainingSet: vi.fn() } as unknown as FlRoundsDomain;
const folder = { mode: "tauri", pickFolder: vi.fn(), grantsView: vi.fn(), grantRead: vi.fn(), create: vi.fn() } as unknown as FolderSourceIo;

const V = (version: number) => ({ dataset: "ds-0123456789abcdef", version, manifestHash: "0x" + "ab".repeat(32), prev: "", createdAtMs: 1, rows: 10, sources: 1, contentHash: "0x" + "cd".repeat(32), privacyLabel: "private", containsPersonalData: false, license: null, unknownLicenseSources: 0 });
const LIST = { datasets: [{ id: "ds-0123456789abcdef", name: "Orchard notes", dataClass: "documents", createdAtMs: 1, versions: [V(1), V(2)], chainOk: true, chainProblem: null }], unreadable: [] } as unknown as FlDatasetList;
const src = (url: string, allowed: boolean, refusal: string | null = null): FlSourceCheck => ({ url, host: new URL(url).host, allowed, refusal, policy: "allowlisted", robots: allowed ? "allowed" : "disallowed", license: { id: allowed ? "CC-BY-4.0" : null, basis: allowed ? "found" : "unknown", evidence: null }, intervalSecs: 2 });
const PLAN: FlCollectPlan = {
  id: "plan-1",
  dataset: "ds-0123456789abcdef",
  baseVersion: 2,
  sources: [src("https://example.org/docs", true), src("https://example.org/private", false, "robots.txt disallows this page")],
  pages: 1,
  memberApprovedHosts: [],
  statement: "Collect 1 page into Orchard notes.",
  status: "proposed",
  createdAtMs: 1,
  policyVersion: 1,
};
const RUN: FlRunReport = { plan: "plan-1", pagesFetched: 1, outcomes: [{ url: "https://example.org/docs", collected: true, rows: 4, droppedSecretRows: 0, note: null }], stopped: null, version: { dataset: "ds-0123456789abcdef", version: 3, rows: 14, manifestHash: "0x" + "ee".repeat(32) }, piiScan: { passed: true, counts: {} }, untrusted: true };

function io(over: Partial<SiteSourceIo> = {}): SiteSourceIo {
  return { mode: "tauri", listDatasets: vi.fn(async () => LIST), plan: vi.fn(async () => PLAN), decide: vi.fn(async () => ({ ...PLAN, status: "approved" as const })), run: vi.fn(async () => RUN), ...over };
}

async function mount(site: SiteSourceIo) {
  const state = await readFlNetworkState(realBook, reads);
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<DatasetsView state={state} fl={fl} folder={folder} site={site} toast={() => {}} go={() => {}} />));
  const btn = (t: string) => [...document.querySelectorAll("button")].find((x) => x.textContent?.trim() === t) ?? null;
  const click = async (t: string) => {
    const b = btn(t);
    if (!b) throw new Error("no button " + t);
    await act(async () => b.click());
  };
  const type = async (sel: string, v: string) => {
    const t = document.querySelector<HTMLTextAreaElement>(sel)!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(t, v);
      t.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  const open = async () => {
    await click("Build a dataset");
    await click("Collect from a site");
  };
  return { el, btn, click, type, open, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("Datasets › Collect from a site (L8-WP08b)", () => {
  it("parses one address per line, de-duplicated", () => {
    expect(parseUrls(" https://a.org/x\nhttps://a.org/x  https://b.org/y \n")).toEqual(["https://a.org/x", "https://b.org/y"]);
  });
  it("site_source_builds_plan_via_fl_collect_plan, on the newest version of the chosen dataset", async () => {
    const s = io();
    const m = await mount(s);
    await m.open();
    const d = document.querySelector('[role="dialog"]')!;
    expect(d.textContent).not.toContain("not in this build");
    expect(d.textContent).toContain("robots.txt disallows collection, or that states no license, is refused");
    await m.type('[data-testid="ds-site-urls"]', "https://example.org/docs\nhttps://example.org/private");
    await m.click("Check the pages");
    expect(s.plan).toHaveBeenCalledWith("ds-0123456789abcdef", 2, ["https://example.org/docs", "https://example.org/private"], null);
    expect(s.decide).not.toHaveBeenCalled();
    m.done();
  });
  it("site_plan_card_lists_refused_pages_with_reasons", async () => {
    const m = await mount(io());
    await m.open();
    await m.type('[data-testid="ds-site-urls"]', "https://example.org/docs https://example.org/private");
    await m.click("Check the pages");
    const card = document.querySelector('[data-testid="ds-site-plan"]')!;
    expect(card.textContent).toContain("Collect 1 web page into a dataset");
    expect(card.textContent).toContain("https://example.org/private: not collected. robots.txt disallows this page");
    expect(card.textContent).toContain("robots.txt is checked again before each page");
    m.done();
  });
  it("approving records the decision, then runs the plan once and shows the new version", async () => {
    const s = io();
    const m = await mount(s);
    await m.open();
    await m.type('[data-testid="ds-site-urls"]', "https://example.org/docs");
    await m.click("Check the pages");
    await m.click("Collect 1 page");
    expect(s.decide).toHaveBeenCalledWith("plan-1", true);
    expect(s.run).toHaveBeenCalledTimes(1);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(m.el.textContent).toContain("ds-0123456789abcdef v3");
    m.done();
  });
  it("declining records the decline and fetches nothing", async () => {
    const s = io();
    const m = await mount(s);
    await m.open();
    await m.type('[data-testid="ds-site-urls"]', "https://example.org/docs");
    await m.click("Check the pages");
    await m.click("Decline");
    expect(s.decide).toHaveBeenCalledWith("plan-1", false);
    expect(s.run).not.toHaveBeenCalled();
    m.done();
  });
  it("a plan with nothing collectable is declined at once and shows every refusal", async () => {
    const s = io({ plan: vi.fn(async () => ({ ...PLAN, pages: 0, sources: [src("https://example.org/private", false, "robots.txt disallows this page")] })) });
    const m = await mount(s);
    await m.open();
    await m.type('[data-testid="ds-site-urls"]', "https://example.org/private");
    await m.click("Check the pages");
    expect(s.decide).toHaveBeenCalledWith("plan-1", false);
    expect(document.querySelector('[data-testid="ds-site-plan"]')!.textContent).toContain("Nothing on that list can be collected");
    expect(m.btn("Collect 0 pages")).toBeNull();
    m.done();
  });
  // The StateMatrix failure row (datasets.test.tsx before WP08b) moved here with the live source:
  // the rule is stated up front, and a page that robots.txt disallows or that states no license is
  // refused by core and never offered for collection.
  it("Failure: collecting from a site is refused with the robots.txt and license rule", async () => {
    const noLicense: FlSourceCheck = { ...src("https://example.org/unlicensed", false, "no license is stated"), robots: "allowed" };
    const s = io({ plan: vi.fn(async () => ({ ...PLAN, pages: 0, sources: [src("https://example.org/private", false, "robots.txt disallows this page"), noLicense] })) });
    const m = await mount(s);
    await m.open();
    const d = document.querySelector('[role="dialog"]')!;
    expect(d.textContent).toContain("robots.txt disallows collection, or that states no license, is refused");
    await m.type('[data-testid="ds-site-urls"]', "https://example.org/private\nhttps://example.org/unlicensed");
    await m.click("Check the pages");
    const plan = document.querySelector('[data-testid="ds-site-plan"]')!.textContent!;
    expect(plan).toContain("https://example.org/private: not collected. robots.txt disallows this page");
    expect(plan).toContain("https://example.org/unlicensed: not collected. no license is stated");
    expect(s.decide).toHaveBeenCalledWith("plan-1", false);
    expect(s.run).not.toHaveBeenCalled();
    expect(m.btn("Collect 0 pages")).toBeNull();
    m.done();
  });
  it("with no dataset yet, it says to build one first and offers no collection", async () => {
    const m = await mount(io({ listDatasets: vi.fn(async () => ({ datasets: [], unreadable: [] })) }));
    await m.open();
    expect(document.querySelector('[role="dialog"]')!.textContent).toContain("Build one from a folder or from Hermes conversations first");
    expect(m.btn("Check the pages")).toBeNull();
    m.done();
  });
  it("core's refusal to plan is shown as said", async () => {
    const m = await mount(io({ plan: vi.fn(async () => Promise.reject(new Error("the source policy could not be read"))) }));
    await m.open();
    await m.type('[data-testid="ds-site-urls"]', "https://example.org/docs");
    await m.click("Check the pages");
    expect(document.querySelector('[role="dialog"]')!.textContent).toContain("Could not plan the collection: the source policy could not be read");
    m.done();
  });
  it("the web preview says the desktop app is needed", async () => {
    const m = await mount(io({ mode: "sim" }));
    await m.open();
    expect(document.querySelector('[role="dialog"]')!.textContent).toContain("Collecting from a site needs the desktop app");
    m.done();
  });
});
