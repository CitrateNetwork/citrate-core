// SETUP-BADGE-066 (Core 0.6.6): a model download that waits for the member's approval says so at
// once. The licence sheet (L5-WP04, same preflight and acceptance logic) used to render under the
// search results, so Download looked broken until the member scrolled down. Now:
//   - the sheet is pinned at the top of Marketplace > Models (sticky), named for the model;
//   - the row's button reads "Awaiting your approval" and, pressed, brings the sheet into view and
//     focuses it (no second preflight);
//   - while core's preflight answers, the button reads "Checking";
//   - Accept and Cancel behave exactly as before.
// `bridge.media.preflight` / `acceptLicense` and `bridge.modelsCatalog.*` are replaced by fixtures
// here (Rule 1: stand-ins for the commands, never evidence of a real download).
import { readFileSync } from "node:fs";
import { describe, it, expect, afterEach, beforeEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Models } from "../surfaces/Models";
import { bridge } from "../bridge";
import { modelsSlice } from "../shell/slices/models";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";
import type { ModelDescriptor } from "../bridge/domains";
import type { DownloadPreflight } from "../bridge/lanes/l5";
import { capsStore } from "./capabilityBadges";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const COMMIT = "89abcdef0123456789abcdef0123456789abcdef";
const hit: ModelDescriptor = { id: `hf:acme/restricted/r-Q4_0.gguf@${COMMIT}`, source: "hf", repo: "acme/restricted", file: "r-Q4_0.gguf", sizeBytes: 4_000_000_000, sha256: "", kind: "gguf" };
const other: ModelDescriptor = { id: `hf:acme/open/o-Q4_0.gguf@${COMMIT}`, source: "hf", repo: "acme/open", file: "o-Q4_0.gguf", sizeBytes: 3_000_000_000, sha256: "", kind: "gguf" };

function pre(over: Partial<DownloadPreflight> = {}): DownloadPreflight {
  return {
    id: hit.id,
    repo: "acme/restricted",
    commit: COMMIT,
    file: "r-Q4_0.gguf",
    sizeBytes: 4_000_000_000,
    license: { spdx: null, name: "acme-community", url: "https://example.com/l", gated: false, acceptance: "needed" },
    licenseKey: "acme-community",
    sheetId: "00112233445566778899aabbccddeeff",
    gatedNote: null,
    freeBytes: 50_000_000_000,
    needBytes: 4_268_435_456,
    diskError: null,
    ...over,
  };
}

let root: Root | null = null;
let el: HTMLElement | null = null;
const scrolled: Element[] = [];

async function settle() {
  await act(async () => void (await Promise.resolve()));
  await act(async () => void (await Promise.resolve()));
}

async function mountModels() {
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
  await act(async () => root!.render(<Models store={{ toast: () => {} } as unknown as Store} s={freshState("p1")} />));
  await settle();
  return el;
}

const button = (text: string | RegExp) =>
  [...(el?.querySelectorAll("button") ?? [])].find((b) => (typeof text === "string" ? b.textContent === text : text.test(b.textContent ?? ""))) as HTMLButtonElement | undefined;
const rowButton = (file: string) => {
  const row = [...(el?.querySelectorAll("div") ?? [])].find((d) => d.firstElementChild?.firstElementChild?.textContent === file);
  return [...(row?.querySelectorAll("button") ?? [])].pop() as HTMLButtonElement | undefined;
};

beforeEach(() => {
  capsStore.reset();
  vi.spyOn(bridge.modelsCatalog, "local").mockResolvedValue([]);
  vi.spyOn(bridge.media, "capabilitiesList").mockResolvedValue([]);
  modelsSlice.set({ local: [], partials: [], results: [hit, other], downloadingId: null, downloadPct: null, error: null });
  scrolled.length = 0;
  Element.prototype.scrollIntoView = function (this: Element) {
    scrolled.push(this);
  } as Element["scrollIntoView"];
});

afterEach(() => {
  act(() => root?.unmount());
  el?.remove();
  root = null;
  el = null;
  vi.restoreAllMocks();
  modelsSlice.set({ local: [], partials: [], results: [], downloadingId: null, downloadPct: null, error: null });
  capsStore.reset();
});

describe("a download waiting for approval", () => {
  it("pins the approval at the top of the page, named for the model, and focuses it", async () => {
    vi.spyOn(bridge.media, "preflight").mockResolvedValue(pre());
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    await settle();
    const top = el?.querySelector('[data-testid="models-approval-top"]') as HTMLElement | null;
    expect(top).not.toBeNull();
    expect(top?.style.position).toBe("sticky");
    const sheet = top?.querySelector('[data-testid="license-sheet"]') as HTMLElement | null;
    expect(sheet).not.toBeNull();
    expect(sheet?.textContent).toContain("Waiting for your approval");
    expect(sheet?.textContent).toContain("r-Q4_0.gguf");
    // Above every section of the page: the model in use, this machine's models and the search.
    const onMachine = [...(el?.querySelectorAll("span") ?? [])].find((s) => s.textContent === "On this machine") as HTMLElement;
    expect(sheet!.compareDocumentPosition(onMachine) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // Only one copy: nothing left under the results.
    expect(el?.querySelectorAll('[data-testid="license-sheet"]').length).toBe(1);
    expect(document.activeElement).toBe(sheet);
    expect(scrolled).toContain(sheet);
  });

  it("the row says Awaiting your approval; pressing it returns to the prompt without a second preflight", async () => {
    const preflight = vi.spyOn(bridge.media, "preflight").mockResolvedValue(pre());
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    await settle();
    const waiting = rowButton("r-Q4_0.gguf");
    expect(waiting?.textContent).toBe("Awaiting your approval");
    expect(waiting?.disabled).toBe(false);
    expect(waiting?.getAttribute("aria-controls")).toBe("models-approval");
    // Another model's row waits: one approval at a time.
    expect(rowButton("o-Q4_0.gguf")?.disabled).toBe(true);
    (document.activeElement as HTMLElement | null)?.blur();
    scrolled.length = 0;
    await act(async () => waiting?.click());
    expect(preflight).toHaveBeenCalledTimes(1);
    expect(document.activeElement?.id).toBe("models-approval");
    expect(scrolled.length).toBe(1);
  });

  it("reads Checking while core's preflight answers", async () => {
    let answer: (p: DownloadPreflight) => void = () => {};
    vi.spyOn(bridge.media, "preflight").mockReturnValue(new Promise((r) => (answer = r)));
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    expect(rowButton("r-Q4_0.gguf")?.textContent).toBe("Checking…");
    await act(async () => answer(pre()));
    await settle();
    expect(rowButton("r-Q4_0.gguf")?.textContent).toBe("Awaiting your approval");
  });

  it("Accept records the acceptance and downloads, as before", async () => {
    vi.spyOn(bridge.media, "preflight").mockResolvedValue(pre());
    const accept = vi.spyOn(bridge.media, "acceptLicense").mockResolvedValue({ repo: "acme/restricted", commit: COMMIT, licenseKey: "acme-community", acceptedAtMs: 1 });
    const download = vi.spyOn(bridge.modelsCatalog, "download").mockResolvedValue(undefined as never);
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    await settle();
    await act(async () => (el?.querySelector('[data-testid="license-accept"]') as HTMLButtonElement).click());
    await settle();
    expect(accept).toHaveBeenCalledWith("acme/restricted", COMMIT, "acme-community", "00112233445566778899aabbccddeeff");
    expect(download).toHaveBeenCalledWith(hit.id, expect.any(Function));
    expect(el?.querySelector('[data-testid="models-approval-top"]')).toBeNull();
  });

  it("Cancel removes the prompt and the row offers Download again", async () => {
    vi.spyOn(bridge.media, "preflight").mockResolvedValue(pre());
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    await settle();
    await act(async () => button("Cancel")?.click());
    expect(el?.querySelector('[data-testid="models-approval-top"]')).toBeNull();
    expect(rowButton("r-Q4_0.gguf")?.textContent).toBe("Download");
  });

  it("too little disk is shown at the top too, without asking for an approval it cannot take", async () => {
    vi.spyOn(bridge.media, "preflight").mockResolvedValue(pre({ sheetId: null, diskError: "DiskFull: this download needs 4.3 GB free; the disk has 1.0 GB free." }));
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    await settle();
    const sheet = el?.querySelector('[data-testid="models-approval-top"] [data-testid="license-sheet"]');
    expect(sheet?.textContent).toContain("This download cannot start yet");
    expect(sheet?.textContent).not.toContain("Waiting for your approval");
    expect(sheet?.textContent).toContain("needs 4.3 GB free");
    expect(rowButton("r-Q4_0.gguf")?.textContent).toBe("See why above");
  });

  it("member copy has no em-dash", async () => {
    vi.spyOn(bridge.media, "preflight").mockResolvedValue(pre());
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    await settle();
    expect(el?.querySelector('[data-testid="models-approval-top"]')?.textContent).not.toContain("—");
  });

  it("a download that needs no approval starts at once, with no prompt", async () => {
    vi.spyOn(bridge.media, "preflight").mockResolvedValue(
      pre({ license: { spdx: "Apache-2.0", name: null, url: null, gated: false, acceptance: "not_needed" }, licenseKey: "Apache-2.0", sheetId: null }),
    );
    const download = vi.spyOn(bridge.modelsCatalog, "download").mockResolvedValue(undefined as never);
    await mountModels();
    await act(async () => rowButton("r-Q4_0.gguf")?.click());
    await settle();
    expect(download).toHaveBeenCalledTimes(1);
    expect(el?.querySelector('[data-testid="models-approval-top"]')).toBeNull();
  });

  it("the Models source renders the sheet once, before the page's sections", () => {
    const src = readFileSync("src/surfaces/Models.tsx", "utf8");
    expect(src.split("<LicenseSheet").length).toBe(2);
    expect(src.indexOf("<LicenseSheet")).toBeLessThan(src.indexOf("On this machine"));
  });
});
