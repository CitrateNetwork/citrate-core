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
  // B-6 (2026-12-11): agent-runtime e8008c36 (#163) pins the key through a named array const,
  // `Some(&BUNDLED_PUBLISHER_PQ_KEY_BYTES)` with `const BUNDLED_PUBLISHER_PQ_KEY_BYTES: [u8; 1952] = [..]`.
  // Red first: the gate refused that form, so a signed 0.6.0 cut would have failed on a pinned key.
  const named = (len, n, name = "BUNDLED_PUBLISHER_PQ_KEY_BYTES", ref = name) =>
    src(`Some(&${ref})`) + `\n/// doc\nconst ${name}: [u8; ${len}] = [\n    ${bytes(n)},\n];\n`;
  it("accepts a key pinned through a named 1952-byte array const (agent-runtime e8008c36)", () => {
    expect(checkBundledPqKey(named(1952, 1952))).toBe(null);
  });
  it("refuses a named const of the wrong declared length", () => {
    expect(checkBundledPqKey(named(32, 32))).toMatch(/1952/);
  });
  it("refuses a named const whose byte list does not match 1952", () => {
    expect(checkBundledPqKey(named(1952, 1951))).toMatch(/1952/);
  });
  it("refuses a reference to a const that is not in the file", () => {
    expect(checkBundledPqKey(named(1952, 1952, "OTHER_BYTES", "BUNDLED_PUBLISHER_PQ_KEY_BYTES"))).toMatch(/not found/);
  });
  it("reads the agent-runtime pin from release/components.json", async () => {
    const { readFileSync } = await import("node:fs");
    const pin = agentRuntimePin(JSON.parse(readFileSync(new URL("../../release/components.json", import.meta.url), "utf8")));
    expect(pin.repo).toBe("CitrateNetwork/citrate-agent-runtime");
    expect(pin.rev).toMatch(/^[0-9a-f]{40}$/);
  });
});
