// @vitest-environment node
//
// lq-compare.yml (`lq / ratchet`) judges a pull request with the merge base's copies of
// scripts/ci/lq/static-ratchets.mjs and scripts/ci/lq/ratchet.mjs: it writes them out of git
// objects into $RUNNER_TEMP and runs them from there. A script staged that way can only import
// what was staged beside it. On 2026-12-14 static-ratchets.mjs gained
// `import ... from "./cargo-overrides.mjs"` (#1059); the workflow staged the one file, and from
// the next pull request on the static step stopped with ERR_MODULE_NOT_FOUND. #1059's own run
// could not show it: there the merge base still held the old script, with no such import.
//
// These cases run the workflow's own staging lines (read from the file, run by bash as on the
// runner) against a scratch git repository that holds this tree's scripts/ci/lq, and then start
// each staged script with node, as the later steps do.
import { describe, expect, it } from "vitest";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "lq-compare.yml"), "utf8");
const LQ = "scripts/ci/lq";

/** The step's lines that stage the judging scripts: after LQ_HEAD_SHA is set, before the base's ratchet.json is read. */
function stagingLines() {
  const lines = wf.split("\n");
  const from = lines.findIndex((l) => l.includes('echo "LQ_HEAD_SHA='));
  const to = lines.findIndex((l) => l.includes('git cat-file -e "$base:.agentile/coverage/ratchet.json"'));
  if (from < 0 || to < 0 || to <= from) throw new Error("lq-compare.yml: the staging lines were not found");
  return lines.slice(from + 1, to).join("\n");
}

const git = (cwd, ...args) =>
  execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8" });

/** A scratch repository whose one commit holds `files` (path -> text); returns { dir, base, tmp, env }. */
function scratch(files) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "lq-compare-stage-"));
  git(dir, "init", "-q", ".");
  for (const [p, text] of Object.entries(files)) {
    fs.mkdirSync(path.join(dir, path.dirname(p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), text);
  }
  git(dir, "add", "-A", ".");
  git(dir, "commit", "-q", "-m", "base");
  const base = git(dir, "rev-parse", "HEAD").trim();
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "lq-compare-runner-"));
  return { dir, base, tmp, env: path.join(tmp, "github-env") };
}

/** Run the workflow's staging lines in `s`; returns the variables they wrote to $GITHUB_ENV. */
function stage(s) {
  fs.writeFileSync(s.env, "");
  const r = spawnSync("bash", ["-c", `set -euo pipefail\nbase=${s.base}\n${stagingLines()}`], {
    cwd: s.dir,
    encoding: "utf8",
    env: { ...process.env, RUNNER_TEMP: s.tmp, GITHUB_ENV: s.env },
  });
  expect(r.status, r.stderr).toBe(0);
  return Object.fromEntries(fs.readFileSync(s.env, "utf8").trim().split("\n").map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]));
}

/** This tree's scripts/ci/lq modules (tests left out), as the scratch repository's files. */
function thisTree() {
  const out = {};
  for (const f of fs.readdirSync(path.join(repo, LQ))) {
    if (f.endsWith(".mjs") && !f.endsWith(".test.mjs")) out[`${LQ}/${f}`] = fs.readFileSync(path.join(repo, LQ, f), "utf8");
  }
  return out;
}

const clean = (s) => { fs.rmSync(s.dir, { recursive: true, force: true }); fs.rmSync(s.tmp, { recursive: true, force: true }); };

describe("lq-compare.yml stages the merge base's judging scripts with what they import", () => {
  it("the staged static-ratchets.mjs and ratchet.mjs of this tree start (no module is missing)", () => {
    const s = scratch(thisTree());
    try {
      const env = stage(s);
      for (const key of ["LQ_STATIC", "LQ_SCRIPT"]) {
        expect(env[key], key).toMatch(/^\//); // the staged copy, not the head's file
        expect(path.resolve(env[key]).startsWith(path.resolve(s.tmp) + path.sep), env[key]).toBe(true);
        // No arguments: each script prints its usage and exits. A missing import fails before that.
        const r = spawnSync("node", [env[key]], { cwd: s.dir, encoding: "utf8" });
        expect(r.stderr, `${key} ${env[key]}`).not.toContain("ERR_MODULE_NOT_FOUND");
        expect(r.stderr + r.stdout, key).toMatch(/usage/i);
      }
    } finally {
      clean(s);
    }
  });

  it("follows imports of imports, and stages nothing the scripts do not import", () => {
    const s = scratch({
      [`${LQ}/static-ratchets.mjs`]: 'import { a } from "./a.mjs";\nexport { b } from "./b.mjs";\nconsole.log("usage", a);\n',
      [`${LQ}/a.mjs`]: 'import { c } from "./c.mjs";\nexport const a = c;\n',
      [`${LQ}/b.mjs`]: "export const b = 2;\n",
      [`${LQ}/c.mjs`]: 'import "./a.mjs";\nexport const c = 3;\n', // a cycle ends
      [`${LQ}/ratchet.mjs`]: 'export function compare() {}\nconsole.log("usage");\n',
      [`${LQ}/unused.mjs`]: "export const u = 1;\n",
    });
    try {
      const env = stage(s);
      const dir = path.dirname(env.LQ_STATIC);
      expect(fs.readdirSync(dir).filter((f) => f.endsWith(".mjs")).sort()).toEqual(["a.mjs", "b.mjs", "c.mjs", "ratchet.mjs", "static-ratchets.mjs"]);
      const r = spawnSync("node", [env.LQ_STATIC], { cwd: s.dir, encoding: "utf8" });
      expect(r.status, r.stderr).toBe(0);
      expect(r.stdout).toContain("usage 3");
    } finally {
      clean(s);
    }
  });

  // The staging folder holds only what this step writes from the merge base: anything already
  // in it before the step (left by an earlier step) is gone, and every staged file is the base's.
  it("empties the staging folder first: a file already there is replaced by the merge base's copy or removed", () => {
    const s = scratch({
      [`${LQ}/static-ratchets.mjs`]: 'import { a } from "./a.mjs";\nconsole.log("usage", a);\n',
      [`${LQ}/a.mjs`]: 'export const a = "from the base";\n',
      [`${LQ}/ratchet.mjs`]: 'export function compare() {}\nconsole.log("usage");\n',
    });
    try {
      const pre = path.join(s.tmp, "lq-base");
      fs.mkdirSync(pre, { recursive: true });
      fs.writeFileSync(path.join(pre, "a.mjs"), 'export const a = "already there";\n');
      fs.writeFileSync(path.join(pre, "extra.mjs"), "export const x = 1;\n");
      const env = stage(s);
      expect(path.dirname(env.LQ_STATIC)).toBe(pre);
      expect(fs.readdirSync(pre).sort()).toEqual(["a.mjs", "ratchet.mjs", "static-ratchets.mjs"]);
      expect(fs.readFileSync(path.join(pre, "a.mjs"), "utf8")).toBe(git(s.dir, "show", `${s.base}:${LQ}/a.mjs`));
      const r = spawnSync("node", [env.LQ_STATIC], { cwd: s.dir, encoding: "utf8" });
      expect(r.status, r.stderr).toBe(0);
      expect(r.stdout).toContain("usage from the base");
    } finally {
      clean(s);
    }
  });

  it("stops with a message when a staged script imports a module the merge base does not hold", () => {
    const s = scratch({
      [`${LQ}/static-ratchets.mjs`]: 'import { a } from "./gone.mjs";\n',
      [`${LQ}/ratchet.mjs`]: "export function compare() {}\n",
    });
    try {
      fs.writeFileSync(s.env, "");
      const r = spawnSync("bash", ["-c", `set -euo pipefail\nbase=${s.base}\n${stagingLines()}`], {
        cwd: s.dir, encoding: "utf8", env: { ...process.env, RUNNER_TEMP: s.tmp, GITHUB_ENV: s.env },
      });
      expect(r.status).not.toBe(0);
      expect(r.stderr + r.stdout).toContain("gone.mjs");
    } finally {
      clean(s);
    }
  });

  // The staging follows `from "./name.mjs"` and `import "./name.mjs"` lines. An import it cannot
  // follow (another folder, a computed or dynamic specifier, single quotes) would be missing on the
  // runner, so the judging scripts and everything they import may only use the followed form.
  it("every relative import in the judging scripts' closure has the form the staging follows", () => {
    const followed = /(?:\bfrom|^import)\s+"\.\/([A-Za-z0-9._-]+\.mjs)";?\s*$/;
    const relativeImport = /(?:\bfrom|^import)\s+["'`]\.\.?\//;
    const seen = new Set();
    const todo = ["static-ratchets.mjs", "ratchet.mjs"];
    while (todo.length) {
      const f = todo.pop();
      if (seen.has(f)) continue;
      seen.add(f);
      const text = fs.readFileSync(path.join(repo, LQ, f), "utf8");
      for (const line of text.split("\n")) {
        const t = line.trim();
        if (t.startsWith("//") || t.startsWith("*") || t.startsWith("/*")) continue;
        // An import statement's own line, or the closing line of one written over several lines.
        const statement = t.startsWith("import ") || t.startsWith("import{") || t.startsWith("export ") || t.startsWith("}");
        if (statement && relativeImport.test(t)) {
          const m = followed.exec(t);
          expect(m, `${LQ}/${f}: ${t}`).not.toBeNull();
          todo.push(m[1]);
        }
        // A dynamic import of a sibling file is not followed at all.
        expect(["import(\"./", "import('./", "import(`./", "import(\"../", "import('../"].some((x) => t.includes(x)), `${LQ}/${f}: ${t}`).toBe(false);
      }
    }
    expect([...seen].sort()).toContain("cargo-overrides.mjs");
  });
});
