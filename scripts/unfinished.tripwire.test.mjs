// @vitest-environment node
//
// L0-WP16 (AR-E12, F-17): every user-visible "not available yet" style string in shipped copy is a
// registered E12 item in .agentile/v60/unfinished.json, every row still points at a real string, a
// network-gated row names the honest-state test that keeps it honest, and the count of open
// unfinished rows never rises above the registry's max_open (lowered as items close, never raised).
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { PATTERN, checkAgainstBase, checkRegistry, releaseBlockers } from "./unfinished-registry.mjs";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const registry = () => JSON.parse(fs.readFileSync(path.join(repo, ".agentile/v60/unfinished.json"), "utf8"));

function tree(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "unfinished-"));
  for (const [f, body] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(root, f)), { recursive: true });
    fs.writeFileSync(path.join(root, f), body);
  }
  return root;
}
const row = (over) => ({ id: "U1", file: "src/a.tsx", match: ["not available yet"], category: "unfinished", lane: "L3", card: "AR-L3-WP18", status: "open", ...over });

describe("L0-WP16 unfinished registry (this repo)", () => {
  it("every_unfinished_string_is_registered, registry_rows_point_at_real_strings, network_gated_rows_name_their_gate_test, open_unfinished_count_never_rises", () => {
    expect(checkRegistry(registry(), repo)).toEqual([]);
  });

  it("the pattern is the spec's", () => {
    for (const s of ["Not available yet", "coming soon", "isn't available yet", "Group rounds not live yet"]) expect(PATTERN.test(s)).toBe(true);
    expect(PATTERN.test("available now")).toBe(false);
  });
});

describe("L0-WP16 unfinished registry (fixtures)", () => {
  it("a new unregistered string fails, naming the file and line", () => {
    const root = tree({ "src/a.tsx": `export const A = () => <p>Inbox: coming soon</p>;\n` });
    expect(checkRegistry({ version: 1, max_open: 0, rows: [] }, root)).toEqual([expect.stringMatching(/src\/a\.tsx:1 .*not in \.agentile\/v60\/unfinished\.json/)]);
  });

  it("a comment or a test file is not copy", () => {
    const root = tree({ "src/a.tsx": "// coming soon in a comment\nexport const a = 1;\n", "src/a.test.tsx": `it("x", () => expect("coming soon").toBe(""));\n` });
    expect(checkRegistry({ version: 1, max_open: 0, rows: [] }, root)).toEqual([]);
  });

  it("a row whose string is gone fails (so a fixed item takes its row with it)", () => {
    const root = tree({ "src/a.tsx": "export const a = 'ready';\n" });
    expect(checkRegistry({ version: 1, max_open: 1, rows: [row()] }, root).join("\n")).toMatch(/U1: no shipped string in src\/a\.tsx contains "not available yet"/);
  });

  it("a network-gated row without an existing honest-state test that holds its string fails", () => {
    const root = tree({ "src/a.tsx": "export const a = 'Group rounds not live yet';\n", "src/a.test.tsx": "expect(text).toContain('something else');\n" });
    const gated = row({ match: ["not live yet"], category: "network-gated", gate: "WorkMarket" });
    expect(checkRegistry({ version: 1, max_open: 0, rows: [gated] }, root).join("\n")).toMatch(/U1: network-gated row needs gate .*gate_test/);
    expect(checkRegistry({ version: 1, max_open: 0, rows: [{ ...gated, gate_test: "src/missing.test.tsx" }] }, root).join("\n")).toMatch(/gate_test src\/missing\.test\.tsx does not exist/);
    expect(checkRegistry({ version: 1, max_open: 0, rows: [{ ...gated, gate_test: "src/a.test.tsx" }] }, root).join("\n")).toMatch(/gate_test src\/a\.test\.tsx does not contain/);
    fs.writeFileSync(path.join(root, "src/a.test.tsx"), "expect(text).toContain('Group rounds not live yet');\n");
    expect(checkRegistry({ version: 1, max_open: 0, rows: [{ ...gated, gate_test: "src/a.test.tsx" }] }, root)).toEqual([]);
  });

  it("more open unfinished rows than max_open fails; a bad lane, card, category or status fails", () => {
    const root = tree({ "src/a.tsx": "export const a = 'not available yet';\n" });
    expect(checkRegistry({ version: 1, max_open: 0, rows: [row()] }, root).join("\n")).toMatch(/1 open unfinished rows, above max_open 0/);
    const bad = checkRegistry({ version: 1, max_open: 1, rows: [row({ lane: "L12", card: "x", category: "later", status: "maybe" })] }, root).join("\n");
    for (const m of [/lane/, /card/, /category/, /status/]) expect(bad).toMatch(m);
  });

  it("a closed row whose string still ships fails; a closed row whose string is gone passes and covers nothing (#1190 review)", () => {
    const root = tree({ "src/a.tsx": "export const a = 'not available yet';\n" });
    expect(checkRegistry({ version: 1, max_open: 0, rows: [row({ status: "closed" })] }, root).join("\n")).toMatch(/U1: closed, but its string still ships in src\/a\.tsx/);
    const gone = tree({ "src/a.tsx": "export const a = 'ready';\n" });
    expect(checkRegistry({ version: 1, max_open: 0, rows: [row({ status: "closed" })] }, gone)).toEqual([]);
  });

  it("a match text must itself match the pattern, so a row covers its own string and not the whole file", () => {
    const root = tree({ "src/a.tsx": "export const a = 'not available yet';\n" });
    expect(checkRegistry({ version: 1, max_open: 1, rows: [row({ match: ["yet"] })] }, root).join("\n")).toMatch(/U1: match text "yet" does not match the unfinished pattern/);
  });

  it("against the base: max_open and the open unfinished count never rise, and an open unfinished row is not re-categorised (#1190 review)", () => {
    const base = { version: 1, max_open: 1, rows: [row()] };
    expect(checkAgainstBase(base, base)).toEqual([]);
    const grown = { version: 1, max_open: 2, rows: [row(), row({ id: "U2", file: "src/b.tsx" })] };
    const errs = checkAgainstBase(base, grown).join("\n");
    expect(errs).toMatch(/max_open rose 1 -> 2/);
    expect(errs).toMatch(/open unfinished rows rose 1 -> 2/);
    expect(checkAgainstBase(base, { version: 1, max_open: 1, rows: [row({ category: "framework" })] }).join("\n")).toMatch(/U1: was open unfinished at the base, now framework/);
    // Closing is judged on the tree (checkRegistry: a closed row's string must be gone), not here.
    expect(checkAgainstBase(base, { version: 1, max_open: 0, rows: [row({ status: "closed" })] })).toEqual([]);
    // Fixed for real: the row (and its string) is gone, and max_open goes down.
    expect(checkAgainstBase(base, { version: 1, max_open: 0, rows: [] })).toEqual([]);
    // No registry at the base (the PR that adds it): nothing to compare.
    expect(checkAgainstBase(null, grown)).toEqual([]);
  });

  it("against the base: a new id does not re-label an open unfinished row either (#1190 review 2)", () => {
    const base = { version: 1, max_open: 1, rows: [row({ match: ["Sync is not available yet"] })] };
    // The probe: new id and new category for the same string. The open count went down, so only
    // the overlap with the base row's string can catch it.
    const reId = { version: 1, max_open: 1, rows: [row({ id: "U91", match: ["Sync is not available yet"], category: "framework" })] };
    expect(checkAgainstBase(base, reId).join("\n")).toMatch(/U1: was open unfinished at the base; U91 \(framework\) now covers its string in src\/a\.tsx/);
    // A narrower or wider match text over the same string is the same string (containment both ways).
    const narrower = { version: 1, max_open: 1, rows: [row({ id: "U92", match: ["not available yet"], category: "honest-state" })] };
    expect(checkAgainstBase(base, narrower).join("\n")).toMatch(/U92 \(honest-state\)/);
    // Same id, moved match text, new category: caught by the same rule.
    const moved = { version: 1, max_open: 1, rows: [row({ match: ["is not available yet"], category: "framework" })] };
    expect(checkAgainstBase(base, moved).join("\n")).toMatch(/U1 \(framework\)/);
    // A re-id that stays unfinished is a rename, not a re-label.
    expect(checkAgainstBase(base, { version: 1, max_open: 1, rows: [row({ id: "U93", match: ["Sync is not available yet"] })] })).toEqual([]);
    // Another file's row, or a closed row, does not cover the base row's string.
    expect(checkAgainstBase(base, { version: 1, max_open: 0, rows: [row({ id: "U94", file: "src/b.tsx", match: ["Sync is not available yet"], category: "framework" })] })).toEqual([]);
    expect(checkAgainstBase(base, { version: 1, max_open: 0, rows: [row({ id: "U95", match: ["Sync is not available yet"], category: "framework", status: "closed" })] })).toEqual([]);
  });

  // The ratchet (lead ruling 2026-11-30 on #1190): CI compares against the base branch's committed
  // registry, which is sound only because a PR that raises max_open in its own diff is refused.
  // End to end: the real CLI and `check --base <rev>` reading the base copy through git, in a
  // scratch repository, the way the ci.yml step runs it.
  it("the ratchet: a PR that raises max_open in its own diff is refused by check --base (end to end, #1190)", () => {
    const root = tree({});
    const git = (...a) => {
      const r = spawnSync("git", ["-C", root, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...a], { encoding: "utf8" });
      if (r.status !== 0) throw new Error(`git ${a.join(" ")}: ${r.stderr}`);
      return r.stdout.trim();
    };
    fs.mkdirSync(path.join(root, "scripts"));
    for (const f of ["unfinished-registry.mjs", "cx-copy-strings.mjs"]) fs.copyFileSync(path.join(repo, "scripts", f), path.join(root, "scripts", f));
    fs.symlinkSync(path.join(repo, "node_modules"), path.join(root, "node_modules"), "dir");
    fs.writeFileSync(path.join(root, ".gitignore"), "node_modules\n");
    fs.mkdirSync(path.join(root, "src"));
    fs.writeFileSync(path.join(root, "src/a.tsx"), `export const A = <p>Group rounds not available yet</p>;\n`);
    fs.writeFileSync(path.join(root, "src/b.tsx"), `export const B = <p>Exports not available yet</p>;\n`);
    const reg = (maxOpen, rows) => {
      fs.mkdirSync(path.join(root, ".agentile/v60"), { recursive: true });
      fs.writeFileSync(path.join(root, ".agentile/v60/unfinished.json"), JSON.stringify({ version: 1, max_open: maxOpen, rows }, null, 2));
    };
    const cli = (base) => spawnSync(process.execPath, [path.join(root, "scripts/unfinished-registry.mjs"), "check", "--base", base], { cwd: root, encoding: "utf8" });
    git("init", "-q");
    reg(2, [row(), row({ id: "U2", file: "src/b.tsx", status: "open" })]);
    git("add", "-A");
    git("commit", "-q", "-m", "base");
    const base = git("rev-parse", "HEAD");
    expect(cli(base).status).toBe(0);

    // RED: the PR raises max_open (and fits a third open row under it) in its own diff.
    fs.writeFileSync(path.join(root, "src/c.tsx"), `export const C = <p>Backups not available yet</p>;\n`);
    reg(3, [row(), row({ id: "U2", file: "src/b.tsx" }), row({ id: "U3", file: "src/c.tsx" })]);
    git("add", "-A");
    git("commit", "-q", "-m", "raise");
    const raised = cli(base);
    expect(raised.status).toBe(1);
    expect(raised.stderr).toMatch(/max_open rose 2 -> 3/);
    expect(raised.stderr).toMatch(/open unfinished rows rose 2 -> 3/);
    // The tree alone is consistent (3 open <= max_open 3): only the base comparison refuses it.
    expect(spawnSync(process.execPath, [path.join(root, "scripts/unfinished-registry.mjs"), "check"], { cwd: root, encoding: "utf8" }).status).toBe(0);

    // Raising max_open alone (no new row, headroom for a later PR) is refused too.
    git("reset", "-q", "--hard", base);
    reg(5, [row(), row({ id: "U2", file: "src/b.tsx" })]);
    git("commit", "-q", "-am", "headroom");
    expect(cli(base).stderr).toMatch(/max_open rose 2 -> 5/);
    expect(cli(base).status).toBe(1);

    // GREEN direction: an item closes for real (its string and row go) and max_open goes down.
    git("reset", "-q", "--hard", base);
    fs.rmSync(path.join(root, "src/b.tsx"));
    reg(1, [row()]);
    git("add", "-A");
    git("commit", "-q", "-m", "close U2");
    expect(cli(base).status).toBe(0);
    fs.rmSync(root, { recursive: true, force: true });
  });

  it("the release gate lists open unfinished rows and passes network-gated ones", () => {
    const rows = [row({ id: "U1" }), row({ id: "U2", category: "network-gated", gate: "WorkMarket", gate_test: "src/a.test.tsx" }), row({ id: "U3", status: "closed" })];
    expect(releaseBlockers({ version: 1, max_open: 1, rows }).map((r) => r.id)).toEqual(["U1"]);
  });
});
