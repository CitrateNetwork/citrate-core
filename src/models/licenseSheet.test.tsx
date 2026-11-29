// L5-WP04: the licence sheet the Models screen shows when the member presses Download. Its data
// is core's `model_catalog_preflight` (src-tauri/src/model_catalog.rs): the licence at the repo's
// commit, the sheet's single-use token when acceptance is needed, and the disk check.
import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { DownloadPreflight } from "../bridge/lanes/l5";
import { LicenseSheet, licenseSheetView, needsSheet } from "./licenseSheet";

const COMMIT = "89abcdef0123456789abcdef0123456789abcdef";

function pre(over: Partial<DownloadPreflight> = {}): DownloadPreflight {
  return {
    id: `hf:acme/restricted/r-Q4_0.gguf@${COMMIT}`,
    repo: "acme/restricted",
    commit: COMMIT,
    file: "r-Q4_0.gguf",
    sizeBytes: 4_000_000_000,
    license: { spdx: null, name: "acme-community", url: "https://example.com/l", gated: false, acceptance: "needed" },
    licenseKey: "acme-community",
    acceptToken: "00112233445566778899aabbccddeeff",
    gatedNote: null,
    freeBytes: 50_000_000_000,
    needBytes: 4_268_435_456,
    diskError: null,
    ...over,
  };
}

const html = (p: DownloadPreflight) =>
  renderToStaticMarkup(<LicenseSheet preflight={p} onAccept={() => {}} onCancel={() => {}} />).replace(/<!-- -->/g, "");

describe("L5-WP04 licence sheet", () => {
  it("a restricted licence shows its name, link and commit, and Accept", () => {
    const v = licenseSheetView(pre());
    expect(v.licenseLine).toBe("Licence: acme-community");
    expect(v.link).toBe("https://example.com/l");
    expect(v.commitLine).toBe(`acme/restricted at commit ${COMMIT.slice(0, 7)}`);
    expect(v.canAccept).toBe(true);
    const h = html(pre());
    expect(h).toContain("acme-community");
    expect(h).toContain('href="https://example.com/l"');
    expect(h).toContain(COMMIT.slice(0, 7));
    expect(h).toContain('data-testid="license-accept"');
    expect(h).toContain("Nothing downloads until you accept");
  });

  it("an open licence with enough disk needs no sheet; too little disk does, without Accept", () => {
    const open = pre({ license: { spdx: "Apache-2.0", name: null, url: "https://spdx.org/licenses/Apache-2.0.html", gated: false, acceptance: "not_needed" }, licenseKey: "Apache-2.0", acceptToken: null });
    expect(needsSheet(open)).toBe(false);
    expect(needsSheet(pre())).toBe(true);
    const full = { ...open, diskError: "DiskFull: this download needs 4.3 GB free (4.0 GB for the file and 256 MB to spare); the disk has 1.0 GB free." };
    expect(needsSheet(full)).toBe(true);
    const h = html(full);
    expect(h).toContain("needs 4.3 GB free");
    expect(h).not.toContain('data-testid="license-accept"');
    expect(licenseSheetView(full).canAccept).toBe(false);
  });

  it("a gated repo says where the token comes from; a non-https link is never a link", () => {
    const g = pre({ gatedNote: "Connect Hugging Face in Settings" });
    expect(html(g)).toContain("Connect Hugging Face in Settings");
    const bad = pre({ license: { spdx: null, name: "x", url: "javascript:alert(1)", gated: false, acceptance: "needed" } });
    expect(licenseSheetView(bad).link).toBeNull();
    expect(html(bad)).not.toContain("javascript:");
  });
});
