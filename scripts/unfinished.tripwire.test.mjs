// @vitest-environment node
//
// L0-WP16 (AR-E12, F-17): every user-visible "not available yet" style string in shipped copy is a
// registered E12 item in .agentile/v60/unfinished.json, every row still points at a real string, a
// network-gated row names the honest-state test that keeps it honest, and the count of open
// unfinished rows never rises above the registry's max_open (lowered as items close, never raised).
import { describe, expect, it } from "vitest";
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

  it("the release gate lists open unfinished rows and passes network-gated ones", () => {
    const rows = [row({ id: "U1" }), row({ id: "U2", category: "network-gated", gate: "WorkMarket", gate_test: "src/a.test.tsx" }), row({ id: "U3", status: "closed" })];
    expect(releaseBlockers({ version: 1, max_open: 1, rows }).map((r) => r.id)).toEqual(["U1"]);
  });
});
