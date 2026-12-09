#!/usr/bin/env node
// The network profile a release build targets (L0-WP24d): release/network-cut.json `profile`, which
// must also be the active profile in src-tauri/network/profiles.json. Release workflows read it here
// instead of typing a profile name, so a new genesis needs only the network cut.
//
//   node scripts/ci/release-network-profile.mjs [--want <name>] [--root <dir>]
//
// Prints the profile. --want (a workflow_dispatch input; empty means "the release's") must name it:
// an unknown profile, or a known one that is not this release's, exits 1 before anything builds.
// Data sources: release/network-cut.json, src-tauri/network/profiles.json.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export function releaseNetworkProfile(root, want = "") {
  const read = (rel) => JSON.parse(fs.readFileSync(path.join(root, rel), "utf8"));
  const cut = read("release/network-cut.json").profile;
  const profiles = read("src-tauri/network/profiles.json");
  const names = Object.keys(profiles.profiles || {});
  if (!cut || !names.includes(cut)) throw new Error(`release/network-cut.json profile '${cut}' is not a network profile in src-tauri/network/profiles.json`);
  if (profiles.active !== cut) throw new Error(`release/network-cut.json profile '${cut}' is not the active network profile '${profiles.active}'`);
  if (want) {
    if (!names.includes(want)) throw new Error(`'${want}' is not a network profile in src-tauri/network/profiles.json (known: ${names.join(", ")})`);
    if (want !== cut) throw new Error(`'${want}' is not this release's network profile '${cut}' (release/network-cut.json)`);
  }
  return cut;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const a = process.argv.slice(2);
  const opt = (k) => {
    const i = a.indexOf(k);
    return i >= 0 ? a[i + 1] || "" : "";
  };
  const root = opt("--root") ? path.resolve(opt("--root")) : path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
  try {
    process.stdout.write(releaseNetworkProfile(root, opt("--want")) + "\n");
  } catch (e) {
    process.stderr.write(`release-network-profile: ${e.message}\n`);
    process.exit(1);
  }
}
