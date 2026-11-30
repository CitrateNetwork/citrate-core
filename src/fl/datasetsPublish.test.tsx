// L8-WP09b: Datasets › Publish is live. Core's fl_dataset_publish_preview names every reason it
// refuses (listed, no publish button); when it passes, a card says what leaves this device and that
// a CID cannot be recalled; Publish calls fl_dataset_publish with the previewed content hash. The
// DatasetRegistry row says the contract's state on this network (contractWords).
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import realBook from "../../src-tauri/addresses/40204.json";
import type { FlRoundsDomain, FlTrajectoryStatus } from "../bridge/domains";
import type { FlDatasetList, FlDatasetsDomain, FlDatasetVersion, FlPublication, FlPublishPreview } from "./datasetTypes";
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
const V = (version: number, personal = false): FlDatasetVersion => ({ dataset: "ds-0123456789abcdef", version, manifestHash: H(String(version)), prev: version > 1 ? H(String(version - 1)) : "", createdAtMs: 1796000000000, rows: 20, sources: 2, contentHash: H("c"), privacyLabel: "private", containsPersonalData: personal, license: "CC-BY-4.0", unknownLicenseSources: 0 });
const list = (personal = false): FlDatasetList => ({ datasets: [{ id: "ds-0123456789abcdef", name: "Orchard notes", dataClass: "documents", createdAtMs: 1, versions: [V(1), V(2, personal)], chainOk: true, chainProblem: null }], unreadable: [] });
const OK: FlPublishPreview = { dataset: "ds-0123456789abcdef", name: "Orchard notes", version: 2, contentHash: H("c"), rows: 20, sources: 2, license: "CC-BY-4.0", privacy: "public", registryPrev: H("0"), bundleBytes: 4096, untrusted: false, refusals: [] };
const PUB: FlPublication = { version: 3, manifestHash: H("3"), contentHash: H("c"), cid: "bafybeigdyrexample", license: "CC-BY-4.0", privacy: "public", publishedAtMs: 1, registryPrev: H("0") };

function domain(over: Partial<FlDatasetsDomain> = {}): FlDatasetsDomain {
  return {
    list: vi.fn(async () => list()),
    published: vi.fn(async () => []),
    publishPreview: vi.fn(async () => OK),
    publish: vi.fn(async () => ({ version: V(3), name: "Orchard notes", publication: PUB, bundleBytes: 4096 })),
    ...over,
  } as unknown as FlDatasetsDomain;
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
  await click("Publish");
  return { el, btn, click, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("Datasets › Publish (L8-WP09b)", () => {
  it("publish_blocked_lists_every_gate_reason, and there is no publish button", async () => {
    const refusals = ["2 sources state no license", "the PII scan found 3 email addresses in these rows"];
    const m = await mount(domain({ publishPreview: vi.fn(async () => ({ ...OK, refusals })) }));
    await m.click("Check before publishing");
    const card = m.el.querySelector('[data-testid="ds-publish-refused"]')!;
    for (const r of refusals) expect(card.textContent).toContain(r);
    expect(m.btn("Publish to IPFS")).toBeNull();
    m.done();
  });
  it("publish_button_present_when_gate_passes; publishing sends the previewed hash", async () => {
    const ds = domain();
    const m = await mount(ds);
    expect(m.el.textContent).not.toContain("there is no publish button");
    await m.click("Check before publishing");
    expect(ds.publishPreview).toHaveBeenCalledWith("ds-0123456789abcdef", 2, "CC-BY-4.0", "public");
    const card = m.el.querySelector('[data-testid="ds-publish-card"]')!;
    expect(card.textContent).toContain("A published CID cannot be recalled");
    expect(ds.publish).not.toHaveBeenCalled();
    await m.click("Publish to IPFS");
    expect(ds.publish).toHaveBeenCalledWith("ds-0123456789abcdef", 2, "CC-BY-4.0", "public", H("c"));
    expect(ds.list).toHaveBeenCalledTimes(2);
    m.done();
  });
  it("cancel publishes nothing", async () => {
    const ds = domain();
    const m = await mount(ds);
    await m.click("Check before publishing");
    await m.click("Cancel");
    expect(ds.publish).not.toHaveBeenCalled();
    m.done();
  });
  it("an already published version shows its CID and offers no second publish", async () => {
    const m = await mount(domain({ published: vi.fn(async () => [{ ...PUB, version: 2 }]) }));
    expect(m.el.querySelector('[data-testid="ds-published"]')!.textContent).toContain("bafybeigdyrexample");
    expect(m.btn("Check before publishing")).toBeNull();
    m.done();
  });
  it("registry_row_uses_contract_words", async () => {
    const m = await mount(domain());
    expect(m.el.querySelector('[data-testid="ds-registry"]')!.textContent).toBe("DatasetRegistry: Not available yet on this network");
    m.done();
  });
  it("contains_personal_data_never_public: said before the check, and core's refusal is listed", async () => {
    const m = await mount(domain({ list: vi.fn(async () => list(true)), publishPreview: vi.fn(async () => ({ ...OK, refusals: ["this version contains personal data, so it cannot be public"] })) }));
    expect(m.el.querySelector('[data-testid="ds-publish"]')!.textContent).toContain("contains personal data, so it can never be published publicly");
    await m.click("Check before publishing");
    expect(m.btn("Publish to IPFS")).toBeNull();
    m.done();
  });
  it("core's refusal to publish is shown as said", async () => {
    const m = await mount(domain({ publish: vi.fn(async () => Promise.reject(new Error("the IPFS node is not running"))) }));
    await m.click("Check before publishing");
    await m.click("Publish to IPFS");
    expect(m.el.querySelector('[data-testid="ds-publish"]')!.textContent).toContain("the IPFS node is not running");
    m.done();
  });
});
