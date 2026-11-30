#!/usr/bin/env node
// created: 2026-11-30 | branch: feat/v60-l0-wp18b-windows-provenance-name
// author: Larry Klosowski (L0 lane, L0-WP18b; Claude Opus 5.5)
// status: active
//
//   node scripts/windows-pinned-names.mjs check --dir <out> --name <bin> --rev <full rev>
//
// Every name src-tauri/runtime-deps.sha256 pins for <bin> on x86_64-pc-windows-msvc at <rev> (the
// binary <bin>-x86_64-pc-windows-msvc-<rev12> and its record <...>.PROVENANCE.txt) is a file in
// <out>, the release-windows sidecar job's artifact directory. A pin for a file that was never
// produced fails the job (exit 1). Digests are not compared: Windows builds do not reproduce run to
// run, so a re-run's bytes differ from the pinned ones; the pin's own run is the evidence.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const TRIPLE = "x86_64-pc-windows-msvc";

/** The pinned names for one bin and rev: the binary and its record (other extensions are other assets). */
export function pinnedNames(pinsText, bin, rev) {
  const base = `${bin}-${TRIPLE}-${String(rev).slice(0, 12)}`;
  return pinsText
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith("#"))
    .map((l) => l.split(/\s+/)[1])
    .filter((n) => n === base || n === `${base}.PROVENANCE.txt`);
}

export function checkDir(pinsText, dir, bin, rev) {
  return pinnedNames(pinsText, bin, rev)
    .filter((n) => !fs.existsSync(path.join(dir, n)))
    .map((n) => `pinned ${n} is not in the artifact`);
}

const real = (p) => {
  try {
    return fs.realpathSync(p);
  } catch {
    return path.resolve(p);
  }
};
if (process.argv[1] && real(process.argv[1]) === real(fileURLToPath(import.meta.url))) {
  const a = process.argv.slice(2);
  const opt = (k) => {
    const i = a.indexOf(k);
    return i >= 0 ? a[i + 1] : undefined;
  };
  const [dir, bin, rev] = [opt("--dir"), opt("--name"), opt("--rev")];
  if (a[0] !== "check" || !dir || !bin || !/^[0-9a-f]{12,40}$/.test(rev ?? "")) {
    console.error("usage: windows-pinned-names.mjs check --dir <out> --name <bin> --rev <rev>");
    process.exit(2);
  }
  const pins = fs.readFileSync(path.join(REPO, "src-tauri", "runtime-deps.sha256"), "utf8");
  const errs = checkDir(pins, dir, bin, rev);
  for (const e of errs) console.error(`windows-pinned-names: ${e}`);
  const n = pinnedNames(pins, bin, rev).length;
  if (!errs.length) console.log(`windows-pinned-names: ok (${n} pinned name${n === 1 ? "" : "s"} for ${bin} at ${rev.slice(0, 12)})`);
  process.exit(errs.length ? 1 : 0);
}
