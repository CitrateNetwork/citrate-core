// FL design board 08, Rounds › Datasets: one test per StateMatrix state this build can reach
// (Empty: no datasets yet + Build; Not deployed: DatasetRegistry record waits; Success: a set built
// with its hash; Failure: scrape refused, publish blocked; Unavailable: the store was not read).
// Core's fl_trajectories.rs answers are faked in its shape.
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import realBook from "../../src-tauri/addresses/40204.json";
// The StateMatrix states below are the r1007 book's (no DatasetRegistry, 0.5.4 Today); the shipped
// TOK1B book pins DatasetRegistry (the last describe).
import r1007Book from "./fixtures/r1007-book.json";
import type { FlRoundsDomain, FlTrainingSet, FlTrajectoryStatus } from "../bridge/domains";
import { readFlNetworkState } from "./networkState";
import { DatasetsView } from "./Datasets";

const reads = { codeSize: async () => 1000, viewCall: async () => "0x" + "0".repeat(64) };
const status = (enabled: boolean, datasets = 0): FlTrajectoryStatus => ({ settings: { enabled, changedAtMs: null }, recordedFiles: 3, datasets, appliesOnRestart: false, loadError: null });
const SET: FlTrainingSet = { path: "/data/fl/trajectories/set-1.jsonl", sha256: "9f3c".padEnd(64, "a"), examples: 42, filesRead: 3, skippedLines: 1, overCap: 0 };

function domain(over: Partial<FlRoundsDomain> = {}): FlRoundsDomain {
  return { trajectoryStatus: vi.fn(async () => status(false)), setTrajectoryConsent: vi.fn(async () => status(true)), buildTrainingSet: vi.fn(async () => SET), ...over } as unknown as FlRoundsDomain;
}

async function mount(fl: FlRoundsDomain, book: { addresses: Record<string, string | undefined> } = r1007Book) {
  const state = await readFlNetworkState(book, reads);
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<DatasetsView state={state} fl={fl} toast={() => {}} go={() => {}} />));
  const click = async (t: string) => {
    const b = [...document.querySelectorAll("button")].find((x) => x.textContent?.trim() === t);
    if (!b) throw new Error("no button " + t);
    await act(async () => b.click());
  };
  return { el, click, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("Datasets states (StateMatrix)", () => {
  it("Empty: No datasets yet, with Build", async () => {
    const m = await mount(domain());
    expect(m.el.querySelector('[data-testid="datasets-empty"]')!.textContent).toContain("No datasets yet");
    expect(m.el.textContent).toContain("Local first. Nothing is shared unless you publish a version.");
    m.done();
  });
  // L8-WP16b: publishing (fl_dataset_publish_propose, behind core's license + PII gate) and cleaning
  // (fl_dataset_clean_propose, a HIC-1 diff card) are live through Hermes; the panes say how.
  it("Publish goes through Hermes after core's license and PII checks; DatasetRegistry state is named; no button here", async () => {
    const m = await mount(domain());
    await m.click("Publish");
    const t = m.el.querySelector('[data-testid="publish-hermes"]')!.textContent!;
    expect(t).toContain("DatasetRegistry: Not available yet on this network");
    expect(t).toContain("Ask Hermes to publish a version");
    expect(t).toContain("scans exactly those rows for private information");
    expect(t).not.toContain("not in this build");
    expect([...m.el.querySelectorAll("button")].map((b) => b.textContent)).not.toContain("Sign and publish");
    m.done();
  });
  it("Clean with Hermes in the preview: the store needs the desktop app, never 'not in this build'", async () => {
    // L8-WP09a replaced "Cleaning with Hermes is not in this build": cleaning is live in the desktop
    // app (datasetsVersions.test.tsx); the web preview's store refuses every read and the pane says so.
    const m = await mount(domain());
    await m.click("Clean with Hermes");
    expect(m.el.textContent).not.toContain("Cleaning with Hermes is not in this build");
    expect(m.el.textContent).toContain("The dataset store could not be read, so there is nothing to clean: datasets need the desktop app");
    m.done();
  });
  it("Clean with Hermes: each change is a diff card you accept or reject", async () => {
    const m = await mount(domain());
    await m.click("Clean with Hermes");
    const t = m.el.querySelector('[data-testid="clean-hermes"]')!.textContent!;
    expect(t).toContain("Ask Hermes to clean a version");
    expect(t).toContain("accept or reject");
    expect(t).not.toContain("not in this build");
    m.done();
  });
  it("Unavailable in the preview: collecting from a site needs the desktop app", async () => {
    const m = await mount(domain());
    await m.click("Build a dataset");
    await m.click("Collect from a site");
    const d = document.querySelector('[role="dialog"]')!;
    // L8-WP08b replaced "Collecting from a site is not in this build": the site source is live in
    // the desktop app (datasetsSite.test.tsx); the web preview has no collector and says so, and no
    // Build control is offered for it.
    await act(async () => {});
    expect(d.textContent).not.toContain("Collecting from a site is not in this build");
    expect(d.textContent).toContain("Collecting from a site needs the desktop app");
    expect(d.querySelector('[data-testid="ds-build"]')).toBeNull();
    expect(d.querySelector('[data-testid="ds-site-check"]')).toBeNull();
    // L8-WP08a replaced "Building from a folder on this device is not in this build": Local files is
    // live in the desktop app (datasetsFolder.test.tsx); here, in the web preview, it says so.
    await m.click("Local files");
    await act(async () => {});
    expect(d.textContent).not.toContain("not in this build. When it is, files are read in place");
    expect(d.textContent).toContain("Building from a folder needs the desktop app");
    m.done();
  });
  it("Hermes conversations: Build stays off until consent is on (off by default)", async () => {
    const m = await mount(domain());
    await m.click("Build a dataset");
    const d = document.querySelector('[role="dialog"]')!;
    expect(d.textContent).toContain("Training on them needs your consent, which is off by default.");
    expect(d.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!.disabled).toBe(true);
    m.done();
  });
  it("Success: with consent on, a set is built and shown with its rows and hash", async () => {
    const fl = domain({ trajectoryStatus: vi.fn(async () => status(true, 0)) });
    const m = await mount(fl);
    await m.click("Build a dataset");
    const btn = document.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!;
    expect(btn.disabled).toBe(false);
    await act(async () => btn.click());
    expect(fl.buildTrainingSet).toHaveBeenCalledWith(500);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(m.el.textContent).toContain("Verified Hermes conversations");
    expect(m.el.textContent).toContain("42");
    expect(m.el.textContent).toContain(SET.sha256);
    expect(m.el.textContent).toContain("Redacted, verified conversations only");
    m.done();
  });
  it("Failure: core's refusal to build is shown, nothing is invented", async () => {
    const fl = domain({ trajectoryStatus: vi.fn(async () => status(true, 0)), buildTrainingSet: vi.fn(async () => Promise.reject(new Error("no verified conversations recorded yet"))) });
    const m = await mount(fl);
    await m.click("Build a dataset");
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="ds-build"]')!.click());
    expect(m.el.textContent).toContain("no verified conversations recorded yet");
    m.done();
  });
  it("Unavailable: a failed store read is said, never 'no datasets'", async () => {
    const m = await mount(domain({ trajectoryStatus: vi.fn(async () => Promise.reject(new Error("store locked"))) }));
    expect(m.el.textContent).toContain("store locked");
    expect(m.el.querySelector('[data-testid="datasets-empty"]')).toBeNull();
    m.done();
  });
});

describe("Datasets on the shipped TOK1B book", () => {
  it("the Publish pane names DatasetRegistry deployed, still through Hermes, with no button here", async () => {
    const m = await mount(domain(), realBook);
    await m.click("Publish");
    const t = m.el.querySelector('[data-testid="publish-hermes"]')!.textContent!;
    expect(t).toContain("DatasetRegistry: deployed");
    expect(t).not.toContain("Not available yet on this network");
    expect(t).toContain("Ask Hermes to publish a version");
    expect([...m.el.querySelectorAll("button")].map((b) => b.textContent)).not.toContain("Sign and publish");
    m.done();
  });
});
