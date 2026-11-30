// created: 2026-11-30 | branch: feat/v60-l0-wp18b-windows-provenance-name
// author: Larry Klosowski (L0 lane, L0-WP18b; Claude Opus 5.5)
// status: active
//
// Every name src-tauri/runtime-deps.sha256 pins for one Windows sidecar at one rev is a file the
// release-windows sidecar job produced: a pin for a file that was never produced is refused.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pinnedNames, checkDir } from "./windows-pinned-names.mjs";

const PINS = `# a comment
${"a".repeat(64)}  mem-mcp-x86_64-pc-windows-msvc-7e16645ac416
${"b".repeat(64)}  mem-mcp-x86_64-pc-windows-msvc-7e16645ac416.PROVENANCE.txt
${"c".repeat(64)}  mem-mcp-x86_64-pc-windows-msvc-451857e035dd
${"d".repeat(64)}  mem-mcp-aarch64-apple-darwin-7e16645ac416
${"e".repeat(64)}  mem-mcp-x86_64-pc-windows-msvc-7e16645ac416.tar.gz
`;
const dir = (files) => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "winpins-"));
  for (const f of files) fs.writeFileSync(path.join(d, f), f);
  return d;
};

describe("windows-pinned-names", () => {
  it("lists only this bin, Windows triple and rev12: the binary and its record", () => {
    expect(pinnedNames(PINS, "mem-mcp", "7e16645ac416cc97de057b736e5e214d07ea21e5")).toEqual([
      "mem-mcp-x86_64-pc-windows-msvc-7e16645ac416",
      "mem-mcp-x86_64-pc-windows-msvc-7e16645ac416.PROVENANCE.txt",
    ]);
  });
  it("refuses a pinned record the job did not produce (the #1272 / #1329 case)", () => {
    const d = dir(["mem-mcp-x86_64-pc-windows-msvc-7e16645ac416", "mem-mcp.provenance"]);
    expect(checkDir(PINS, d, "mem-mcp", "7e16645ac416cc97de057b736e5e214d07ea21e5")).toEqual([
      "pinned mem-mcp-x86_64-pc-windows-msvc-7e16645ac416.PROVENANCE.txt is not in the artifact",
    ]);
  });
  it("passes when both pinned names are there, and when nothing is pinned for this rev yet", () => {
    const d = dir(["mem-mcp-x86_64-pc-windows-msvc-7e16645ac416", "mem-mcp-x86_64-pc-windows-msvc-7e16645ac416.PROVENANCE.txt"]);
    expect(checkDir(PINS, d, "mem-mcp", "7e16645ac416cc97de057b736e5e214d07ea21e5")).toEqual([]);
    expect(checkDir(PINS, dir([]), "mem-mcp", "0123456789ab0123456789ab0123456789ab0123")).toEqual([]);
  });
  it("the committed pins: every Windows pin is a binary with its record, as a pair", () => {
    const text = fs.readFileSync(path.join(path.dirname(new URL(import.meta.url).pathname), "..", "src-tauri", "runtime-deps.sha256"), "utf8");
    const names = text.split("\n").map((l) => l.trim().split(/\s+/)[1]).filter((n) => n && n.includes("-x86_64-pc-windows-msvc-") && !n.startsWith("llama"));
    for (const n of names.filter((x) => !x.endsWith(".PROVENANCE.txt"))) expect(names, n).toContain(`${n}.PROVENANCE.txt`);
    for (const n of names.filter((x) => x.endsWith(".PROVENANCE.txt"))) expect(names, n).toContain(n.slice(0, -".PROVENANCE.txt".length));
  });
});
