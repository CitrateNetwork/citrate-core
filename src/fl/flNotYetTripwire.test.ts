// L8-WP16e: the FL "not yet" tripwire (planset v060 L8-WP16 acceptance, E12 / F-17). Shipped FL
// copy may not grow or silently re-add its "not in this build / not bundled / activating soon / not deployed yet / in
// a later build" lines: each file has an exact recorded count, a file not listed has none, and the
// recorded total only goes down as L8-WP16 makes each spot live. Comments are not shipped copy and are not
// counted. The money surfaces' required dark words (PAYOUTS_DARK, OPEN_WAITS_FOR_GSEC,
// JOIN_WAITS_FOR_GSEC) and "Not available yet on this network" (a contract not in the book) are
// not matched by these patterns: they are the honest words, not an unfinished feature.
// When a PR removes one, lower that file's recorded count here (or drop the row at 0).
import { describe, expect, it } from "vitest";
import { readdirSync, readFileSync, statSync } from "node:fs";
// POSIX joins, so the recorded paths match on every OS (Windows join() would use backslashes).
import { posix } from "node:path";
const { join } = posix;

const NOT_YET = /not in this build|not bundled|activating soon|not deployed yet|in a later build/i;

/** Shipped occurrences per file on current main (non-comment lines). Decreases require updating this record. */
export const EXPECTED_COUNT: Record<string, number> = {
  "src/agent/flPayoutTools.ts": 1,
  "src/agent/flPrompt.ts": 1,
  "src/fl/AlfRoundsCard.tsx": 1,
  "src/fl/FlBand.tsx": 1,
  "src/fl/FlRoundsPanel.tsx": 1,
  "src/fl/RoundsNotLive.tsx": 1,
  "src/fl/RoundsRoute.tsx": 1,
  "src/fl/flSnapshot.ts": 1,
  "src/fl/myWork.ts": 1,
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
    if (!inBlock && /^\*(?!\/)/.test(t)) continue;
    let code = "";
    let quote = "";
    for (let i = 0; i < raw.length; i++) {
      const c = raw[i];
      if (inBlock) {
        if (c === "*" && raw[i + 1] === "/") { inBlock = false; i++; }
      } else if (quote) {
        code += c;
        if (c === "\\") code += raw[++i] ?? "";
        else if (c === quote) quote = "";
      } else if (c === "/" && raw[i + 1] === "*") { inBlock = true; i++; }
      else if (c === "/" && raw[i + 1] === "/") break;
      else {
        code += c;
        if (c === '"' || c === "'" || c === "`") quote = c;
      }
    }
    if (NOT_YET.test(code)) hits.push(t);
  }
  return hits;
}

export const countMismatch = (actual: number, expected: number): boolean => actual !== expected;

describe("FL not-yet tripwire (L8-WP16e)", () => {
  it("every FL file matches its recorded not-yet count", () => {
    const over: string[] = [];
    for (const f of flFiles()) {
      const n = notYetLines(readFileSync(f, "utf8")).length;
      const expected = EXPECTED_COUNT[f] ?? 0;
      if (countMismatch(n, expected)) over.push(`${f}: ${n} not-yet line(s), recorded ${expected}`);
    }
    expect(over).toEqual([]);
  });

  it("every recorded count names a real FL file", () => {
    const files = new Set(flFiles());
    for (const f of Object.keys(EXPECTED_COUNT)) expect(files.has(f), f).toBe(true);
  });

  it("the matcher skips comments and catches shipped strings", () => {
    const src = ['// not in this build (a comment)', "/* activating soon", "   still a comment */", ' * not bundled', 'const a = "Cleaning is not in this build";', "<span>activating soon</span>", '/* note */ const label = "not in this build";', '/* note', '*/ const tail = "not bundled";'].join("\n");
    expect(notYetLines(src)).toEqual(['const a = "Cleaning is not in this build";', "<span>activating soon</span>", '/* note */ const label = "not in this build";', '*/ const tail = "not bundled";']);
  });

  it("closes block comments before reading line comments and keeps quoted slashes", () => {
    const src = ['/* note', '// note */', 'const next = "not in this build";', 'const safe = 1; // not bundled', 'const url = "https://example.org/not bundled";'].join("\n");
    expect(notYetLines(src)).toEqual(['const next = "not in this build";', 'const url = "https://example.org/not bundled";']);
  });

  it("a removed phrase requires lowering the recorded count before another can be added", () => {
    expect(countMismatch(0, 1)).toBe(true);
    expect(countMismatch(1, 1)).toBe(false);
    expect(countMismatch(2, 1)).toBe(true);
  });

  it("the honest required words are not matched", () => {
    for (const w of ["Payouts open after the security review", "Not available yet on this network", "Group rounds not live yet"]) expect(NOT_YET.test(w), w).toBe(false);
  });
});
