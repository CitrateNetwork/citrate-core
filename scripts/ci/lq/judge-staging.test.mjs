// @vitest-environment node
//
// created: 2026-12-15 | branch: feat/v60-lq-wp22c-stage-hardening
// author: Larry Klosowski (LQ lane, LQ-WP22c; Claude Opus 5.5)
// status: active
//
// LQ-WP22c: a judging script that a workflow stages as ONE file (written out of git objects with
// `git show "<ref>:scripts/ci/lq/<name>.mjs" > <file>`, or copied with `cp scripts/ci/lq/<name>.mjs
// <file>`) and then runs from that copy can only import what lies beside the copy, which is
// nothing. lq-compare.yml stages its judges with every module they import (LQ-WP22b,
// lq-compare-workflow.test.mjs); the other judges (lq-chain-touch.yml: chain-touch.mjs,
// lq-regression.yml: regression-suite.mjs, lq-repro.yml: repro.mjs) are staged as one file. This
// test refuses a relative import in any script staged that way, in the pull request that adds it,
// before the first run whose base holds it would stop with ERR_MODULE_NOT_FOUND.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const WF_DIR = path.join(repo, ".github", "workflows");
const LQ = "scripts/ci/lq";

/** Every scripts/ci/lq/<name>.mjs a workflow stages as a single file: [{ workflow, name }].
 *  A name that is a shell variable (lq-compare.yml's import-following stage) is not one. */
function singleFileJudges(workflows) {
  const out = [];
  const forms = [
    // git show / git cat-file -p|blob, the ref quoted, unquoted or closed before the colon.
    /\bgit\s+(?:show|cat-file\s+(?:-p|blob))\s+["']?[^\s"':]*["']?:["']?scripts\/ci\/lq\/([A-Za-z0-9._-]+\.mjs)["']?\s*>/g,
    /\bcp\s+(?:-\w+\s+)*"?scripts\/ci\/lq\/([A-Za-z0-9._-]+\.mjs)"?\s+\S/g,
  ];
  for (const [workflow, text] of workflows) {
    for (const line of text.split("\n")) {
      if (/^\s*#/.test(line)) continue;
      for (const re of forms) for (const m of line.matchAll(re)) out.push({ workflow, name: m[1] });
    }
  }
  return out;
}

/** The relative module specifiers in a script's code (comment lines left out): static imports and
 *  re-exports over any number of lines, side-effect imports, dynamic import() and require(). */
function relativeImports(text) {
  // Comment lines left out as lq-compare-workflow.test.mjs does (a line starting //, /* or *);
  // a comment after code is read, so a doubt counts as an import (fail closed).
  const code = String(text)
    .split("\n")
    // A block comment closed on its own line is dropped first, so code after it is still read.
    .map((l) => l.replace(/^\s*\/\*[^\n]*?\*\/\s*/, ""))
    .map((l) => (/^\s*(?:\/\/|\/\*|\*)/.test(l) ? "" : l))
    .join("\n");
  const out = [];
  const forms = [
    /\bfrom\s*["'`](\.{1,2}\/[^"'`]*)["'`]/g,
    /\bimport\s*["'`](\.{1,2}\/[^"'`]*)["'`]/g,
    /\bimport\s*\(\s*["'`](\.{1,2}\/[^"'`]*)["'`]/g,
    /\brequire\s*\(\s*["'`](\.{1,2}\/[^"'`]*)["'`]/g,
  ];
  for (const re of forms) for (const m of code.matchAll(re)) out.push(m[1]);
  return out;
}

const workflows = () =>
  fs
    .readdirSync(WF_DIR)
    .filter((f) => /\.ya?ml$/.test(f))
    .map((f) => [f, fs.readFileSync(path.join(WF_DIR, f), "utf8")]);

describe("a judging script staged as one file imports nothing beside it", () => {
  it("finds the judges each workflow stages as one file", () => {
    const found = singleFileJudges(workflows());
    const pairs = found.map((j) => `${j.workflow}: ${j.name}`);
    for (const must of ["lq-chain-touch.yml: chain-touch.mjs", "lq-regression.yml: regression-suite.mjs", "lq-repro.yml: repro.mjs"]) {
      expect(pairs, must).toContain(must);
    }
    // lq-compare.yml stages through its import-following function, not as one file.
    expect(found.some((j) => j.workflow === "lq-compare.yml")).toBe(false);
  });

  it("every script staged as one file has no relative import", () => {
    const names = [...new Set(singleFileJudges(workflows()).map((j) => j.name))].sort();
    expect(names.length).toBeGreaterThanOrEqual(3);
    for (const name of names) {
      const text = fs.readFileSync(path.join(repo, LQ, name), "utf8");
      expect(relativeImports(text), `${LQ}/${name} is staged as one file, so it may not import a sibling`).toEqual([]);
    }
  });

  it("the import reader sees every form a sibling import can take, and skips comments and packages", () => {
    const seen = [
      ['import { a } from "./a.mjs";', "./a.mjs"],
      ["import {\n  a,\n  b,\n} from './a.mjs';", "./a.mjs"],
      ['export * from "../lq/b.mjs";', "../lq/b.mjs"],
      ['import "./side.mjs";', "./side.mjs"],
      ['const m = await import("./dyn.mjs");', "./dyn.mjs"],
      ["const m = await import( `./tpl.mjs` );", "./tpl.mjs"],
      ['import data from "./x.json" with { type: "json" };', "./x.json"],
      ['const r = createRequire(import.meta.url); const x = require("./x.cjs");', "./x.cjs"],
      ['import{a}from"./tight.mjs";', "./tight.mjs"],
      ['/* note */ import "./after-comment.mjs";', "./after-comment.mjs"],
      ['/** note */ export { a } from "./after-doc.mjs";', "./after-doc.mjs"],
    ];
    for (const [src, spec] of seen) expect(relativeImports(src), src).toEqual([spec]);
    const none = [
      'import fs from "node:fs";',
      'import { describe } from "vitest";',
      '// import { a } from "./a.mjs";',
      '/* import { a } from "./a.mjs"; */',
      "const p = path.join(here, \"./a.mjs\");",
    ];
    for (const src of none) expect(relativeImports(src), src).toEqual([]);
  });

  it("the stage reader sees both staging forms and skips comment lines", () => {
    const wf = [
      "x.yml",
      [
        '          git show "$TIP:scripts/ci/lq/one.mjs" > "$RUNNER_TEMP/one.mjs"',
        "          cp scripts/ci/lq/two.mjs \"$RUNNER_TEMP/two.mjs\"",
        '          # git show "$TIP:scripts/ci/lq/three.mjs" > "$RUNNER_TEMP/three.mjs"',
        '          git show "$base:scripts/ci/lq/$f" > "$stage/$f"',
        "          git show $TIP:scripts/ci/lq/four.mjs > \"$RUNNER_TEMP/four.mjs\"",
        '          git show "$TIP":scripts/ci/lq/five.mjs > "$RUNNER_TEMP/five.mjs"',
        '          git cat-file -p "$TIP:scripts/ci/lq/six.mjs" > "$RUNNER_TEMP/six.mjs"',
        "          git cat-file blob '$TIP:scripts/ci/lq/seven.mjs' > \"$RUNNER_TEMP/seven.mjs\"",
      ].join("\n"),
    ];
    expect(singleFileJudges([wf]).map((j) => j.name).sort()).toEqual(["five.mjs", "four.mjs", "one.mjs", "seven.mjs", "six.mjs", "two.mjs"]);
  });

  it("a sibling import added to a staged judge is refused (this tree's chain-touch.mjs with one import line)", () => {
    const text = fs.readFileSync(path.join(repo, LQ, "chain-touch.mjs"), "utf8");
    const at = text.indexOf("\nimport ");
    expect(at).toBeGreaterThan(-1);
    const planted = `${text.slice(0, at)}\nimport { cargoFindings } from "./cargo-overrides.mjs";${text.slice(at)}`;
    expect(relativeImports(planted)).toEqual(["./cargo-overrides.mjs"]);
  });
});

// LQ-WP22c (review of #1823): in the LQ workflows a pipe ends in a reader that takes all its
// input (`grep ... >/dev/null`, not `grep -q`, `-l` or `-m`), so a step's result never depends on
// timing.
describe("an LQ workflow never pipes into a reader that stops at the first match", () => {
  // A pipe stage (split on a single `|`) that is grep with -q, -l, -m (in any flag cluster) or
  // their long names. Token reading, no backtracking pattern.
  const earlyGrep = (stage) => {
    const t = stage.trim().split(/\s+/);
    if (t[0] !== "grep") return false;
    return t.slice(1).some((w) =>
      /^--(?:quiet|silent|files-with-matches|max-count)(?:=|$)/.test(w) || (/^-[A-Za-z0-9]+$/.test(w) && /[qlm]/.test(w.slice(1).replace(/[0-9]+$/, ""))),
    );
  };
  // Quoted text is blanked to one token first (L0-WP01y, review 6361285661), so a `|` inside a
  // quoted pattern does not split a stage and a flag after it is still read. A quote left open on
  // the line stays as it is (read as before).
  const unquote = (l) => l.replace(/'[^']*'|"[^"]*"/g, "Q");
  const pipesEarly = (text) =>
    text
      .split("\n")
      .map((l, i) => [i + 1, l])
      .filter(([, l]) => !/^\s*#/.test(l) && unquote(l).split("||").some((part) => part.split("|").slice(1).some(earlyGrep)));
  // No exceptions: the agreement-guard check in lq-chain-agreement.yml reads the whole list since
  // LQ-WP22d (#1826), so it is held to this rule like every other LQ workflow line.
  it("no lq-*.yml line pipes into grep -q, -l or -m", () => {
    const hits = workflows()
      .filter(([f]) => f.startsWith("lq-"))
      .flatMap(([f, text]) => pipesEarly(text).map(([n, l]) => [f, n, l.trim()]));
    expect(hits.map(([f, n, l]) => `${f}:${n}: ${l}`)).toEqual([]);
  });
  // L0-WP01y: the same rule for every workflow, not only the LQ ones. Under `set -o pipefail` an
  // early-exit reader can end the pipe before the writer is done, the writer then fails on the closed
  // pipe and the step's condition depends on timing (lane-guard.yml's seam candidate, release.yml's
  // aarch64 check were the last two).
  it("no workflow line pipes into grep -q, -l or -m", () => {
    const hits = workflows().flatMap(([f, text]) => pipesEarly(text).map(([n, l]) => [f, n, l.trim()]));
    expect(hits.map(([f, n, l]) => `${f}:${n}: ${l}`)).toEqual([]);
  });
  it("the reader sees the early-exit spellings and passes the full-read ones", () => {
    for (const l of [
      "if git show \"$base:x\" | grep -q '^export'; then",
      "elif git diff --name-only \"$b...HEAD\" | grep -qxE 'a|b'; then",
      "x | grep -E -q y",
      "x | grep --quiet y",
      "x | grep -l y",
      "x | grep -m1 y",
      "x | grep --max-count=1 y",
      // L0-WP01y (REV-POOL 6361285661): a flag after a quoted pattern that holds `|` is still seen.
      "x | grep -E 'a|b' -q",
      "x | grep \"a|b\" -l",
    ]) expect(pipesEarly(l).length, l).toBe(1);
    for (const l of [
      "if git show \"$base:x\" | grep '^export' >/dev/null; then",
      "elif git diff --name-only \"$b...HEAD\" | grep -xE 'a|b' >/dev/null; then",
      "grep -q pattern file.txt",
      "# x | grep -q y",
    ]) expect(pipesEarly(l), l).toEqual([]);
  });
});
