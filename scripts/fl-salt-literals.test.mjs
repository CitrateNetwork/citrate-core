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
// amount literals: a decimal of 16 or more digits, an exponent of 1e15 or more, a power of ten of
// 10^19 or more, a number (typed, BigInt(...) or U256::from(...) included) times the 18-decimals
// unit (10n ** 18n, 10u128.pow(18) in any integer type or exponent suffix, U256::exp10(18), WEI,
// SALT, ONE_SALT; parentheses around either side, nested or with a cast inside, do not hide it)
// either way round, parseEther / parseUnits. The unit itself (10n ** 18n as the decimals, or a parsed number times it) is allowed: decimals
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

// A number as source writes it: digits (underscores, a fraction), a BigInt `n` or a Rust integer
// type suffix, or a wrapped literal (BigInt(100), U256::from(100), u128::from(100)).
const INT_SUFFIX = String.raw`(?:n|_?(?:u|i)(?:8|16|32|64|128|size))?`;
const NUM = String.raw`(?:[0-9][0-9_]*(?:\.[0-9]+)?${INT_SUFFIX}|(?:BigInt|U256::from|u128::from|BigNumber\.from)\(\s*["']?[0-9][0-9_]*["']?\s*\))`;
// The 18-decimals unit (the decimals do not change with the supply, so the unit alone is allowed).
// A ten of any Rust integer type (10u128, 10_u64, 10i128), a `pow` exponent with or without its
// u32 suffix, U256::exp10, and a cast of the unit inside the parentheses around it. A BigInt
// exponent in parentheses (10n ** (18n)) is a parenthesized number: see unwrapParens.
const TEN = String.raw`10(?:_?[ui](?:8|16|32|64|128|size))?`;
const POW_ARG = (exp) => String.raw`\.pow\(\s*${exp}(?:_?u32)?\s*\)`;
const EXP10 = (exp) => String.raw`U256::exp10\(\s*${exp}(?:_?usize)?\s*\)`;
const CAST = String.raw`(?:\s+as\s+[ui](?:8|16|32|64|128|size))?`;
const UNIT18_CORE = String.raw`(?:10n?\s*\*\*\s*1[5-8]n?|${TEN}${POW_ARG("1[5-8]")}|${EXP10("1[5-8]")}|\b(?:WEI|SALT|ONE_SALT|WEI_PER_SALT)\b|(?<![0-9A-Za-z_])1(?:_?000){5,6}${INT_SUFFIX}(?![0-9A-Za-z_]))`;
const UNIT18 = String.raw`(?:${UNIT18_CORE}|\(\s*${UNIT18_CORE}${CAST}\s*\))`;
const HIGH_POWER_EXP = String.raw`0*(?:19|[2-9][0-9]|[1-9][0-9]{2,})`;

// Redundant parentheses (not a call's: no name before the opening one) around the unit or around a
// number are taken off before the patterns run, as often as they are nested.
const PAREN_UNIT = new RegExp(String.raw`(?<![0-9A-Za-z_])\(\s*(${UNIT18_CORE})\s*\)`, "g");
const PAREN_NUM = new RegExp(String.raw`(?<![0-9A-Za-z_])\(\s*(${NUM})\s*\)`, "g");
function unwrapParens(line) {
  let l = line;
  for (let k = 0; k < 8; k += 1) {
    const next = l.replace(PAREN_UNIT, "$1").replace(PAREN_NUM, "$1");
    if (next === l) break;
    l = next;
  }
  return l;
}

const AMOUNT_PATTERNS = [
  // A divisor that is exactly the unit written out (10^15..10^18, `wei / 1_000_000_000_000_000_000u128`)
  // is a wei-to-SALT conversion, not an amount; any other 16+ digit decimal is, including 10^18 as a
  // value (one SALT). A number times a written-out unit is caught by the "times the unit" rules.
  ["a decimal of 16+ digits", {
    test: (l) =>
      [...l.matchAll(new RegExp(String.raw`(?<![0-9A-Za-z_])([0-9][0-9_]{15,})${INT_SUFFIX}(?![0-9A-Za-z_])`, "g"))].some(
        (m) => !(/^10{15,18}$/.test(m[1].replace(/_/g, "")) && /\/\s*$/.test(l.slice(0, m.index))),
      ),
  }],
  ["an exponent of 1e15 or more", /(?<![0-9A-Za-z_.])[0-9]+(\.[0-9]+)?[eE]\+?0*(1[5-9]|[2-9][0-9]|[1-9][0-9]{2,})(?![0-9])/],
  ["a power of ten of 10^19 or more", new RegExp(String.raw`(?<![0-9A-Za-z_])10n?\s*\*\*\s*(?:${HIGH_POWER_EXP}n?(?![0-9])|\(\s*${HIGH_POWER_EXP}n?\s*\))|(?<![0-9A-Za-z_])${TEN}${POW_ARG(HIGH_POWER_EXP)}|\b${EXP10(HIGH_POWER_EXP)}`)],
  ["a number times the 18-decimals unit", new RegExp(String.raw`(?<![0-9A-Za-z_.])${NUM}\s*\*\s*${UNIT18}`)],
  ["the 18-decimals unit times a number", new RegExp(String.raw`${UNIT18}\s*\*\s*${NUM}`)],
  ["parseEther / parseUnits", /\bparse(Ether|Units)\s*\(/],
];

/**
 * Code only: comments blanked (line numbers kept) by a small lexer that knows string literals, so
 * a `//` or `/*` inside a string ("https://...", "src/**") never hides the rest of the line; strings
 * themselves are kept and scanned (a quoted amount is an amount). Rust block comments nest. A Rust
 * file's trailing `#[cfg(test)] mod` is cut off.
 *
 * Known limits (a line scanner): a named constant times the unit (`UNITS * 10n ** 18n` with
 * `const UNITS = 100n` elsewhere) and code inside a template literal's `${...}` are not seen.
 */
export function codeOf(file, text) {
  let t = text;
  const rust = file.endsWith(".rs");
  if (rust) {
    const m = t.search(/^#\[cfg\(test\)\]\s*\n\s*(pub(\([a-z]+\))?\s+)?mod\s/m);
    if (m >= 0) t = t.slice(0, m);
  }
  const blank = (x) => x.replace(/[^\n]/g, " ");
  let out = "";
  let i = 0;
  while (i < t.length) {
    const c = t[i];
    const d = t[i + 1];
    if (c === "/" && d === "/") {
      const j = t.indexOf("\n", i);
      const e = j < 0 ? t.length : j;
      out += blank(t.slice(i, e));
      i = e;
    } else if (c === "/" && d === "*") {
      let depth = 0;
      let j = i;
      while (j < t.length) {
        if (t[j] === "/" && t[j + 1] === "*") {
          depth += 1;
          j += 2;
        } else if (t[j] === "*" && t[j + 1] === "/") {
          depth = rust ? depth - 1 : 0;
          j += 2;
          if (depth === 0) break;
        } else j += 1;
      }
      out += blank(t.slice(i, j));
      i = j;
    } else if (c === '"' || (!rust && (c === "'" || c === "`")) || (rust && c === "'" && /^'(\\.|[^\\'\n])'/.test(t.slice(i, i + 4)))) {
      let j = i + 1;
      while (j < t.length && t[j] !== c) j += t[j] === "\\" ? 2 : 1;
      out += t.slice(i, j + 1);
      i = j + 1;
    } else {
      out += c;
      i += 1;
    }
  }
  return out;
}

/** Every SALT amount literal in one file's code: [line number, what, line]. */
export function amountLiterals(file, text) {
  const out = [];
  codeOf(file, text)
    .split("\n")
    .forEach((line, i) => {
      // Hex is never an amount here (hashes, addresses, selectors, \u{..} escapes).
      const l = unwrapParens(line.replace(/0x[0-9a-fA-F_]+/g, "0x").replace(/\\u\{[0-9a-fA-F]+\}/g, "").replace(/"[0-9a-f]{64}"/g, '""'));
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
      ["a.ts", "const bond = 100n * (10n ** 18n);"],
      ["a.ts", "const bond = (10n ** 18n) * 100n;"],
      ["a.ts", "const bond = 10n ** 18n * 100n;"],
      ["a.rs", "let fee = 3 * 10u128.pow(18);"],
      ["a.ts", "const fee = 2.5 * WEI;"],
      ["a.ts", 'const v = parseEther("1");'],
      ["a.ts", 'const v = parseUnits("1", 18);'],
      // TOK-REV-10's bypasses on 1c999f3e, each now caught.
      ["a.ts", "const reward = 1e20;"],
      ["a.ts", "const reward = 1e100;"],
      ["a.ts", "const reward = 1e0100;"],
      ["a.ts", "const b = 6e+20;"],
      ["a.ts", "const bond = 10n ** 20n;"],
      ["a.ts", "const bond = 10n ** 100n;"],
      ["a.ts", "const bond = 10n ** (100n);"],
      ["a.rs", "let bond = 10u128.pow(100);"],
      ["a.rs", "let fee = 600u128 * 10u128.pow(18);"],
      ["a.rs", "let fee = 600_u128 * 10_u128.pow(18);"],
      ["a.ts", "const bond = BigInt(100) * 10n ** 18n;"],
      ["a.rs", "let b = U256::from(5) * 10u128.pow(18);"],
      ["a.ts", 'const url = "http://x"; const b = 600000000000000000000n;'],
      ["a.ts", 'const glob = "src/**"; const b = 5e18;'],
      ["a.rs", "let fee = 600 * 1_000_000_000_000_000_000u128;"],
      ["a.rs", "let fee = 1_000_000_000_000_000_000 * 3;"],
      ["a.rs", "const BOND: u128 = 2_000_000_000_000_000_000;"],
      ["a.rs", 'let u = "https://x"; let b: u128 = 1_000_000_000_000_000_000u128;'],
    ];
    for (const [f, src] of seeded) expect(amountLiterals(f, src).length, src).toBeGreaterThan(0);
    const allowed = [
      ["a.ts", "const WEI = 10n ** 18n;"],
      ["a.ts", "const WEI = (10n ** 18n);"],
      ["a.ts", "const small = 10n ** (100n % 10n);"],
      ["a.ts", "const small = 1e014;"],
      ["a.ts", 'return BigInt(m[1]) * 10n ** 18n + BigInt((m[2] ?? "").padEnd(18, "0") || "0");'],
      ["a.rs", "const SALT_DECIMALS: usize = 18;"],
      ["a.ts", 'const h = "0x' + "1".repeat(64) + '";'],
      ["a.ts", "// 600000000000000000000 wei in a comment"],
      ["a.ts", "/** 10500000000000000000n wei,\n *  600000000000000000000 in a doc block */\nconst x = 1;"],
      ["a.rs", "fn f() {}\n#[cfg(test)]\nmod tests {\n    const X: u128 = 1_500_000_000_000_000_000;\n}\n"],
      ["a.rs", "/* outer /* nested 600000000000000000000 */ still comment 5e18 */ let ok = 1;"],
      ["a.rs", "let c = '/'; let d = 10u128.pow(18);"],
      ["a.ts", "const t = `${x} wei`; const decimals = 10n ** 18n;"],
      ["a.rs", "let salt_whole = pending_wei / 1_000_000_000_000_000_000u128;"],
      ["a.rs", "let accent = '\\u{0e31}'; let range = '\\u{0e34}'..='\\u{0e3a}';"],
    ];
    for (const [f, src] of allowed) expect(amountLiterals(f, src), src).toEqual([]);
  });

  // More spellings of a number times the unit, one case per shape; each line must be reported.
  const MORE_SHAPES = [
    ["double parentheses around the unit", [
      ["a.ts", "const b = 100n * ((10n ** 18n));"],
      ["a.ts", "const b = ((10n ** 18n)) * 100n;"],
      ["a.rs", "let b = 40 * ((10u128.pow(18)));"],
    ]],
    ["a parenthesized number", [
      ["a.ts", "const b = (100n) * 10n ** 18n;"],
      ["a.ts", "const b = 10n ** 18n * (100n);"],
      ["a.ts", "const b = ((100n)) * (10n ** 18n);"],
    ]],
    ["a parenthesized exponent of the unit", [
      ["a.ts", "const b = 100n * 10n ** (18n);"],
      ["a.ts", "const b = 10n ** ( 18n ) * 7n;"],
    ]],
    ["a typed exponent", [
      ["a.rs", "let b = 100 * 10u128.pow(18u32);"],
      ["a.rs", "let b = 100 * 10u128.pow(18_u32);"],
      ["a.rs", "let b = 10u128.pow(100u32);"],
    ]],
    ["the unit in another integer type", [
      ["a.rs", "let b = 3 * 10u64.pow(18);"],
      ["a.rs", "let b = 3 * 10_u64.pow(18);"],
      ["a.rs", "let b = 10i128.pow(18) * 3;"],
      ["a.rs", "let b = 10u64.pow(19);"],
    ]],
    ["U256::exp10", [
      ["a.rs", "let b = U256::from(3) * U256::exp10(18);"],
      ["a.rs", "let b = U256::exp10(18) * 3;"],
      ["a.rs", "let b = U256::exp10(20);"],
    ]],
    ["a cast inside the parentheses", [
      ["a.rs", "let b = 3 * (10u128.pow(18) as u128);"],
      ["a.rs", "let b = (10u64.pow(18) as u128) * 3;"],
    ]],
  ];
  it.each(MORE_SHAPES)("reports %s", (_name, lines) => {
    for (const [f, src] of lines) expect(amountLiterals(f, src).length, src).toBeGreaterThan(0);
  });

  it("the unit alone in those spellings is not reported", () => {
    const allowed = [
      ["a.ts", "const WEI = ((10n ** 18n));"],
      ["a.ts", "const WEI = 10n ** (18n);"],
      ["a.rs", "const WEI: u128 = 10u128.pow(18u32);"],
      ["a.rs", "const WEI: u64 = 10u64.pow(18);"],
      ["a.rs", "let wei = U256::exp10(18);"],
      ["a.rs", "let wei = (10u64.pow(18) as u128);"],
      ["a.rs", "let salt = U256::from(n) * U256::exp10(18);"],
      ["a.ts", "const n = f(3) * x;"],
      ["a.ts", "if (x) { y = (3); }"],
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
