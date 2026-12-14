#!/usr/bin/env node
// What the Linux x86_64 release build stages (L0-WP24c), read from the repo, never typed by hand.
// Used by scripts/release/linux-x86_64-build.sh; zero dependencies (node built-ins only).
//
//   node scripts/release/linux-x86_64-plan.mjs version
//       the app version: src-tauri/tauri.conf.json (the one version authority, B16)
//   node scripts/release/linux-x86_64-plan.mjs profile [--want <name>]
//       the active network profile (src-tauri/network/profiles.json `active`); it must be the
//       network cut's profile (release/network-cut.json), and --want must name it, or exit 1
//   node scripts/release/linux-x86_64-plan.mjs staging
//       one line per x86_64 sidecar in release/components.json:
//         asset  <id> <bin> <runtime-deps asset>   (bytes from the runtime-deps prerelease)
//         input  <id> <bin> <sha256>               (inline pin: a builder-recorded file in --inputs)
//         engine <id> <bin> -                      (fetched/built by scripts/build-component.sh)
//       then `data <asset>` for the skills bundle, the BGE models and the knowledge corpus
//   node scripts/release/linux-x86_64-plan.mjs check --rdeps <dir> --inputs <dir>
//       every asset/data file is present in --rdeps with its runtime-deps.sha256 digest, and every
//       input row has a file in --inputs (named <bin> or <bin>-x86_64-unknown-linux-gnu) with its
//       pinned digest; exit 2 naming every problem
//   node scripts/release/linux-x86_64-plan.mjs resolve <id> --rdeps <dir> --inputs <dir>
//       the path of the file to install for an asset or input row
//
// Data sources: release/components.json, src-tauri/runtime-deps.sha256, src-tauri/tauri.conf.json,
// src-tauri/network/profiles.json, release/network-cut.json.

import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const TRIPLE = "x86_64-unknown-linux-gnu";
const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const DATA = [/^skills-bundle-[0-9a-f]{12}\.tar\.gz$/, /^bge-base-en-v1\.5-f16\.gguf$/, /^bge-base-en-v1\.5\.tar\.gz$/, /^knowledge-corpus\.tar\.gz$/];

/** Reads a repo JSON file without rounding an integer (#1684): release/network-cut.json carries
 *  validator_activation_height = u64::MAX, which a plain JSON.parse reads as a nearby double. An
 *  integer a double cannot hold exactly comes back as a BigInt made from its own digits (the
 *  reviver's source text, Node 22+); a number that cannot be read exactly and is not plain digits
 *  throws, and so does a runtime without the source text. Every other value is what JSON.parse
 *  gives. (scripts/ci/lq/chain-touch.mjs has the same reader; that file runs alone, as one file
 *  taken from the default branch, so it cannot share a module.) */
export function readJson(root, rel) {
  return JSON.parse(fs.readFileSync(path.join(root, rel), "utf8"), (_key, v, ctx) => {
    if (typeof v !== "number" || Number.isSafeInteger(v) || (Number.isFinite(v) && !Number.isInteger(v))) return v;
    const src = ctx && typeof ctx.source === "string" ? ctx.source : null;
    if (src === null) throw new Error(`${rel}: a JSON integer above 2^53 cannot be read exactly on this Node (needs Node 22+)`);
    if (!/^-?[0-9]+$/.test(src)) throw new Error(`${rel}: JSON number ${src.slice(0, 40)} cannot be read exactly`);
    return BigInt(src);
  });
}
const json = readJson;

export function pins(root = ROOT) {
  const m = new Map();
  for (const line of fs.readFileSync(path.join(root, "src-tauri", "runtime-deps.sha256"), "utf8").split("\n")) {
    const x = /^([0-9a-f]{64})  (\S+)$/.exec(line);
    if (x) m.set(x[2], x[1]);
  }
  return m;
}

export function version(root = ROOT) {
  const v = json(root, "src-tauri/tauri.conf.json").version;
  if (typeof v !== "string" || !/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(v)) throw new Error(`src-tauri/tauri.conf.json version '${v}' is not x.y.z[-pre]`);
  return v;
}

export function profile(root = ROOT, want = "") {
  const profiles = json(root, "src-tauri/network/profiles.json");
  const active = profiles.active;
  if (!active) throw new Error("src-tauri/network/profiles.json has no active profile");
  const cut = json(root, "release/network-cut.json").profile;
  if (cut !== active) throw new Error(`release/network-cut.json profile '${cut}' is not the active network profile '${active}'`);
  if (want && want !== active) throw new Error(`'${want}' is not the active network profile '${active}'`);
  return active;
}

export function staging(root = ROOT) {
  const m = json(root, "release/components.json");
  const rows = [];
  for (const c of m.components || []) {
    const a = c.external_bin && c.artifacts && c.artifacts[TRIPLE];
    if (!a) continue;
    const bin = path.basename(c.external_bin);
    if (a.runtime_deps_asset) rows.push({ kind: "asset", id: c.id, bin, ref: a.runtime_deps_asset });
    else if (a.sha256 && c.build && c.build.kind !== "download") rows.push({ kind: "input", id: c.id, bin, ref: a.sha256 });
    else rows.push({ kind: "engine", id: c.id, bin, ref: "-" });
  }
  const data = [...pins(root).keys()].filter((n) => DATA.some((r) => r.test(n)));
  for (const r of DATA) {
    const hits = data.filter((n) => r.test(n));
    if (hits.length !== 1) throw new Error(`src-tauri/runtime-deps.sha256 has ${hits.length} assets matching ${r} (want exactly 1)`);
  }
  return { rows, data };
}

const digest = (f) => createHash("sha256").update(fs.readFileSync(f)).digest("hex");

function inputFile(dir, bin) {
  for (const n of [bin, `${bin}-${TRIPLE}`]) {
    const f = path.join(dir, n);
    if (fs.existsSync(f)) return f;
  }
  return "";
}

export function resolve(root, id, rdeps, inputs) {
  const row = staging(root).rows.find((r) => r.id === id);
  if (!row) throw new Error(`no x86_64 sidecar '${id}'`);
  if (row.kind === "asset") return path.join(rdeps, row.ref);
  if (row.kind === "input") {
    const f = inputFile(inputs, row.bin);
    if (!f) throw new Error(`${id}: no ${row.bin} in ${inputs}`);
    return f;
  }
  throw new Error(`${id}: built by the component engine, not staged from a file`);
}

export function check(root, rdeps, inputs) {
  const errs = [];
  const p = pins(root);
  const { rows, data } = staging(root);
  const asset = (name, who) => {
    const f = path.join(rdeps, name);
    if (!fs.existsSync(f)) return errs.push(`${who}: missing ${f} (stage it from the Mac: gh release download runtime-deps -R CitrateNetwork/citrate-core -p ${name})`);
    const want = p.get(name);
    if (!want) return errs.push(`${who}: ${name} has no line in src-tauri/runtime-deps.sha256`);
    const got = digest(f);
    if (got !== want) errs.push(`${who}: ${name} sha256 ${got} is not the pin ${want}`);
  };
  for (const r of rows) {
    if (r.kind === "asset") asset(r.ref, r.id);
    else if (r.kind === "input") {
      const f = inputFile(inputs, r.bin);
      if (!f) errs.push(`${r.id}: missing ${path.join(inputs, r.bin)} (the builder-recorded bytes with sha256 ${r.ref})`);
      else {
        const got = digest(f);
        if (got !== r.ref) errs.push(`${r.id}: ${r.bin} sha256 ${got} is not the pin ${r.ref}`);
      }
    }
  }
  for (const d of data) asset(d, "data");
  return errs;
}

function main(argv) {
  const [cmd, ...rest] = argv;
  const opt = (k) => {
    const i = rest.indexOf(k);
    return i >= 0 ? rest[i + 1] : "";
  };
  const die = (m, code = 1) => {
    process.stderr.write(`linux-x86_64-plan: ${m}\n`);
    process.exit(code);
  };
  try {
    if (cmd === "version") return void process.stdout.write(version() + "\n");
    if (cmd === "profile") return void process.stdout.write(profile(ROOT, opt("--want")) + "\n");
    if (cmd === "staging") {
      const { rows, data } = staging();
      for (const r of rows) process.stdout.write(`${r.kind} ${r.id} ${r.bin} ${r.ref}\n`);
      for (const d of data) process.stdout.write(`data ${d}\n`);
      return;
    }
    if (cmd === "check" || cmd === "resolve") {
      const rdeps = opt("--rdeps");
      const inputs = opt("--inputs");
      if (!rdeps || !inputs) die(`usage: ${cmd} ${cmd === "resolve" ? "<id> " : ""}--rdeps <dir> --inputs <dir>`);
      if (cmd === "resolve") return void process.stdout.write(resolve(ROOT, rest[0], path.resolve(rdeps), path.resolve(inputs)) + "\n");
      const errs = check(ROOT, path.resolve(rdeps), path.resolve(inputs));
      if (errs.length) die(errs.join("\n"), 2);
      return void process.stdout.write("linux-x86_64 staging: every pinned input present\n");
    }
    die("usage: linux-x86_64-plan.mjs version|profile|staging|check|resolve ...");
  } catch (e) {
    die(e.message);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
