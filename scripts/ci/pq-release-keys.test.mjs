// @vitest-environment node
//
// Owner decision 2026-12-07 (genesis gate): 0.6.0 enforces Ed25519 + ML-DSA-65 dual signatures
// on release (updater feed) and catalog artifacts, so a signed release of 0.6.0 or later must not
// be cut while the post-quantum release keys are unpinned. Red first: the gate and the pinned-key
// file did not exist.
import { describe, expect, it } from "vitest";
import { checkPinned, gateApplies } from "./pq-release-keys.mjs";

const hex = (n) => "ab".repeat(n);
const full = {
  format: "citrate-core pq release keys v1",
  updater: { ed25519: hex(32), ml_dsa_65: hex(1952) },
  catalog: { ed25519: "cd".repeat(32), ml_dsa_65: "cd".repeat(1952) },
};
const empty = {
  format: "citrate-core pq release keys v1",
  updater: { ed25519: "", ml_dsa_65: "" },
  catalog: { ed25519: "", ml_dsa_65: "" },
};

describe("pq release keys gate", () => {
  it("applies to signed releases of 0.6.0 and later only", () => {
    expect(gateApplies("0.6.0")).toBe(true);
    expect(gateApplies("0.6.1")).toBe(true);
    expect(gateApplies("1.0.0")).toBe(true);
    expect(gateApplies("0.5.9")).toBe(false);
    expect(gateApplies("0.6.0-qa.1")).toBe(false); // unsigned QA builds
  });

  it("refuses unpinned, partly pinned, malformed or reused keys", () => {
    expect(checkPinned(empty)).toMatch(/updater keys are not pinned/);
    expect(checkPinned({ ...full, catalog: empty.catalog })).toMatch(/catalog keys are not pinned/);
    expect(checkPinned({ ...full, updater: { ...full.updater, ml_dsa_65: hex(10) } })).toMatch(/1952 bytes/);
    expect(checkPinned({ ...full, updater: { ...full.updater, ed25519: "zz".repeat(32) } })).toMatch(/hex/);
    expect(checkPinned({ ...full, catalog: full.updater })).toMatch(/must differ/);
    expect(checkPinned({ ...full, format: "x" })).toMatch(/format/);
  });

  it("accepts a fully pinned, separated key set", () => {
    expect(checkPinned(full)).toBe(null);
  });

  it("the shipped file parses and is all-or-nothing per role", async () => {
    const { readFileSync } = await import("node:fs");
    const keys = JSON.parse(readFileSync(new URL("../../src-tauri/src/lanes/l9/pq_release_keys.json", import.meta.url), "utf8"));
    for (const role of ["updater", "catalog"]) {
      const k = keys[role];
      expect(Boolean(k.ed25519)).toBe(Boolean(k.ml_dsa_65));
    }
  });
});
