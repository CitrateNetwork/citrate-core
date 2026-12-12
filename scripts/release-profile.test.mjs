// @vitest-environment node
//
// L0-WP24h: the app binary (citrate-core) is built with the workspace [profile.release]. At main
// 68193914 the macOS bin/citrate-core was 62.7 MB against release/budgets.json's 61.0 MB row, and the
// workspace set no release options (default: no LTO, 16 codegen units, symbol table kept). The cheap
// settings (lead decision 2026-12-10): stripped symbols, one codegen unit, thin LTO. These tests
// fail if one leaves, and keep panic and opt-level at their defaults (panic unwind: tokio and the
// Tauri command layer isolate a panicking task; opt-level 3: size comes from LTO and stripping,
// not from trading speed away).
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/** `key = value` pairs of one `[table]` in a TOML file (comments dropped; one-line values only). */
export function tomlTable(text, table) {
  const out = new Map();
  let inTable = false;
  for (const raw of text.split("\n")) {
    const line = raw.replace(/#.*$/, "").trim();
    if (line.startsWith("[")) {
      inTable = line === `[${table}]`;
      continue;
    }
    if (!inTable || !line) continue;
    const eq = line.indexOf("=");
    if (eq > 0) out.set(line.slice(0, eq).trim(), line.slice(eq + 1).trim());
  }
  return out;
}

describe("workspace release profile (app size budget)", () => {
  const profile = tomlTable(fs.readFileSync(path.join(root, "Cargo.toml"), "utf8"), "profile.release");

  it("strips symbols", () => expect(profile.get("strip")).toBe('"symbols"'));
  it("builds one codegen unit", () => expect(profile.get("codegen-units")).toBe("1"));
  it("uses thin LTO", () => expect(profile.get("lto")).toBe('"thin"'));
  it("keeps panic and opt-level at their defaults", () => {
    expect(profile.has("panic")).toBe(false);
    expect(profile.has("opt-level")).toBe(false);
  });
  it("the reader sees only its own table", () => {
    const t = tomlTable('[profile.dev]\nstrip = "none"\n[profile.release]\nlto = "thin" # c\n[x]\nlto = 1\n', "profile.release");
    expect([...t]).toEqual([["lto", '"thin"']]);
  });
});
