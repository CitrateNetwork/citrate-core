#!/usr/bin/env node
// created: 2026-11-30 | branch: feat/v60-lq-wp21-reconverge-evidence | author: Larry Klosowski | status: active
// =====================================================================
// LQ-WP21 (0.6.0): Windows-only rev re-convergence, the verification side of L0's E14.1
// (planset 2026-11-07-v060, lanes/LQ_NON_REGRESSION_GUARD.md section 4.4 and LQ-WP21).
//
// 0.5.9 shipped Windows-only revs (release/components.json source.target_revs: citrate-node
// 98c513ec, mem-mcp 451857e0). 0.6.0 ships ONE rev of each component on every OS.
//
//   node scripts/ci/lq/reconverge.mjs pins --components release/components.json --package package.json
//       lists every source.target_revs entry. For a version >= 0.6.0 (pre-releases included) each
//       one fails; before 0.6.0 each is TRACKED. Exit 0 / 1, 2 on usage or an unreadable file.
//   node scripts/ci/lq/reconverge.mjs evidence --dir release/evidence/chain --head <node rev> --base <cut rev>
//       checks release/evidence/chain/<head12>/ holds what the lane spec's Gherkin names:
//         source-fingerprint.json   rules_fp(head) == rules_fp(base), taken against that base (LQ-WP06)
//         agreement-x86_64.json, agreement-aarch64.json, agreement-macos-aarch64.json
//                                   lq chain-agreement on the head rev, its own platform, chain 40204,
//                                   height >= chain-agreement's MIN_HEIGHT, >= MIN_SAMPLED samples (LQ-WP07)
//         windows-smoke.json        the Windows smoke of the head rev saw the r1007 genesis, with its run
//         bench.json                Rule 6, base vs head, verdict pass (LQ-WP08)
//       Each missing or wrong record is named. Exit 0 complete, 1 incomplete, 2 usage.
//
// Data source (Rule 7): release/components.json and package.json (pins), and the committed records
// under release/evidence/chain/ written by LQ-WP06/07/08 and the Windows smoke. Nothing is
// re-measured here; each record names the command that recomputes it.
// No dependencies beyond Node's standard library.
// =====================================================================
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
// One source of truth for the r1007 identity and the agreement floors (Rule 9): lq chain-agreement's.
import { MIN_HEIGHT, MIN_SAMPLED, R1007 } from "./chain-agreement.mjs";

export const R1007_GENESIS = R1007.genesisHash;
export const R1007_CHAIN_ID = R1007.chainId;
// The record's `arch` must equal the platform in its file name. macos-aarch64 is the macOS hosted
// leg LQ-WP07 part 2 adds (chain-agreement.mjs runs x86_64 and aarch64 Linux today).
export const AGREEMENT_PLATFORMS = ["x86_64", "aarch64", "macos-aarch64"];
const HEX40 = /^[0-9a-f]{40}$/;
const short = (r) => String(r ?? "").slice(0, 12);

/** [major, minor, patch] of a semver string (a pre-release counts as its version), or null. */
export function parseVersion(v) {
  const m = /^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$/.exec(String(v ?? "").trim());
  return m ? m.slice(1, 4).map(Number) : null;
}
const atLeast = (v, w) => { for (let i = 0; i < 3; i++) if (v[i] !== w[i]) return v[i] > w[i]; return true; };

/** Every per-target rev: { id, target, rev, base, mainRev }. */
export function targetRevs(pins) {
  const out = [];
  for (const c of pins?.components ?? []) {
    const t = c?.source?.target_revs;
    if (!t || typeof t !== "object") continue;
    for (const [target, x] of Object.entries(t)) {
      out.push({ id: c.id, target, rev: x?.rev ?? null, base: x?.base ?? null, mainRev: c.source.rev ?? null });
    }
  }
  return out;
}

/** { ok, errors, tracked } for the pins at package version `version`. */
export function checkPins(pins, version) {
  const v = parseVersion(version);
  if (!v) return { ok: false, errors: [`cannot read the release version ${JSON.stringify(version)} (fail closed)`], tracked: [] };
  const t = targetRevs(pins);
  if (!atLeast(v, [0, 6, 0])) return { ok: true, errors: [], tracked: t };
  const errors = t.map((x) =>
    `${x.id} ${x.target} still builds ${short(x.rev)} while every other target builds ${short(x.mainRev)}; ` +
    `0.6.0 ships one rev on every OS (remove source.target_revs, L0 E14.1)`);
  return { ok: errors.length === 0, errors, tracked: [] };
}

function readRecord(dir, name, errors) {
  const p = path.join(dir, name);
  if (!fs.existsSync(p)) { errors.push(`${name} missing`); return null; }
  try { return JSON.parse(fs.readFileSync(p, "utf8")); } catch (e) { errors.push(`${name} unreadable: ${e.message}`); return null; }
}

/** { ok, errors } for the evidence dir of node rev `head` against cut rev `base`. */
export function checkEvidence(root, head, base) {
  const errors = [];
  if (!HEX40.test(head ?? "") || !HEX40.test(base ?? "")) return { ok: false, errors: ["--head and --base must be full 40-hex revs"] };
  const dir = path.join(root, short(head));
  if (!fs.existsSync(dir)) return { ok: false, errors: [`no evidence dir ${dir}`] };

  const fp = readRecord(dir, "source-fingerprint.json", errors);
  if (fp) {
    if (fp.rev !== head) errors.push(`source-fingerprint.json is for ${short(fp.rev)}, not ${short(head)}`);
    if (!fp.base || fp.base.rev !== base) errors.push(`source-fingerprint.json was taken against base ${short(fp.base?.rev)}, not the cut ${short(base)}`);
    else if (!fp.rules_fp || fp.rules_fp !== fp.base.rules_fp) errors.push(`rules fingerprint ${fp.rules_fp} differs from the cut's ${fp.base.rules_fp}`);
  }

  for (const p of AGREEMENT_PLATFORMS) {
    const name = `agreement-${p}.json`;
    const a = readRecord(dir, name, errors);
    if (!a) continue;
    if (a.tool !== "lq chain-agreement") errors.push(`${name} is not an lq chain-agreement record`);
    if (a.arch !== p) errors.push(`${name} is for platform ${a.arch}, not ${p}`);
    if (a.rev !== head) errors.push(`${name} is for ${short(a.rev)}, not ${short(head)}`);
    if (a.chainId !== R1007_CHAIN_ID) errors.push(`${name} is on chain ${a.chainId}, not ${R1007_CHAIN_ID}`);
    if (!(Number.isInteger(a.height) && a.height >= MIN_HEIGHT)) errors.push(`${name} agrees to height ${a.height}, below ${MIN_HEIGHT} (chain-agreement's floor)`);
    if (!Array.isArray(a.sampled) || a.sampled.length < MIN_SAMPLED) errors.push(`${name} has fewer than ${MIN_SAMPLED} sampled heights`);
  }

  const w = readRecord(dir, "windows-smoke.json", errors);
  if (w) {
    if (w.rev !== head) errors.push(`windows-smoke.json is for ${short(w.rev)}, not ${short(head)}`);
    if (w.genesisHash !== R1007_GENESIS) errors.push(`windows-smoke.json saw genesis ${w.genesisHash}, not the cut's ${R1007_GENESIS}`);
    if (!/^https:\/\/github\.com\/CitrateNetwork\/[^/]+\/actions\/runs\/\d+/.test(w.run ?? "")) errors.push("windows-smoke.json names no GitHub Actions run");
  }

  const b = readRecord(dir, "bench.json", errors);
  if (b) {
    if (b.base?.rev !== base || b.head?.rev !== head) errors.push(`bench.json compares ${short(b.base?.rev)} -> ${short(b.head?.rev)}, not ${short(base)} -> ${short(head)}`);
    if (b.verdict?.kind !== "compare" || b.verdict?.pass !== true) errors.push(`bench.json verdict is not a passing compare (${(b.verdict?.failures ?? []).join(", ") || "no verdict"})`);
  }
  return { ok: errors.length === 0, errors };
}

function readJson(p) {
  try { return JSON.parse(fs.readFileSync(p, "utf8")); } catch (e) { throw new Error(`cannot read ${p}: ${e.message}`); }
}

function flags(rest, names) {
  const o = {};
  for (let i = 0; i < rest.length; i++) {
    const k = rest[i].replace(/^--/, "");
    if (!rest[i].startsWith("--") || !names.includes(k) || i + 1 >= rest.length) throw new Error(`unexpected argument ${rest[i]}`);
    o[k] = rest[++i];
  }
  for (const n of names) if (!o[n]) throw new Error(`--${n} is required`);
  return o;
}

export function main(argv) {
  const [cmd, ...rest] = argv;
  try {
    if (cmd === "pins") {
      const o = flags(rest, ["components", "package"]);
      const version = readJson(o.package).version;
      const r = checkPins(readJson(o.components), version);
      for (const x of r.tracked) console.log(`TRACKED ${x.id} ${x.target} ${short(x.rev)} (other targets ${short(x.mainRev)}; release ${version} is before 0.6.0)`);
      for (const e of r.errors) console.log(`FAIL ${e}`);
      console.log(r.ok ? `PASS release ${version}` : `FAIL release ${version}: one rev of each component on every OS`);
      return r.ok ? 0 : 1;
    }
    if (cmd === "evidence") {
      const o = flags(rest, ["dir", "head", "base"]);
      const r = checkEvidence(o.dir, o.head, o.base);
      for (const e of r.errors) console.log(`MISSING ${e}`);
      console.log(r.ok ? `PASS ${short(o.head)}: one node rev on every OS (rules fingerprint = ${short(o.base)})` : `FAIL ${short(o.head)}: evidence incomplete`);
      return r.ok ? 0 : 1;
    }
    console.error("usage: reconverge.mjs pins --components <f> --package <f> | evidence --dir <d> --head <rev> --base <rev>");
    return 2;
  } catch (e) {
    console.error(String(e.message || e));
    return 2;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) process.exit(main(process.argv.slice(2)));
