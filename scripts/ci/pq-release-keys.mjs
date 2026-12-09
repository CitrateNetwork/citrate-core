#!/usr/bin/env node
// Owner decision 2026-12-07 (genesis gate): a signed release of 0.6.0 or later enforces
// Ed25519 + ML-DSA-65 dual signatures on the updater feed and the catalogs, so it must not be cut
// while src-tauri/src/lanes/l9/pq_release_keys.json is unpinned. release.yml runs this right
// after "Check the tag" (not in a dry run); release-windows.yml after "Check the release commit"
// (PQB-14; not in a build-stage probe). scripts/ci/release-pq-gates.test.mjs holds both to it. Unsigned QA builds (0.6.0-qa.N) are not gated.
//
// Usage: node scripts/ci/pq-release-keys.mjs <app version>
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const FORMAT = "citrate-core pq release keys v1";
const LEN = { ed25519: 32, ml_dsa_65: 1952 };

export function gateApplies(version) {
  const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(version);
  if (!m) return false; // a pre-release (0.6.0-qa.1) is an unsigned QA build
  const [maj, min] = [Number(m[1]), Number(m[2])];
  return maj > 0 || min >= 6;
}

/** null when the key set is pinned and well-formed; otherwise the reason. */
export function checkPinned(keys) {
  if (!keys || keys.format !== FORMAT) return `unknown key file format (want "${FORMAT}")`;
  for (const role of ["updater", "catalog"]) {
    const k = keys[role] ?? {};
    if (!k.ed25519 || !k.ml_dsa_65) return `${role} keys are not pinned (run the PQ key ceremony, then pin the public halves)`;
    for (const [alg, n] of Object.entries(LEN)) {
      const v = String(k[alg]);
      if (!/^[0-9a-f]+$/.test(v)) return `${role}.${alg} is not lower-case hex`;
      if (v.length !== 2 * n) return `${role}.${alg} must be ${n} bytes`;
    }
  }
  if (keys.updater.ed25519 === keys.catalog.ed25519 || keys.updater.ml_dsa_65 === keys.catalog.ml_dsa_65) {
    return "catalog keys must differ from the updater keys";
  }
  return null;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const version = process.argv[2];
  if (!version) {
    console.error("usage: pq-release-keys.mjs <app version>");
    process.exit(2);
  }
  if (!gateApplies(version)) {
    console.log(`pq release keys: not gated for ${version}`);
    process.exit(0);
  }
  const file = new URL("../../src-tauri/src/lanes/l9/pq_release_keys.json", import.meta.url);
  const why = checkPinned(JSON.parse(readFileSync(file, "utf8")));
  if (why) {
    console.error(`::error::refusing to cut ${version}: ${why} (src-tauri/src/lanes/l9/pq_release_keys.json)`);
    process.exit(1);
  }
  console.log(`pq release keys: pinned and well-formed for ${version}`);
}
