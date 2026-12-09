// @vitest-environment node
//
// Owner decision 2026-12-07 (genesis gate): 0.6.0 enforces Ed25519 + ML-DSA-65 on capsules, so a
// signed 0.6.0+ release must not ship an agent-runtime revision whose BUNDLED_PUBLISHER_PQ_KEY is
// empty. Red first: the check did not exist.
import { describe, expect, it } from "vitest";
import { agentRuntimePin, checkBundledPqKey } from "./capsule-pq-key.mjs";

const bytes = (n) => Array.from({ length: n }, (_, i) => `0x${(i % 256).toString(16).padStart(2, "0")}`).join(", ");
const src = (rhs) => `pub const BUNDLED_PUBLISHER_KEY: [u8; 32] = [0x01];\npub const BUNDLED_PUBLISHER_PQ_KEY: Option<&[u8]> = ${rhs};\n`;

describe("capsule PQ key gate", () => {
  it("refuses an empty (None) key", () => {
    expect(checkBundledPqKey(src("None"))).toMatch(/not pinned/);
  });
  it("refuses a missing const", () => {
    expect(checkBundledPqKey("pub const X: u8 = 1;")).toMatch(/not found/);
  });
  it("refuses a key of the wrong length", () => {
    expect(checkBundledPqKey(src(`Some(&[${bytes(10)}])`))).toMatch(/1952/);
  });
  it("accepts a 1952-byte ML-DSA-65 key", () => {
    expect(checkBundledPqKey(src(`Some(&[${bytes(1952)}])`))).toBe(null);
  });
  it("accepts a key included from a file (its length is checked by the runtime's own tests)", () => {
    expect(checkBundledPqKey(src(`Some(include_bytes!("pq_key.bin"))`))).toBe(null);
  });
  it("reads the agent-runtime pin from release/components.json", async () => {
    const { readFileSync } = await import("node:fs");
    const pin = agentRuntimePin(JSON.parse(readFileSync(new URL("../../release/components.json", import.meta.url), "utf8")));
    expect(pin.repo).toBe("CitrateNetwork/citrate-agent-runtime");
    expect(pin.rev).toMatch(/^[0-9a-f]{40}$/);
  });
});
