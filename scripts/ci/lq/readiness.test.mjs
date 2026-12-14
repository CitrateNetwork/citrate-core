// @vitest-environment node
//
// created: 2026-11-29 | branch: feat/v60-lq-wp20-readiness
// author: Larry Klosowski (LQ lane, LQ-WP20; Claude Opus 5.5)
// status: active
//
// LQ-WP20: the 0.6.0 readiness gate (scripts/ci/lq/readiness.mjs over
// scripts/ci/lq/readiness-060.json). Gherkin: given any checklist line red, when the release lane
// asks LQ for go, then LQ answers not ready with the red lines.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { LINE_IDS, evaluate, validate } from "./readiness.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT = path.join(here, "readiness.mjs");
const RC = "a".repeat(40);
const ev = (rev = RC) => [{ url: "https://github.com/CitrateNetwork/citrate-core/actions/runs/1", rev }];
const all = (over = {}) => ({ version: 1, release: "0.6.0", lines: LINE_IDS.map((id) => ({ id, title: id, state: "green", evidence: ev(), ...(over[id] || {}) })) });

describe("readiness gate", () => {
  it("has the twelve spec lines, in order", () => {
    expect(LINE_IDS).toEqual(["ratchets", "tripwires", "regression-suite", "chain", "tlc", "packaged-acceptance", "budgets", "static-ratchets", "review-records", "security-gates", "data-migrations", "canary"]);
  });
  it("all green with evidence at the RC is ready", () => {
    expect(evaluate(all(), RC)).toEqual({ ready: true, red: [] });
  });
  it("a red line is not ready and is named", () => {
    const r = evaluate(all({ tlc: { state: "red", note: "13 specs not in CI" } }), RC);
    expect(r.ready).toBe(false);
    expect(r.red.map((x) => x.id)).toEqual(["tlc"]);
    expect(r.red[0].why).toMatch(/state red: 13 specs not in CI/);
  });
  it("a missing evidence link is red", () => {
    const r = evaluate(all({ chain: { evidence: [] } }), RC);
    expect(r.red.map((x) => [x.id, x.why])).toEqual([["chain", "no evidence link"]]);
  });
  it("a stale evidence rev is red", () => {
    const r = evaluate(all({ budgets: { evidence: ev("b".repeat(40)) } }), RC);
    expect(r.red[0]).toMatchObject({ id: "budgets" });
    expect(r.red[0].why).toMatch(/evidence measured at bbbbbbbbbbbb, not the RC aaaaaaaaaaaa/);
  });
  it("pending, unknown states and non-https evidence are red; there is no RC, so nothing is ready", () => {
    expect(evaluate(all({ canary: { state: "pending" } }), RC).red[0].why).toMatch(/state pending/);
    expect(evaluate(all({ canary: { state: "greenish" } }), RC).red[0].why).toMatch(/state greenish/);
    expect(evaluate(all({ canary: { evidence: [{ url: "http://x", rev: RC }] } }), RC).red[0].why).toMatch(/not an https link/);
    expect(evaluate(all(), null).ready).toBe(false);
  });
  it("validate refuses a missing, extra or duplicated line and a bad shape (fail closed)", () => {
    const d = all();
    expect(validate(d)).toEqual([]);
    expect(validate({ ...d, lines: d.lines.slice(1) }).join()).toMatch(/missing line ratchets/);
    expect(validate({ ...d, lines: [...d.lines, { id: "extra" }] }).join()).toMatch(/unknown line extra/);
    expect(validate({ ...d, lines: [...d.lines, d.lines[0]] }).join()).toMatch(/duplicate line ratchets/);
    expect(validate({ ...d, version: 2 }).join()).toMatch(/version/);
  });
  it("the CLI exits 1 and prints not ready with the red lines; 0 when ready; 2 on usage", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "lq-ready-"));
    const f = path.join(dir, "r.json");
    fs.writeFileSync(f, JSON.stringify(all({ tlc: { state: "red", note: "x" } })));
    const r = spawnSync("node", [SCRIPT, "check", "--file", f, "--rc", RC], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout).toMatch(/^NOT READY/m);
    expect(r.stdout).toMatch(/- tlc: state red: x/);
    fs.writeFileSync(f, JSON.stringify(all()));
    expect(spawnSync("node", [SCRIPT, "check", "--file", f, "--rc", RC], { encoding: "utf8" }).status).toBe(0);
    expect(spawnSync("node", [SCRIPT, "check", "--file", f, "--rc", "short"], { encoding: "utf8" }).status).toBe(2);
    fs.rmSync(dir, { recursive: true, force: true });
  });
  it("the committed checklist is valid and today it is not ready", () => {
    const d = JSON.parse(fs.readFileSync(path.join(here, "readiness-060.json"), "utf8"));
    expect(validate(d)).toEqual([]);
    expect(evaluate(d, d.rc).ready).toBe(false);
  });
});
