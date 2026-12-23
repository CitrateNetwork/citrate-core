// @vitest-environment node
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { CARGO_HOST_ONLY_REASON, cargoAllowedHere } from "./cargo-host.mjs";

const scripts = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");

describe("cargo-host: tests never start cargo on the Mac", () => {
  it("refuses darwin and allows the Linux build hosts and CI", () => {
    expect(cargoAllowedHere("darwin")).toBe(false);
    expect(cargoAllowedHere("linux")).toBe(true);
    expect(CARGO_HOST_ONLY_REASON).toContain("cargo on macOS is disallowed by owner rule");
  });

  it("every scripts/ test that spawns cargo is gated by it", () => {
    const offenders = [];
    for (const f of fs.readdirSync(scripts, { recursive: true })) {
      if (!/\.test\.mjs$/.test(f) || f.includes("node_modules")) continue;
      const src = fs.readFileSync(path.join(scripts, f), "utf8");
      if (/(spawnSync|execFileSync|spawn|execFile)\(\s*["']cargo["']/.test(src) && !/cargoAllowedHere\(\)/.test(src)) offenders.push(f);
    }
    expect(offenders).toEqual([]);
  });
});
