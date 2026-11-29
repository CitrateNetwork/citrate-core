// @vitest-environment node
//
// L0-WP01r: the floors in .github/workflows/src-tauri-lifecycle-platforms.yml (AR-L0-WP01k, #973)
// are the counts of a named main run, so each floor says which tests it locks in. A count above a
// floor passes with a notice; an L0 PR raises the floor and this record together, from the run it
// names. Each platform's total floor is the sum of its module floors.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const WORKFLOW = path.resolve(here, "..", "..", ".github", "workflows", "src-tauri-lifecycle-platforms.yml");

const MODULES = ["shutdown_floor", "owned_floor", "comms_floor", "cluster_floor"];

// Passed counts of each module filter on main 4fe97b77, run 46233563083 (2026-11-29), which holds
// core #909's five comms::tests (L4-WP04: Windows 35 -> 40, macOS-15 36 -> 41).
const MEASURED = {
  Windows: { shutdown_floor: 2, owned_floor: 9, comms_floor: 40, cluster_floor: 25, total_floor: 76 },
  "macOS-15": { shutdown_floor: 5, owned_floor: 16, comms_floor: 41, cluster_floor: 25, total_floor: 87 },
};

/** The matrix `include:` rows as { platform: { key: number } } (floors and hermes_self_skips). */
function matrixRows(yml) {
  const rows = {};
  let cur = null;
  for (const line of yml.split("\n")) {
    const p = /^\s+- platform:\s*(\S+)\s*$/.exec(line);
    if (p) {
      cur = rows[p[1]] = {};
      continue;
    }
    const kv = /^\s+([a-z_]+_floor|hermes_self_skips):\s*(\S+)\s*$/.exec(line);
    if (cur && kv) cur[kv[1]] = /^[1-9][0-9]*$/.test(kv[2]) ? Number(kv[2]) : kv[2];
  }
  return rows;
}

describe("src-tauri lifecycle floors (L0-WP01r)", () => {
  const rows = matrixRows(fs.readFileSync(WORKFLOW, "utf8"));

  it("reads exactly the two platforms", () => {
    expect(Object.keys(rows).sort()).toEqual(["Windows", "macOS-15"].sort());
  });

  it("each floor is the measured count of the named main run", () => {
    for (const [platform, want] of Object.entries(MEASURED)) {
      for (const [key, n] of Object.entries(want)) {
        expect(rows[platform][key], `${platform} ${key}`).toBe(n);
      }
    }
  });

  it("each total floor is the sum of its module floors", () => {
    for (const [platform, r] of Object.entries(rows)) {
      const sum = MODULES.reduce((a, k) => a + r[k], 0);
      expect(r.total_floor, platform).toBe(sum);
    }
  });

  it("the step summary prints the floors from the matrix, not copies", () => {
    const yml = fs.readFileSync(WORKFLOW, "utf8");
    expect(yml).not.toMatch(/Floors: shutdown [0-9]/);
    expect(yml).toMatch(/total_floor=\$\{\{ matrix\.total_floor \}\}/);
  });
});
