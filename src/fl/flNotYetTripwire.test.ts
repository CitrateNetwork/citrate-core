// L8-WP16e: the FL "not yet" tripwire (planset v060 L8-WP16 acceptance, E12 / F-17). Shipped FL
// copy may not GROW its "not in this build / not bundled / activating soon / not deployed yet / in
// a later build" lines: each file has a ceiling (today's count), a file not listed has none, and the
// total only goes down as L8-WP16 makes each spot live. Comments are not shipped copy and are not
// counted. The money surfaces' required dark words (PAYOUTS_DARK, OPEN_WAITS_FOR_GSEC,
// JOIN_WAITS_FOR_GSEC) and "Not available yet on this network" (a contract not in the book) are
// not matched by these patterns: they are the honest words, not an unfinished feature.
// When a PR removes one, lower that file's ceiling here (or drop the row at 0).
import { describe, expect, it } from "vitest";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

const NOT_YET = /not in this build|not bundled|activating soon|not deployed yet|in a later build/i;

/** Today's shipped occurrences per file (non-comment lines), 2026-11-30. */
export const CEILING: Record<string, number> = {
  "src/agent/flPayoutTools.ts": 1,
  "src/agent/flPrompt.ts": 1,
  "src/fl/Datasets.tsx": 3,
  "src/fl/FlBand.tsx": 1,
  "src/fl/FlRoundsPanel.tsx": 1,
  "src/fl/RoundsNotLive.tsx": 1,
  "src/fl/RoundsRoute.tsx": 1,
  "src/fl/flSnapshot.ts": 1,
  "src/fl/myWork.ts": 1,
  "src/surfaces/ALF.tsx": 1,
};

const isTest = (p: string) => /\.test\.tsx?$|__snapshots__|\/fixtures\//.test(p);

function walk(dir: string, out: string[] = []): string[] {
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (/\.tsx?$/.test(n) && !isTest(p)) out.push(p);
  }
  return out;
}

/** The FL shipped-copy files: src/fl/**, src/surfaces/ALF.tsx, src/agent/fl*.ts. */
export function flFiles(): string[] {
  const agent = readdirSync("src/agent")
    .filter((n) => n.startsWith("fl") && /\.tsx?$/.test(n))
    .map((n) => join("src/agent", n))
    .filter((p) => !isTest(p));
  return [...walk("src/fl"), "src/surfaces/ALF.tsx", ...agent].sort();
}

/** Lines that are code, not comments, and match NOT_YET. */
export function notYetLines(src: string): string[] {
  let inBlock = false;
  const hits: string[] = [];
  for (const raw of src.split("\n")) {
    const t = raw.trim();
    if (inBlock) {
      if (t.includes("*/")) inBlock = false;
      continue;
    }
    if (t.startsWith("/*")) {
      if (!t.includes("*/")) inBlock = true;
      continue;
    }
    if (t.startsWith("//") || t.startsWith("*")) continue;
    if (NOT_YET.test(raw)) hits.push(t);
  }
  return hits;
}

describe("FL not-yet tripwire (L8-WP16e)", () => {
  it("no FL file grows its not-yet lines, and no new file adds one", () => {
    const over: string[] = [];
    for (const f of flFiles()) {
      const n = notYetLines(readFileSync(f, "utf8")).length;
      const cap = CEILING[f] ?? 0;
      if (n > cap) over.push(`${f}: ${n} not-yet line(s), ceiling ${cap}`);
    }
    expect(over).toEqual([]);
  });

  it("every ceiling names a real FL file", () => {
    const files = new Set(flFiles());
    for (const f of Object.keys(CEILING)) expect(files.has(f), f).toBe(true);
  });

  it("the matcher skips comments and catches shipped strings", () => {
    const src = ['// not in this build (a comment)', "/* activating soon", "   still a comment */", ' * not bundled', 'const a = "Cleaning is not in this build";', "<span>activating soon</span>"].join("\n");
    expect(notYetLines(src)).toEqual(['const a = "Cleaning is not in this build";', "<span>activating soon</span>"]);
  });

  it("the honest required words are not matched", () => {
    for (const w of ["Payouts open after the security review", "Not available yet on this network", "Group rounds not live yet"]) expect(NOT_YET.test(w), w).toBe(false);
  });
});
