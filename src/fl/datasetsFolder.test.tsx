// L8-WP08a: Datasets › Build a dataset › Local files is live. The folder is picked with the
// native picker, the grant card opens first when no read grant covers it, and core's
// fl_dataset_create (source folder) builds version 1 in place. Core's answers are faked in their
// shape; core checks the grant again itself (fl_datasets_tests.rs).
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import realBook from "../../src-tauri/addresses/40204.json";
import type { FlRoundsDomain, FlTrajectoryStatus } from "../bridge/domains";
import type { GrantsView } from "../agent/grants/grants";
import type { FlDatasetCreateOutcome } from "./datasetTypes";
import { readFlNetworkState } from "./networkState";
import { DatasetsView } from "./Datasets";
import { folderConsentStatement, folderReadGranted, isInside, type FolderSourceIo } from "./folderSource";

const reads = { codeSize: async () => 1000, viewCall: async () => "0x" + "0".repeat(64) };
const status = (): FlTrajectoryStatus => ({ settings: { enabled: false, changedAtMs: null }, recordedFiles: 0, datasets: 0, appliesOnRestart: false, loadError: null });
const fl = { trajectoryStatus: vi.fn(async () => status()), setTrajectoryConsent: vi.fn(), buildTrainingSet: vi.fn() } as unknown as FlRoundsDomain;

const view = (grants: GrantsView["grants"]): GrantsView => ({ status: "ok", error: null, grants, fullAccessRemainingSecs: null, fullAccessRoot: "/Users/m", now: 100 });
const row = (root: string, access: "read" | "write" = "read", st = "active") => ({ id: root + access, kind: "folder", root, access, status: st, grantedAt: 1, expiresAt: null, remainingSecs: null, reason: "" });
const OUT: FlDatasetCreateOutcome = {
  version: { dataset: "ds-0123456789abcdef", version: 1, manifestHash: "0x" + "ab".repeat(32), prev: "", createdAtMs: 1, rows: 12, sources: 3, contentHash: "0x" + "cd".repeat(32), privacyLabel: "private", containsPersonalData: false, license: null, unknownLicenseSources: 3 } as FlDatasetCreateOutcome["version"],
  skipped: ["big.bin"],
};

function io(over: Partial<FolderSourceIo> = {}): FolderSourceIo {
  return {
    mode: "tauri",
    pickFolder: vi.fn(async () => "/Users/m/notes"),
    grantsView: vi.fn(async () => view([])),
    grantRead: vi.fn(async () => ({ view: view([row("/Users/m/notes")]), sync: { updated: 0, failed: [] } })),
    create: vi.fn(async () => OUT),
    ...over,
  };
}

async function mount(folder: FolderSourceIo) {
  const state = await readFlNetworkState(realBook, reads);
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<DatasetsView state={state} fl={fl} folder={folder} toast={() => {}} go={() => {}} />));
  const btn = (t: string) => [...document.querySelectorAll("button")].find((x) => x.textContent?.trim() === t) ?? null;
  const click = async (t: string) => {
    const b = btn(t);
    if (!b) throw new Error("no button " + t);
    await act(async () => b.click());
  };
  const open = async () => {
    await click("Build a dataset");
    await click("Local files");
  };
  return { el, btn, click, open, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("folder grant check (L8-WP08a)", () => {
  it("a read grant on the folder or an ancestor covers it; whole segments only", () => {
    expect(isInside("/Users/m", "/Users/m/notes")).toBe(true);
    expect(isInside("/Users/m/notes", "/Users/m/notes/")).toBe(true);
    expect(isInside("/Users/m/no", "/Users/m/notes")).toBe(false);
    expect(isInside("C:\\Users\\m", "C:\\Users\\m\\notes")).toBe(true);
    expect(folderReadGranted(view([row("/Users/m")]), "/Users/m/notes")).toBe(true);
  });
  it("a write grant, a revoked or expired grant, or a damaged grant file does not count", () => {
    expect(folderReadGranted(view([row("/Users/m", "write")]), "/Users/m/notes")).toBe(false);
    expect(folderReadGranted(view([row("/Users/m", "read", "revoked"), row("/Users/m", "read", "expired")]), "/Users/m/notes")).toBe(false);
    expect(folderReadGranted({ ...view([row("/Users/m")]), status: "corrupted" }, "/Users/m/notes")).toBe(false);
  });
});

describe("Datasets › Local files (L8-WP08a)", () => {
  it("folder_source_enabled_and_calls_fl_dataset_create", async () => {
    const f = io({ grantsView: vi.fn(async () => view([row("/Users/m")])) });
    const m = await mount(f);
    await m.open();
    const d = document.querySelector('[role="dialog"]')!;
    expect(d.textContent).not.toContain("not in this build");
    await m.click("Choose a folder");
    expect(d.textContent).toContain("/Users/m/notes");
    expect(d.textContent).toContain(folderConsentStatement("notes", "/Users/m/notes"));
    const build = document.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!;
    expect(build.disabled).toBe(false);
    await act(async () => build.click());
    expect(f.grantRead).not.toHaveBeenCalled();
    expect(f.create).toHaveBeenCalledWith({ name: "notes", dataClass: "documents", source: { kind: "folder", path: "/Users/m/notes" }, consentStatement: folderConsentStatement("notes", "/Users/m/notes") });
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(m.el.textContent).toContain("ds-0123456789abcdef");
    expect(m.el.textContent).toContain("12");
    expect(m.el.textContent).toContain("Left out: big.bin");
    m.done();
  });
  it("folder_without_grant_opens_grant_card, and the dataset is built after it", async () => {
    const f = io();
    const m = await mount(f);
    await m.open();
    await m.click("Choose a folder");
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!.click());
    expect(f.create).not.toHaveBeenCalled();
    const card = document.querySelector('[data-testid="ds-grant-card"]')!;
    expect(card.textContent).toContain("/Users/m/notes");
    expect(card.textContent).toContain("read only");
    await m.click("Grant read access");
    expect(f.grantRead).toHaveBeenCalledWith("/Users/m/notes");
    expect(f.create).toHaveBeenCalledTimes(1);
    m.done();
  });
  it("declining the grant reads nothing", async () => {
    const f = io();
    const m = await mount(f);
    await m.open();
    await m.click("Choose a folder");
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!.click());
    await m.click("Not now");
    expect(f.grantRead).not.toHaveBeenCalled();
    expect(f.create).not.toHaveBeenCalled();
    expect(document.querySelector('[data-testid="ds-grant-card"]')).toBeNull();
    m.done();
  });
  it("core's refusal is shown as said, and nothing is invented", async () => {
    const f = io({ grantsView: vi.fn(async () => view([row("/Users/m")])), create: vi.fn(async () => Promise.reject(new Error("nothing to add: the source has no readable rows"))) });
    const m = await mount(f);
    await m.open();
    await m.click("Choose a folder");
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!.click());
    expect(document.querySelector('[role="dialog"]')!.textContent).toContain("nothing to add: the source has no readable rows");
    expect(m.el.textContent).not.toContain("ds-0123456789abcdef");
    m.done();
  });
  it("a bad data class keeps Build off; no folder picked keeps Build off", async () => {
    const m = await mount(io());
    await m.open();
    const build = () => document.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!;
    expect(build().disabled).toBe(true);
    await m.click("Choose a folder");
    const cls = document.querySelector<HTMLInputElement>('[data-testid="ds-data-class"]')!;
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
      set.call(cls, "Bad Class");
      cls.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(build().disabled).toBe(true);
    m.done();
  });
  it("the web preview says the desktop app is needed and offers no picker", async () => {
    const m = await mount(io({ mode: "sim" }));
    await m.open();
    expect(document.querySelector('[role="dialog"]')!.textContent).toContain("Building from a folder needs the desktop app");
    expect(m.btn("Choose a folder")).toBeNull();
    m.done();
  });
});
