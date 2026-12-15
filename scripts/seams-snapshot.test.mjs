// L0-WP02: the snapshot helper catches every kind of change a seam move could make (mutation
// cases), never writes outside the fixture directories, and ci/characterization.json (the manifest
// LQ runs on every merge group) names suites that exist.
import { describe, expect, it } from "vitest";
import { existsSync, mkdtempSync, readFileSync, writeFileSync, mkdirSync, readdirSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Buffer } from "node:buffer";
import { ROOT, MISSING_MARK, VOLATILE, NO_MAC_CARGO, canonical, checkSnapshot, decodeLog, diffFixture, diffSnapshot, inputFixture, maskVolatile, recordPlan } from "./seams-snapshot.mjs";

const methods = { methods: { go: "method/1", save: "method/0", sendChat: "method/2" } };

describe("seams snapshot helper", () => {
  it("names a dropped member, an added member and a changed arity", () => {
    const dropped = { methods: { go: "method/1", save: "method/0" } };
    const added = { methods: { ...methods.methods, extra: "method/0" } };
    const arity = { methods: { ...methods.methods, sendChat: "method/3" } };
    expect(diffSnapshot(methods, dropped)).toEqual(["- methods.sendChat"]);
    expect(diffSnapshot(methods, added)).toEqual(["+ methods.extra"]);
    expect(diffSnapshot(methods, arity)).toEqual(['~ methods.sendChat: "method/2" -> "method/3"']);
    expect(diffSnapshot(["a", "b"], ["a"])).toEqual(["- 1"]);
    expect(diffSnapshot(methods, methods)).toEqual([]);
  });

  it("keeps what JSON would drop, so a value turning undefined is a change", () => {
    const c = canonical({ b: undefined, a: new Set([1]), m: new Map([["k", 2n]]), f: (x, y) => x + y });
    expect(Object.keys(c)).toEqual(["a", "b", "f", "m"]);
    expect(c).toEqual({ a: { "<set>": [1] }, b: "<undefined>", f: "<function/2>", m: { "<map>": [["k", "<bigint 2>"]] } });
    expect(diffSnapshot(canonical({ x: null }), canonical({ x: undefined }))).toHaveLength(1);
  });

  it("masks only what differs between two runs, and a shape change as a whole", () => {
    const a = canonical({ id: "0xaa", n: 1, rows: [{ ts: 1 }], keys: { k1: 1 } });
    const b = canonical({ id: "0xbb", n: 1, rows: [{ ts: 2 }], keys: { k2: 1 } });
    expect(maskVolatile(a, b)).toEqual({ id: VOLATILE, keys: VOLATILE, n: 1, rows: [{ ts: VOLATILE }] });
  });

  it("fails on a missing fixture and prints the exact bytes it would record", () => {
    const root = mkdtempSync(join(tmpdir(), "seams-"));
    const lines = [];
    expect(() => checkSnapshot("fixtures/seams/x.json", methods, { root, env: {}, log: (l) => lines.push(l) })).toThrow(/is missing/);
    const [[rel, body]] = decodeLog(lines.join("\n"));
    expect(rel).toBe("fixtures/seams/x.json");
    mkdirSync(join(root, "fixtures/seams"), { recursive: true });
    writeFileSync(join(root, rel), body);
    expect(checkSnapshot(rel, methods, { root, env: {} })).toEqual([]);
    writeFileSync(join(root, rel), JSON.stringify(canonical(methods)) + "\n");
    expect(checkSnapshot(rel, methods, { root, env: {} })).toEqual(["~ (bytes): the same value, written differently"]);
  });

  it("records in write mode only, and an input fixture is read back as written", () => {
    const root = mkdtempSync(join(tmpdir(), "seams-"));
    const env = { SEAMS_SNAPSHOT_WRITE: "1" };
    expect(checkSnapshot("fixtures/seams/y.json", methods, { root, env })).toEqual([]);
    expect(existsSync(join(root, "fixtures/seams/y.json"))).toBe(true);
    // diffFixture never writes, even in write mode: a mutation case cannot overwrite a fixture.
    expect(diffFixture("fixtures/seams/y.json", { methods: {} }, { root })).toEqual(["- methods.go", "- methods.save", "- methods.sendChat"]);
    expect(checkSnapshot("fixtures/seams/y.json", methods, { root, env: {} })).toEqual([]);
    const save = { persona: "p1", stage: "done" };
    expect(inputFixture("fixtures/seams/save.json", () => save, { root, env })).toEqual({ value: save, recorded: true });
    expect(inputFixture("fixtures/seams/save.json", () => ({}), { root, env: {} })).toEqual({ value: save, recorded: true });
    const lines = [];
    const gone = inputFixture("fixtures/seams/none.json", () => save, { root, env: {}, log: (l) => lines.push(l) });
    expect(gone).toEqual({ value: save, recorded: false });
    expect(decodeLog(lines.join("\n"))).toEqual([["fixtures/seams/none.json", JSON.stringify(save, null, 2) + "\n"]]);
  });

  it("refuses write mode under CI, so a job can never pass by recording", () => {
    const root = mkdtempSync(join(tmpdir(), "seams-"));
    const env = { SEAMS_SNAPSHOT_WRITE: "1", CI: "true" };
    expect(() => checkSnapshot("fixtures/seams/z.json", methods, { root, env })).toThrow(/refused under CI/);
    expect(() => inputFixture("fixtures/seams/z.json", () => ({}), { root, env })).toThrow(/refused under CI/);
    expect(existsSync(join(root, "fixtures/seams/z.json"))).toBe(false);
  });

  it("never writes through a symlinked fixture or a symlinked parent directory", () => {
    const env = { SEAMS_SNAPSHOT_WRITE: "1" };
    // A symlinked parent: fixtures -> outside, so fixtures/seams/s.json would land in outside/.
    const a = mkdtempSync(join(tmpdir(), "seams-"));
    mkdirSync(join(a, "outside"));
    symlinkSync(join(a, "outside"), join(a, "fixtures"));
    expect(() => checkSnapshot("fixtures/seams/s.json", methods, { root: a, env })).toThrow(/symlink/);
    expect(() => inputFixture("fixtures/seams/i.json", () => ({}), { root: a, env })).toThrow(/symlink/);
    expect(existsSync(join(a, "outside/seams"))).toBe(false);
    // A symlinked fixture file: fixtures/seams/t.json -> outside/t.json.
    const b = mkdtempSync(join(tmpdir(), "seams-"));
    mkdirSync(join(b, "outside"));
    mkdirSync(join(b, "fixtures/seams"), { recursive: true });
    symlinkSync(join(b, "outside/t.json"), join(b, "fixtures/seams/t.json"));
    expect(() => checkSnapshot("fixtures/seams/t.json", methods, { root: b, env })).toThrow(/symlink/);
    expect(() => inputFixture("fixtures/seams/t.json", () => ({}), { root: b, env })).toThrow(/symlink/);
    expect(existsSync(join(b, "outside/t.json"))).toBe(false);
  });

  it("decode refuses a path outside the fixture directories", () => {
    const hex = Buffer.from("x\n").toString("hex");
    expect(() => decodeLog(`${MISSING_MARK} ../../etc/x.json ${hex}`)).toThrow(/refusing/);
    expect(() => decodeLog(`${MISSING_MARK} src/shell/store.ts ${hex}`)).toThrow(/refusing/);
    expect(() => decodeLog(`${MISSING_MARK} fixtures/seams/../../src/a.ts ${hex}`)).toThrow(/refusing/);
    const other = Buffer.from("y\n").toString("hex");
    expect(() => decodeLog(`${MISSING_MARK} fixtures/seams/a.json ${hex}\n${MISSING_MARK} fixtures/seams/a.json ${other}`)).toThrow(/twice/);
  });
});

describe("ci/characterization.json (the LQ manifest)", () => {
  const manifest = JSON.parse(readFileSync(join(ROOT, "ci/characterization.json"), "utf8"));
  const lib = readFileSync(join(ROOT, "src-tauri/src/lib.rs"), "utf8");

  it("lists unique L0 suites whose files, fixtures and cargo modules exist", () => {
    expect(manifest.version).toBe(1);
    const ids = manifest.suites.map((s) => s.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual(expect.arrayContaining(["SEAM-CMDS", "SEAM-STORE", "SEAM-STATE", "SEAM-BRIDGE", "SEAM-ROUTES"]));
    for (const s of manifest.suites) {
      expect(s.lane).toMatch(/^L[0-9]$/);
      for (const f of s.fixtures ?? []) expect(existsSync(join(ROOT, f)), f).toBe(true);
      if (s.runner === "vitest") {
        expect(s.files.length).toBeGreaterThan(0);
        for (const f of s.files) expect(existsSync(join(ROOT, f)), f).toBe(true);
      } else {
        expect(s.runner).toBe("cargo");
        const mod = s.filter.replace(/::$/, "");
        expect(lib, `lib.rs declares mod ${mod}`).toMatch(new RegExp(`^mod ${mod};$`, "m"));
      }
    }
  });
});

describe(".gitleaks.toml (the netKey exception)", () => {
  // The fixtures' netKey is the public genesis hash of the active network: r1007 before the TOK1B
  // reroll (still in history), TOK1B since the re-record at the reroll (go-day 2026-12-11). A 64-hex
  // value is also the shape of a raw private key, so the exception must pin those two literal
  // hashes, never a 64-hex character class.
  const R1007_GENESIS = "0xcf68634502b4fca1e977ac8dd35aa006bb40c04208d5cd55f1c2b508bba96631";
  const TOK1B_GENESIS = "0xe369690404ecbcaeeeca7e9706ee0398e25c8d35e49c9752ff3fa94fdcdff82e";
  it("pins the literal r1007 and TOK1B genesis hashes, and the TOK1B one is the only netKey the fixtures hold", () => {
    const toml = readFileSync(join(ROOT, ".gitleaks.toml"), "utf8");
    const entry = toml.split("[[allowlists]]").find((e) => e.includes("netKey"));
    expect(entry).toBeDefined();
    expect(entry).toContain(R1007_GENESIS.slice(2));
    expect(entry).toContain(TOK1B_GENESIS.slice(2));
    expect(entry).not.toMatch(/\[0-9a-f\]\{64\}/);
    expect(entry).not.toMatch(/\[0-9a-fA-F\]|\\w|\.\*/);
    const keys = new Set();
    for (const f of readdirSync(join(ROOT, "fixtures/seams"))) {
      const text = readFileSync(join(ROOT, "fixtures/seams", f), "utf8");
      for (const m of text.matchAll(/"netKey": "(0x[0-9a-f]+)"/g)) keys.add(m[1]);
    }
    // Since the re-record the fixtures hold the TOK1B genesis only (the 0.5.9 save's r1007 stamp is
    // in its input, never a netKey line of a snapshot).
    expect([...keys]).toEqual([TOK1B_GENESIS]);
  });
});

describe(".gitleaks.toml (the L6-WP05 fixture-label exception)", () => {
  // The 13 labels gitleaks generic-api-key flags in the #883, #884 and #885 commit ranges. The
  // entry must stay an exact list scoped to that one rule: a character class, a second rule or a
  // label not on this list would widen what the scan lets through.
  const LABELS = ["AT", "AT-2", "AT-3", "AT-NEW", "AT-OLD", "G-AT", "G-AT2", "G-RT", "NOTION", "RT", "RT-2", "RT-3", "RT-NEW"];
  const entry = () => {
    const toml = readFileSync(join(ROOT, ".gitleaks.toml"), "utf8");
    return toml.split("[[allowlists]]").find((e) => e.includes("L6-WP05"));
  };
  const regexOf = (e) => {
    const m = e.match(/^regexes = \['''(.*)'''\]$/m);
    expect(m).not.toBeNull();
    return m[1];
  };

  it("applies to generic-api-key only and lists the labels with no character class", () => {
    const e = entry();
    expect(e).toBeDefined();
    expect(e).toMatch(/^targetRules = \["generic-api-key"\]$/m);
    expect(e).not.toMatch(/^(paths|regexTarget|stopwords|commits) =/m);
    const re = regexOf(e);
    expect(re).not.toMatch(/[[\]{}*+.]/);
    expect(re).toBe(`^FIXTURE-WP05-(${LABELS.join("|")})$`);
  });

  it("matches every listed label and nothing else with the same prefix", () => {
    const re = new RegExp(regexOf(entry()));
    for (const l of LABELS) expect(re.test(`FIXTURE-WP05-${l}`)).toBe(true);
    for (const v of ["FIXTURE-WP05-", "FIXTURE-WP05-RT-OLD", "FIXTURE-WP05-NOTIONX", "FIXTURE-WP05-AT-2-a8F3kL9mQ2xZ7pR4", "xFIXTURE-WP05-AT", "FIXTURE-WP05-at", "FIXTURE-WP06-AT"]) {
      expect(re.test(v)).toBe(false);
    }
  });
});

describe(".gitleaks.toml (the L6-WP20 fixture-label exception)", () => {
  // The 5 labels gitleaks generic-api-key flags in the #1767, #1770 and #1773 commit ranges (the
  // connector bearer seam's sealed-record fixtures and the Google disconnect fixtures). Same rule as the L6-WP05 entry: an exact list, one rule.
  const LABELS = ["AT", "AT-NEW", "G-AT", "G-RT", "RT-NEW"];
  const entry = () => {
    const toml = readFileSync(join(ROOT, ".gitleaks.toml"), "utf8");
    return toml.split("[[allowlists]]").find((e) => e.includes("L6-WP20"));
  };
  const regexOf = (e) => {
    const m = e.match(/^regexes = \['''(.*)'''\]$/m);
    expect(m).not.toBeNull();
    return m[1];
  };

  it("applies to generic-api-key only and lists the labels with no character class", () => {
    const e = entry();
    expect(e).toBeDefined();
    expect(e).toMatch(/^targetRules = \["generic-api-key"\]$/m);
    expect(e).not.toMatch(/^(paths|regexTarget|stopwords|commits) =/m);
    const re = regexOf(e);
    expect(re).not.toMatch(/[[\]{}*+.]/);
    expect(re).toBe(`^FIXTURE-WP20-(${LABELS.join("|")})$`);
  });

  it("matches every listed label and nothing else with the same prefix", () => {
    const re = new RegExp(regexOf(entry()));
    for (const l of LABELS) expect(re.test(`FIXTURE-WP20-${l}`)).toBe(true);
    for (const v of ["FIXTURE-WP20-", "FIXTURE-WP20-RT", "FIXTURE-WP20-G-AT2", "FIXTURE-WP20-ATX", "FIXTURE-WP20-AT-NEW-a8F3kL9mQ2xZ7pR4", "xFIXTURE-WP20-AT", "FIXTURE-WP20-at", "FIXTURE-WP05-AT"]) {
      expect(re.test(v)).toBe(false);
    }
  });
});

describe(".gitleaks.toml (the L6-WP06 fixture-label exception)", () => {
  // The 3 labels gitleaks generic-api-key flags in the #861, #862 and #863 commit ranges. Same
  // rules as the L6-WP05 entry: an exact list, one rule, no character class.
  const LABELS = ["AT", "GH", "RT"];
  const entry = () => {
    const toml = readFileSync(join(ROOT, ".gitleaks.toml"), "utf8");
    return toml.split("[[allowlists]]").find((e) => e.includes("L6-WP06"));
  };
  const regexOf = (e) => {
    const m = e.match(/^regexes = \['''(.*)'''\]$/m);
    expect(m).not.toBeNull();
    return m[1];
  };

  it("applies to generic-api-key only and lists the labels with no character class", () => {
    const e = entry();
    expect(e).toBeDefined();
    expect(e).toMatch(/^targetRules = \["generic-api-key"\]$/m);
    expect(e).not.toMatch(/^(paths|regexTarget|stopwords|commits) =/m);
    const re = regexOf(e);
    expect(re).not.toMatch(/[[\]{}*+.]/);
    expect(re).toBe(`^FIXTURE-WP06-(${LABELS.join("|")})$`);
  });

  it("matches every listed label and nothing else with the same prefix", () => {
    const re = new RegExp(regexOf(entry()));
    for (const l of LABELS) expect(re.test(`FIXTURE-WP06-${l}`)).toBe(true);
    for (const v of ["FIXTURE-WP06-", "FIXTURE-WP06-AT-2", "FIXTURE-WP06-ATX", "xFIXTURE-WP06-AT", "FIXTURE-WP06-at", "FIXTURE-WP05-AT", "FIXTURE-WP06-RT-a8F3kL9mQ2xZ7pR4"]) {
      expect(re.test(v)).toBe(false);
    }
  });
});

// Owner rule: never cargo on the Mac. The recorder ran `cargo test` after its vitest step on a Mac
// (2026-11-29); it now refuses before running anything, and --ts-only records the vitest fixtures.
describe("seams snapshot recorder: no cargo on macOS", () => {
  const cmds = (plan) => plan.steps.map(([cmd]) => cmd);

  it("refuses on darwin before running any step, naming the build host", () => {
    const plan = recordPlan([], "darwin");
    expect(plan.steps).toEqual([]);
    expect(plan.refuse).toMatch(NO_MAC_CARGO);
    expect(plan.refuse).toMatch(/build host/);
    expect(plan.refuse).toMatch(/--ts-only/);
  });

  it("--ts-only runs vitest alone, on any host", () => {
    for (const platform of ["darwin", "linux"]) {
      const plan = recordPlan(["--ts-only"], platform);
      expect(plan.refuse).toBeUndefined();
      expect(cmds(plan)).toEqual(["npx"]);
    }
  });

  it("a build host runs vitest then cargo", () => {
    const plan = recordPlan([], "linux");
    expect(plan.refuse).toBeUndefined();
    expect(cmds(plan)).toEqual(["npx", "cargo"]);
  });

  it("no plan on darwin ever names cargo, and an unknown flag is refused", () => {
    for (const argv of [[], ["--ts-only"], ["--cargo"], ["x"]]) {
      expect(cmds(recordPlan(argv, "darwin"))).not.toContain("cargo");
    }
    expect(recordPlan(["--cargo"], "linux").refuse).toMatch(/unknown/);
  });

  it("main never spawns cargo directly: every step comes from recordPlan", () => {
    const src = readFileSync(join(ROOT, "scripts", "seams-snapshot.mjs"), "utf8");
    const main = src.slice(src.indexOf("function main("));
    expect(main).toMatch(/recordPlan\(/);
    expect(main).not.toMatch(/"cargo"/);
  });
});
