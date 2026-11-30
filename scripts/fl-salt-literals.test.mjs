// @vitest-environment node
//
// TOK1B X12 prep + SALT SUPPLY SCALE (owner 2026-11-30): the TOK1B genesis is 1B SALT, so every SALT
// amount is 1/1000 of what it was on r1007. Core's federated-learning code must therefore hold NO
// SALT amount of its own: every budget, price, bond, reward or payout it shows or sends is read
// (the chain: WorkMarket, FederatedRoundLedger, the coordinator's signed reports) or entered by the
// member, and the one place the scale lives is the chain's generated constants (X1,
// citrate-chain economics/salt-economics.toml). A literal here would silently stay 1000x too large
// after the reroll.
//
// This tripwire scans the FL production sources (tests, fixtures and comments excluded) for SALT
// amount literals: a decimal of 16 or more digits, a 1e15..1e18 exponent, a number multiplied by
// the 18-decimals unit (10n ** 18n, 10u128.pow(18), WEI, SALT, ONE_SALT), parseEther / parseUnits.
// The unit itself (10n ** 18n as the decimals, or a parsed number times it) is allowed: decimals
// do not change with the supply. A negative control proves each pattern fires.
import { describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");

// The FL production sources: Rust FL modules, lane L8, the kit FL modules, the webview FL tree and
// the Train surface.
const FL_GLOBS = [
  "src-tauri/src/fl_*.rs",
  "src-tauri/src/training.rs",
  "src-tauri/src/lanes/l8/**",
  "kit/src/fl*",
  "src/fl/**",
  "src/surfaces/Train*",
];
const NOT_PRODUCTION = /(_tests?\.rs|\.test\.tsx?|\.test\.mjs|\.md|\.json|\.snap)$|\/fixtures\/|__fixtures__|\/test\//;

const AMOUNT_PATTERNS = [
  ["a decimal of 16+ digits", /(?<![0-9A-Za-z_])[0-9][0-9_]{15,}n?(?![0-9A-Za-z_])/],
  ["a 1e15..1e18 exponent", /(?<![0-9A-Za-z_.])[0-9]+(\.[0-9]+)?e1[5-8](?![0-9])/],
  ["a number times the 18-decimals unit", /(?<![0-9A-Za-z_])[0-9][0-9_]*(\.[0-9]+)?n?\s*\*\s*(10n?\s*\*\*\s*1[5-8]n?|10u128\.pow\(1[5-8]\)|(WEI|SALT|ONE_SALT|WEI_PER_SALT)\b)/],
  ["the 18-decimals unit times a number", /(10n?\s*\*\*\s*1[5-8]n?|10u128\.pow\(1[5-8]\)|\b(WEI|ONE_SALT|WEI_PER_SALT))\s*\*\s*[0-9]/],
  ["parseEther / parseUnits", /\bparse(Ether|Units)\s*\(/],
];

/** Code only: comments dropped, and a Rust file's trailing `#[cfg(test)] mod` cut off. */
export function codeOf(file, text) {
  let t = text;
  if (file.endsWith(".rs")) {
    const m = t.search(/^#\[cfg\(test\)\]\s*\n\s*(pub(\([a-z]+\))?\s+)?mod\s/m);
    if (m >= 0) t = t.slice(0, m);
  }
  // Block comments become blanks (line numbers kept), then line comments go.
  return t
    .replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, " "))
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");
}

/** Every SALT amount literal in one file's code: [line number, what, line]. */
export function amountLiterals(file, text) {
  const out = [];
  codeOf(file, text)
    .split("\n")
    .forEach((line, i) => {
      // Hex is never an amount here (hashes, addresses, selectors).
      const l = line.replace(/0x[0-9a-fA-F_]+/g, "0x").replace(/"[0-9a-f]{64}"/g, '""');
      for (const [what, re] of AMOUNT_PATTERNS) if (re.test(l)) out.push([i + 1, what, line.trim()]);
    });
  return out;
}

function flFiles() {
  const listed = execFileSync("git", ["-C", repo, "ls-files", "--", ...FL_GLOBS], { encoding: "utf8" });
  return listed.split("\n").filter((f) => f && !NOT_PRODUCTION.test(f));
}

describe("SALT amount literals in core FL code (TOK1B X12, SALT SUPPLY SCALE)", () => {
  it("negative control: every pattern fires on a seeded amount, and the unit alone does not", () => {
    const seeded = [
      ["a.ts", 'const budget = "600000000000000000000";'],
      ["a.ts", "const price = 1500000000000000000n;"],
      ["a.rs", "const BOND: u128 = 1_000_000_000_000_000_000;"],
      ["a.ts", "const reward = 5e18;"],
      ["a.ts", "const bond = 100n * 10n ** 18n;"],
      ["a.ts", "const bond = 10n ** 18n * 100n;"],
      ["a.rs", "let fee = 3 * 10u128.pow(18);"],
      ["a.ts", "const fee = 2.5 * WEI;"],
      ["a.ts", 'const v = parseEther("1");'],
      ["a.ts", 'const v = parseUnits("1", 18);'],
    ];
    for (const [f, src] of seeded) expect(amountLiterals(f, src).length, src).toBeGreaterThan(0);
    const allowed = [
      ["a.ts", "const WEI = 10n ** 18n;"],
      ["a.ts", 'return BigInt(m[1]) * 10n ** 18n + BigInt((m[2] ?? "").padEnd(18, "0") || "0");'],
      ["a.rs", "const SALT_DECIMALS: usize = 18;"],
      ["a.ts", 'const h = "0x' + "1".repeat(64) + '";'],
      ["a.ts", "// 600000000000000000000 wei in a comment"],
      ["a.ts", "/** 10500000000000000000n wei,\n *  600000000000000000000 in a doc block */\nconst x = 1;"],
      ["a.rs", "fn f() {}\n#[cfg(test)]\nmod tests {\n    const X: u128 = 1_500_000_000_000_000_000;\n}\n"],
    ];
    for (const [f, src] of allowed) expect(amountLiterals(f, src), src).toEqual([]);
  });

  it("covers the FL sources (the globs still match the tree)", () => {
    const files = flFiles();
    expect(files.length).toBeGreaterThan(40);
    for (const must of ["src/fl/format.ts", "src/fl/market.ts", "src-tauri/src/fl_envelope.rs", "src-tauri/src/training.rs"]) {
      expect(files, must).toContain(must);
    }
    expect(files.some((f) => f.startsWith("src-tauri/src/lanes/l8/"))).toBe(true);
  });

  it("core FL production code holds no SALT amount: every amount is read or entered", () => {
    const hits = flFiles().flatMap((f) =>
      amountLiterals(f, fs.readFileSync(path.join(repo, f), "utf8")).map(([n, what, line]) => `${f}:${n}: ${what}: ${line}`),
    );
    expect(hits).toEqual([]);
  });
});
