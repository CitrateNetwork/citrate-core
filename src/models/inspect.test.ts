// L5-WP03: the Hugging Face repo inspection view (role, size, licence, warnings) and the catalog
// row line (the commit and the companions). The inspection comes from `model_catalog_inspect`
// (src-tauri/src/model_catalog.rs); these tests drive the pure view over its JSON shape.
import { describe, it, expect } from "vitest";
import type { CatalogHit, RepoInspection } from "../bridge/domains";
import { catalogHitDetail, humanBytes, inspectionView, roleLabel } from "./inspect";

const COMMIT = "8903cb408c7df39cde2ed15fac397e6d7be92951";

function inspection(over: Partial<RepoInspection> = {}): RepoInspection {
  return {
    repo: "ggml-org/gemma-4-E4B-it-GGUF",
    commit: COMMIT,
    files: [
      { path: "README.md", sizeBytes: 648, sha256: null, role: "other", quant: null },
      { path: "gemma-4-E4B-it-Q4_0.gguf", sizeBytes: 4_590_807_392, sha256: "a555", role: "weights", quant: "Q4_0" },
      { path: "mmproj-gemma-4-E4B-it-Q8_0.gguf", sizeBytes: 559_874_848, sha256: "9257", role: "mmproj", quant: "Q8_0" },
      { path: "mtp-gemma-4-E4B-it-Q4_0.gguf", sizeBytes: 59_678_240, sha256: "d19a", role: "draft", quant: "Q4_0" },
    ],
    license: { spdx: "Apache-2.0", name: null, url: null, gated: false, acceptance: "not_needed" },
    caps: {},
    customCode: false,
    warnings: [],
    ...over,
  };
}

describe("inspectionView (L5-WP03)", () => {
  it("lists every file with its role, size and quant", () => {
    const v = inspectionView(inspection());
    expect(v.title).toBe("ggml-org/gemma-4-E4B-it-GGUF");
    expect(v.commitLine).toBe("At commit 8903cb4");
    expect(v.rows).toEqual([
      { path: "README.md", role: "Other file (never downloaded)", size: "1 MB", quant: null },
      { path: "gemma-4-E4B-it-Q4_0.gguf", role: "Model weights", size: "4.6 GB", quant: "Q4_0" },
      { path: "mmproj-gemma-4-E4B-it-Q8_0.gguf", role: "Vision and audio projector", size: "560 MB", quant: "Q8_0" },
      { path: "mtp-gemma-4-E4B-it-Q4_0.gguf", role: "Draft model", size: "60 MB", quant: "Q4_0" },
    ]);
    expect(roleLabel("adapter")).toBe("Adapter");
  });

  it("states the licence, its acceptance and the gated repo", () => {
    expect(inspectionView(inspection()).licenseLine).toBe("Licence: Apache-2.0");
    const other = inspection({
      license: { spdx: null, name: "Gemma Terms of Use", url: "https://ai.google.dev/gemma/terms", gated: true, acceptance: "needed" },
    });
    expect(inspectionView(other).licenseLine).toBe("Licence: Gemma Terms of Use (needs your acceptance) · gated on Hugging Face");
    const none = inspection({ license: { spdx: null, name: null, url: null, gated: null, acceptance: "needed" } });
    expect(inspectionView(none).licenseLine).toBe("Licence: not stated (needs your acceptance)");
  });

  it("passes the warnings through as core wrote them, and says when there are none", () => {
    const warnings = ["This repo ships code (2 files). Citrate never downloads or runs it."];
    expect(inspectionView(inspection({ customCode: true, warnings })).warnings).toEqual(warnings);
    expect(inspectionView(inspection()).warnings).toEqual([]);
  });
});

describe("catalogHitDetail (L5-WP03)", () => {
  const hit: CatalogHit = {
    id: `hf:ggml-org/gemma-4-E4B-it-GGUF/gemma-4-E4B-it-Q4_0.gguf@${COMMIT}`,
    source: "hf",
    repo: "ggml-org/gemma-4-E4B-it-GGUF",
    file: "gemma-4-E4B-it-Q4_0.gguf",
    revision: COMMIT,
    sizeBytes: 4_590_807_392,
    sha256: "a555",
    kind: "gguf",
    companions: [
      { path: "mmproj-gemma-4-E4B-it-Q8_0.gguf", sizeBytes: 559_874_848, sha256: "9257", role: "mmproj", quant: "Q8_0" },
      { path: "mtp-gemma-4-E4B-it-Q4_0.gguf", sizeBytes: 59_678_240, sha256: "d19a", role: "draft", quant: "Q4_0" },
    ],
  };

  it("names the commit and each companion with its size", () => {
    expect(catalogHitDetail(hit)).toBe(
      "at commit 8903cb4 · companions: mmproj-gemma-4-E4B-it-Q8_0.gguf (projector, 560 MB), mtp-gemma-4-E4B-it-Q4_0.gguf (draft, 60 MB)",
    );
  });

  it("says nothing it does not know: no commit for a release tag, no companions line without companions", () => {
    expect(catalogHitDetail({ ...hit, companions: undefined })).toBe("at commit 8903cb4");
    expect(catalogHitDetail({ ...hit, source: "github", revision: "v1.0", companions: [] })).toBeNull();
    expect(catalogHitDetail({ ...hit, revision: "main", companions: [] })).toBeNull();
  });

  it("humanBytes keeps the Models screen's wording", () => {
    expect(humanBytes(0)).toBe("—");
    expect(humanBytes(4_590_807_392)).toBe("4.6 GB");
    expect(humanBytes(15_053_092_064)).toBe("15 GB");
    expect(humanBytes(648)).toBe("1 MB");
  });
});
