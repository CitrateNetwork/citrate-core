// L8-WP09a: Datasets lists every dataset on this device with its version chain (fl_dataset_list),
// and Clean with Hermes is live: the member picks steps, sees the diff (fl_dataset_clean_preview,
// writes nothing), and accepting writes version N+1 and keeps N (fl_dataset_clean_apply, core
// recomputes and refuses a different result). Core's answers are faked in their shape.
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import realBook from "../../src-tauri/addresses/40204.json";
import type { FlRoundsDomain, FlTrajectoryStatus } from "../bridge/domains";
import type { FlCleanPreview, FlDatasetList, FlDatasetsDomain, FlDatasetVersion } from "./datasetTypes";
import { readFlNetworkState } from "./networkState";
import { DatasetsView } from "./Datasets";
import type { FolderSourceIo } from "./folderSource";
import type { SiteSourceIo } from "./SiteSource";

const reads = { codeSize: async () => 1000, viewCall: async () => "0x" + "0".repeat(64) };
const status = (): FlTrajectoryStatus => ({ settings: { enabled: false, changedAtMs: null }, recordedFiles: 0, datasets: 0, appliesOnRestart: false, loadError: null });
const fl = { trajectoryStatus: vi.fn(async () => status()), setTrajectoryConsent: vi.fn(), buildTrainingSet: vi.fn() } as unknown as FlRoundsDomain;
const folder = { mode: "tauri", pickFolder: vi.fn(), grantsView: vi.fn(), grantRead: vi.fn(), create: vi.fn() } as unknown as FolderSourceIo;
const site = { mode: "tauri", listDatasets: vi.fn(async () => ({ datasets: [], unreadable: [] })), plan: vi.fn(), decide: vi.fn(), run: vi.fn() } as unknown as SiteSourceIo;

const H = (c: string) => "0x" + c.repeat(64);
const V = (version: number, prev: string): FlDatasetVersion => ({ dataset: "ds-0123456789abcdef", version, manifestHash: H(String(version)), prev, createdAtMs: 1796000000000 + version, rows: 10 * version, sources: 2, contentHash: H("c"), privacyLabel: "private", containsPersonalData: false, license: null, unknownLicenseSources: 2 });
const LIST: FlDatasetList = { datasets: [{ id: "ds-0123456789abcdef", name: "Orchard notes", dataClass: "documents", createdAtMs: 1, versions: [V(1, ""), V(2, H("1"))], chainOk: true, chainProblem: null }], unreadable: [] };
const PREVIEW: FlCleanPreview = { dataset: "ds-0123456789abcdef", baseVersion: 2, baseManifestHash: H("2"), ops: [{ op: "dedupe" }], removed: 1, changed: 0, kept: 19, resultContentHash: H("d"), diff: [{ index: 7, kind: "removed", before: "same line", after: null }], untrusted: false };

function domain(over: Partial<FlDatasetsDomain> = {}): FlDatasetsDomain {
  return { list: vi.fn(async () => LIST), cleanPreview: vi.fn(async () => PREVIEW), cleanApply: vi.fn(async () => V(3, H("2"))), ...over } as unknown as FlDatasetsDomain;
}

async function mount(ds: FlDatasetsDomain) {
  const state = await readFlNetworkState(realBook, reads);
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<DatasetsView state={state} fl={fl} ds={ds} folder={folder} site={site} toast={() => {}} go={() => {}} />));
  const btn = (t: string) => [...el.querySelectorAll("button")].find((x) => x.textContent?.trim() === t) ?? null;
  const click = async (t: string) => {
    const b = btn(t);
    if (!b) throw new Error("no button " + t);
    await act(async () => b.click());
  };
  return { el, btn, click, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("Datasets versions and cleaning (L8-WP09a)", () => {
  it("version_chain_lists_all_versions_with_prev", async () => {
    const m = await mount(domain());
    expect(m.el.querySelector('[data-testid="ds-list"]')!.textContent).toContain("Orchard notes");
    const chain = m.el.querySelector('[data-testid="ds-chain"]')!;
    expect(chain.querySelector('[data-testid="ds-v2"]')!.textContent).toContain("0x11111111");
    expect(chain.querySelector('[data-testid="ds-v1"]')!.textContent).toContain("none (first version)");
    expect(m.el.textContent).not.toContain("A version chain arrives with dataset versions");
    m.done();
  });
  it("a chain that does not check is said, with core's reason", async () => {
    const bad = { ...LIST, datasets: [{ ...LIST.datasets[0], chainOk: false, chainProblem: "v2 does not name v1" }] };
    const m = await mount(domain({ list: vi.fn(async () => bad) }));
    expect(m.el.querySelector('[data-testid="ds-chain"] [role="alert"]')!.textContent).toContain("v2 does not name v1");
    m.done();
  });
  it("an unreadable store is said, never 'no datasets'", async () => {
    const m = await mount(domain({ list: vi.fn(async () => Promise.reject(new Error("the dataset key is locked"))) }));
    expect(m.el.textContent).toContain("the dataset key is locked");
    m.done();
  });
  it("clean_diff_card_accept_writes_new_version, and the old one is kept", async () => {
    const ds = domain();
    const m = await mount(ds);
    await m.click("Clean with Hermes");
    expect(m.el.textContent).not.toContain("not in this build");
    await m.click("Show the changes");
    expect(ds.cleanPreview).toHaveBeenCalledWith("ds-0123456789abcdef", 2, [{ op: "dedupe" }]);
    const diff = m.el.querySelector('[data-testid="ds-clean-diff"]')!;
    expect(diff.textContent).toContain("1 row removed, 0 changed, 19 kept");
    expect(diff.textContent).toContain("row 7: same line");
    expect(ds.cleanApply).not.toHaveBeenCalled();
    await m.click("Accept and save version 3");
    expect(ds.cleanApply).toHaveBeenCalledWith("ds-0123456789abcdef", 2, [{ op: "dedupe" }], H("d"));
    expect(ds.list).toHaveBeenCalledTimes(2);
    m.done();
  });
  it("rejecting the diff writes nothing", async () => {
    const ds = domain();
    const m = await mount(ds);
    await m.click("Clean with Hermes");
    await m.click("Show the changes");
    await m.click("Reject");
    expect(ds.cleanApply).not.toHaveBeenCalled();
    expect(m.el.querySelector('[data-testid="ds-clean-diff"]')).toBeNull();
    m.done();
  });
  it("core's refusal of a clean is shown as said", async () => {
    const m = await mount(domain({ cleanPreview: vi.fn(async () => Promise.reject(new Error("those steps change nothing in this version"))) }));
    await m.click("Clean with Hermes");
    await m.click("Show the changes");
    expect(m.el.querySelector('[data-testid="ds-clean"]')!.textContent).toContain("those steps change nothing in this version");
    m.done();
  });
  it("with no dataset, Clean says to build one first", async () => {
    const m = await mount(domain({ list: vi.fn(async () => ({ datasets: [], unreadable: [] })) }));
    await m.click("Clean with Hermes");
    expect(m.el.textContent).toContain("Build a dataset first");
    expect(m.el.textContent).not.toContain("not in this build");
    m.done();
  });
});

describe("the clean diff never shows a secret it redacts (review of #1206)", () => {
  it("with redact-secrets, a changed row's old text is hidden and its new text shown", async () => {
    const pv: FlCleanPreview = { ...PREVIEW, ops: [{ op: "redact-secrets" }], removed: 0, changed: 1, kept: 19, diff: [{ index: 3, kind: "changed", before: "key sk-live-abc123", after: "key [redacted]" }] };
    const m = await mount(domain({ cleanPreview: vi.fn(async () => pv) }));
    await m.click("Clean with Hermes");
    await m.click("Show the changes");
    const diff = m.el.querySelector('[data-testid="ds-clean-diff"]')!;
    expect(diff.textContent).not.toContain("sk-live-abc123");
    expect(diff.textContent).toContain("key [redacted]");
    expect(diff.textContent).toContain("the old text is not shown");
    m.done();
  });
});
