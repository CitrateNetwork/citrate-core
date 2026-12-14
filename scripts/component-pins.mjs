#!/usr/bin/env node
// Release component pins (release/components.json): the single record of where every bundled
// sidecar and model comes from (source repo + exact rev, build command, toolchain) and which bytes
// a release may ship for each target (sha256). scripts/build-component.sh reads it to build from
// the pinned rev and refuses to install bytes that do not match; release.yml stages only pinned
// bytes; `check` (run in CI) fails when the manifest, the build scripts, the bundle overlays, the
// runtime-deps pins, release.yml and the app's own model pin disagree.
//
// A digest lives in exactly one place: either the artifact's own `sha256`, or, for bytes uploaded
// to the `runtime-deps` prerelease, the line for its `runtime_deps_asset` in
// src-tauri/runtime-deps.sha256 (which release.yml verifies before staging).
//
// Usage:
//   node scripts/component-pins.mjs field <id> <dotted.path>   print one manifest value
//   node scripts/component-pins.mjs artifact <id> <target>     print the artifact record (JSON)
//   node scripts/component-pins.mjs rev <id> <target>          print the source rev for that target
//                                                              (source.target_revs, else source.rev)
//   node scripts/component-pins.mjs digest <id> <target>       print the pinned sha256; exit 1 if none
//   node scripts/component-pins.mjs pending                    list "<id> <target> <reason>" for every
//                                                              target whose pin waits on its builder
//   node scripts/component-pins.mjs check [--root <dir>]       consistency check (CI)
//   node scripts/component-pins.mjs sync-release [--root <dir>]
//                                                              write the version authority
//                                                              (src-tauri/tauri.conf.json `version`)
//                                                              into release/components.json `release`
//   node scripts/component-pins.mjs requires <id> --checkout <dir>
//                                                              the pinned rev contains every `requires`
//                                                              rev (git ancestry); exit 1 if not or unknown
//   node scripts/component-pins.mjs verify-bytes <id> <file>   the bytes carry every `requires` marker
//   node scripts/component-pins.mjs verify-staged <dir> <target>
//                                                              verify-bytes for every component with
//                                                              `requires`, staged as <dir>/<bin>-<target>
//   node scripts/component-pins.mjs verify-staged-digests <dir> <target> [--allow-unpinned]
//                                                              every component's staged <dir>/<bin>-<target>
//                                                              is its pinned bytes (sha256); fails closed on a
//                                                              mismatch, a missing file, or (without the flag)
//                                                              a target with no pin (L0-WP21m)
//
// `requires` (on a component) lists what citrate-core depends on in that component's source:
// [{ rev, marker, why }]. `rev` is the first source commit that has it, so the pinned source.rev
// must contain it; `marker` is a string the built bytes must contain (an env var or usage string
// only that code has). A re-pin to an older rev, or a stale runtime-deps upload, then fails closed.
// CITRATE_COMPONENTS_MANIFEST overrides the manifest path; the repo root is then the manifest's
// grandparent directory (<root>/release/components.json).
//
// Zero dependencies: node built-ins only (git for the `requires` ancestry check).

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HEX40 = /^[0-9a-f]{40}$/;
const HEX64 = /^[0-9a-f]{64}$/;
export const RUST_KINDS = new Set(["cargo"]);
export const KINDS = new Set(["cargo", "download", "manual"]);
// Scripts that build or fetch a bundled component and must go through the pinned engine.
const ENGINE = "scripts/build-component.sh";
const NON_COMPONENT_SCRIPTS = new Set(["scripts/build-bge-gguf.sh", ENGINE]);

const here = path.dirname(fileURLToPath(import.meta.url));

export function defaultManifestPath() {
  return process.env.CITRATE_COMPONENTS_MANIFEST || path.join(here, "..", "release", "components.json");
}

export function loadManifest(file = defaultManifestPath()) {
  const raw = fs.readFileSync(file, "utf8");
  return JSON.parse(raw);
}

/** Parse `shasum -a 256` lines: Map<asset, digest[]> (a list, so duplicates are visible). */
export function parsePins(text) {
  const pins = new Map();
  for (const line of text.split("\n")) {
    const m = /^([0-9a-f]{64})  (\S+)$/.exec(line);
    if (!m) continue;
    pins.set(m[2], [...(pins.get(m[2]) || []), m[1]]);
  }
  return pins;
}

function pinsFor(root) {
  const f = path.join(root, "src-tauri", "runtime-deps.sha256");
  return fs.existsSync(f) ? parsePins(fs.readFileSync(f, "utf8")) : new Map();
}

export function component(manifest, id) {
  const c = (manifest.components || []).find((x) => x.id === id) || (manifest.models || []).find((x) => x.id === id);
  if (!c) throw new Error(`no component '${id}' in the manifest`);
  return c;
}

export function getField(obj, dotted) {
  let v = obj;
  for (const k of dotted.split(".")) {
    if (v == null || typeof v !== "object" || !(k in v)) throw new Error(`no field '${dotted}'`);
    v = v[k];
  }
  return v;
}

/**
 * The source rev a component is built from for one target: `source.target_revs[target].rev` when
 * the component names a per-target rev (a fix that only that platform needs, so the other targets'
 * reviewed pins stay put), else `source.rev`. The bundled node never has one: every platform's
 * node must be the same consensus code (check refuses it).
 */
export function revFor(c, target) {
  const t = c && c.source && c.source.target_revs && c.source.target_revs[target];
  return (t && t.rev) || (c && c.source && c.source.rev);
}

/** The pinned sha256 for one component on one target, or throw (fail closed). */
export function pinnedDigest(manifest, pins, id, target) {
  const c = component(manifest, id);
  const a = (c.artifacts || {})[target];
  if (!a && c.pending && c.pending[target]) throw new Error(`'${id}' ${target}: pin pending: ${c.pending[target]}`);
  if (!a) throw new Error(`no pinned artifact for '${id}' on ${target}`);
  if (a.sha256) {
    if (!HEX64.test(a.sha256)) throw new Error(`'${id}' ${target}: sha256 is not 64 lowercase hex`);
    return a.sha256;
  }
  if (a.runtime_deps_asset) {
    const d = pins.get(a.runtime_deps_asset) || [];
    if (d.length !== 1) throw new Error(`'${id}' ${target}: runtime-deps asset ${a.runtime_deps_asset} is pinned ${d.length} times in src-tauri/runtime-deps.sha256`);
    return d[0];
  }
  throw new Error(`'${id}' ${target}: artifact has neither sha256 nor runtime_deps_asset`);
}

/**
 * Targets whose pin waits on another builder (the DGX records the Linux pins): `pending` on a
 * component maps a target to what is owed. Such a target has no artifact, so nothing builds or
 * stages it. Returns [{ id, target, reason }].
 */
export function pendingPins(manifest) {
  return (manifest.components || []).flatMap((c) => Object.entries(c.pending || {}).map(([target, reason]) => ({ id: c.id, target, reason })));
}

// ---------------------------------------------------------------------------------------------
// requires: what the app depends on in a component's source
// ---------------------------------------------------------------------------------------------

/** Shape errors of a component's `requires` list. */
export function requirementShapeErrors(c) {
  const errors = [];
  if (c.requires === undefined) return errors;
  if (!Array.isArray(c.requires) || c.requires.length === 0) return [`'${c.id}': requires must be a non-empty list`];
  for (const [i, r] of c.requires.entries()) {
    const at = `'${c.id}' requires[${i}]`;
    if (!HEX40.test((r && r.rev) || "")) errors.push(`${at}: rev must be a full 40-hex commit`);
    if (!(r && typeof r.marker === "string" && r.marker.length >= 8)) errors.push(`${at}: marker must be a string of at least 8 characters`);
    if (!(r && typeof r.why === "string" && r.why.trim())) errors.push(`${at}: why missing`);
  }
  return errors;
}

/**
 * Whether commit `rev` contains commit `ancestor` in the git checkout `dir`: true, false, or null
 * when it cannot tell (no checkout, or either commit is missing from it).
 */
export function revContains(dir, ancestor, rev) {
  if (!dir || !fs.existsSync(dir)) return null;
  const git = (args) => execFileSync("git", ["-C", dir, ...args], { stdio: "ignore" });
  try {
    git(["cat-file", "-e", `${ancestor}^{commit}`]);
    git(["cat-file", "-e", `${rev}^{commit}`]);
  } catch {
    return null;
  }
  try {
    git(["merge-base", "--is-ancestor", ancestor, rev]);
    return true;
  } catch (e) {
    if (e.status === 1) return false;
    return null;
  }
}

/**
 * Ancestry errors of a component's `requires` against a checkout of its source. With `strict`, a
 * checkout that cannot answer (missing, or without the commits) is an error too.
 */
export function requirementRevErrors(c, dir, { strict = false } = {}) {
  const errors = [];
  const rev = c.source && c.source.rev;
  for (const r of Array.isArray(c.requires) ? c.requires : []) {
    const has = revContains(dir, r.rev, rev);
    if (has === false) errors.push(`'${c.id}': pinned rev ${rev} predates ${r.rev}, which it requires (${r.why})`);
    else if (has === null && strict) errors.push(`'${c.id}': cannot tell whether ${rev} contains ${r.rev} (${r.why}): ${dir} lacks one of the commits`);
  }
  return errors;
}

/** Marker errors of built or staged bytes for one component. */
export function requirementByteErrors(c, file) {
  if (!fs.existsSync(file)) return [`'${c.id}': ${file} does not exist`];
  const bytes = fs.readFileSync(file);
  const errors = [];
  for (const r of Array.isArray(c.requires) ? c.requires : []) {
    if (!bytes.includes(Buffer.from(r.marker))) errors.push(`'${c.id}': ${file} does not carry ${r.marker}, so it predates ${r.rev} (${r.why})`);
  }
  return errors;
}

/** verify-bytes for every component with `requires`, staged as <dir>/<bin>-<target>. */
export function stagedRequirementErrors(manifest, dir, target) {
  const ext = target.includes("-windows-") ? ".exe" : "";
  return (manifest.components || [])
    .filter((c) => Array.isArray(c.requires) && c.requires.length)
    .flatMap((c) => requirementByteErrors(c, path.join(dir, `${path.basename(c.external_bin)}-${target}${ext}`)));
}

/**
 * L0-WP21m: the staged sidecars are the pinned bytes. For every component, the file
 * <dir>/<bin>-<target>[.exe] must hash to the pin for that target (pinnedDigest). A target with no
 * pin (pending, or no artifact) is an error unless `allowUnpinned` (a QA build that publishes
 * nothing builds those from source); it is then listed in `unpinned`. Returns { errors, unpinned, ok }.
 */
export function stagedDigestErrors(manifest, pins, dir, target, { allowUnpinned = false } = {}) {
  const ext = target.includes("-windows-") ? ".exe" : "";
  const errors = [];
  const unpinned = [];
  const ok = [];
  for (const c of manifest.components || []) {
    if (!c.external_bin) continue;
    const file = path.join(dir, `${path.basename(c.external_bin)}-${target}${ext}`);
    const a = (c.artifacts || {})[target];
    // ACP-061: a component that does not ship on this target (skip_targets) is not staged here.
    if (!a && c.skip_targets && c.skip_targets[target]) continue;
    if (!a) {
      if (allowUnpinned) unpinned.push(c.id);
      else errors.push(`'${c.id}' ${target}: no pinned bytes for this target (${(c.pending && c.pending[target]) || "no artifact"}); a release stages only pinned bytes`);
      continue;
    }
    let want;
    try {
      want = pinnedDigest(manifest, pins, c.id, target);
    } catch (e) {
      errors.push(e instanceof Error ? e.message : String(e));
      continue;
    }
    if (!fs.existsSync(file)) {
      errors.push(`'${c.id}' ${target}: ${file} was not staged`);
      continue;
    }
    const got = createHash("sha256").update(fs.readFileSync(file)).digest("hex");
    if (got !== want) errors.push(`'${c.id}' ${target}: staged ${file} is not the pinned bytes (sha256 ${got}, pin ${want})`);
    else ok.push(c.id);
  }
  return { errors, unpinned, ok };
}

// ---------------------------------------------------------------------------------------------
// check
// ---------------------------------------------------------------------------------------------

function readIf(f) {
  return fs.existsSync(f) ? fs.readFileSync(f, "utf8") : null;
}

/**
 * The Cargo.toml of every workspace member (root Cargo.toml `members`), and src-tauri's, which the
 * app's chain crates live in. Every one of them builds against the bundled node's chain rev.
 */
export function workspaceManifests(root) {
  const ws = readIf(path.join(root, "Cargo.toml")) || "";
  const list = /^members\s*=\s*\[([^\]]*)\]/m.exec(ws);
  const members = list ? [...list[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]) : [];
  return [...new Set(["src-tauri", ...members])].map((d) => `${d}/Cargo.toml`);
}

/** externalBin entries of every src-tauri/tauri*.conf.json overlay. */
export function overlayExternalBins(root) {
  const dir = path.join(root, "src-tauri");
  const bins = new Map(); // bin -> [overlay files]
  for (const f of fs.readdirSync(dir).filter((n) => /^tauri.*\.conf\.json$/.test(n)).sort()) {
    const j = JSON.parse(fs.readFileSync(path.join(dir, f), "utf8"));
    for (const b of (j.bundle && j.bundle.externalBin) || []) bins.set(b, [...(bins.get(b) || []), f]);
  }
  return bins;
}

/** Asset names listed in release.yml's runtime-deps ASSETS arrays (lines that are one bare token). */
export function releaseAssets(text) {
  const out = [];
  let inArr = false;
  for (const line of text.split("\n")) {
    if (/ASSETS(\+)?=\($/.test(line.trim())) {
      inArr = true;
      continue;
    }
    if (inArr && line.trim() === ")") {
      inArr = false;
      continue;
    }
    if (inArr) {
      const t = line.trim();
      if (t && !t.startsWith("#")) out.push(t);
    }
  }
  return out;
}

/** The workflow's steps as text blocks (each starts at a `      - ` line under `steps:`). */
export function workflowSteps(text) {
  const steps = [];
  let cur = null;
  for (const line of text.split("\n")) {
    if (/^ {6}- /.test(line)) {
      if (cur) steps.push(cur.join("\n"));
      cur = [line];
    } else if (cur && (/^ {8}/.test(line) || line.trim() === "")) cur.push(line);
    else if (cur) {
      steps.push(cur.join("\n"));
      cur = null;
    }
  }
  if (cur) steps.push(cur.join("\n"));
  return steps;
}

// The targets release.yml builds a bundle for: macOS arm64 (release-macos-arm, macos-15) and Linux
// aarch64 (release-linux-aarch64, ubuntu-24.04-arm). Linux x86_64 is still built on its own host
// (docs/RELEASE_LINUX.md), so its pins stay inline and release.yml does not stage it.
export const MAC_TARGET = "aarch64-apple-darwin";
export const RELEASE_TARGETS = [MAC_TARGET, "aarch64-unknown-linux-gnu"];
/** ACP-061: the bundle overlays of the OS a skippable target ships on (skip_targets). */
export const SKIP_OVERLAY_OS = [[/-pc-windows-msvc$/, /windows/]];
// Hosted runner images GitHub has retired: a job on one is never started, so a tag push would
// build and publish nothing (macos-14 stopped in 2026-11: "The configuration
// 'macos-14-arm64-us-default' is not supported").
const RETIRED_RUNNER = /^(macos-1[0-4](-.*)?|ubuntu-(18|20)\.04(-.*)?)$/;

// The dry-run contract of release.yml: a dry run is only ever a manual dispatch with dry_run, every
// step that signs, notarizes or publishes is skipped in a dry run, and the dry-run-only steps read
// no secret but the job's own GITHUB_TOKEN.
const DRY_RUN_ENV = "DRY_RUN: ${{ github.event_name == 'workflow_dispatch' && inputs.dry_run == true }}";
// L0-WP21m: true for a release run, and for a dry run unless dry_run_stage is build.
export const STAGE_PINNED_ENV = "STAGE_PINNED: ${{ github.event_name != 'workflow_dispatch' || inputs.dry_run != true || inputs.dry_run_stage == 'pinned' }}";

/** The workflow_dispatch input dry_run_stage exists and defaults to pinned. */
export function stagePinnedErrors(text, name) {
  const i = text.indexOf("\n      dry_run_stage:\n");
  if (i < 0) return [`${name}: no workflow_dispatch input dry_run_stage (build | pinned)`];
  const block = text.slice(i + 1).split("\n").slice(1).filter((l, k, a) => a.slice(0, k + 1).every((x) => /^ {8}/.test(x) || !x.trim())).join("\n");
  return /^ {8}default: pinned\s*$/m.test(block) ? [] : [`${name}: dry_run_stage must default to pinned (a release candidate stages the pinned bytes)`];
}
// A step that loads from the citrate-release vault (the `release` environment's 1Password service
// account) or reads what it loaded is a signing step too.
const PUBLISHES = /tauri-apps\/tauri-action|gh release (create|edit|upload|delete)|secrets\.(TAURI_SIGNING|APPLE_|KEYCHAIN|OP_SERVICE_ACCOUNT_TOKEN)|1password\/load-secrets-action|op:\/\/citrate-release\/|steps\.op\.outputs\./;
export function dryRunGuardErrors(text) {
  const errors = [];
  if (!text.includes(DRY_RUN_ENV)) errors.push(`release.yml must set job env ${DRY_RUN_ENV}`);
  for (const step of workflowSteps(text)) {
    const name = (/name: (.*)/.exec(step) || [])[1] || step.split("\n")[0].trim();
    const ifLine = (/^ {8}if: (.*)$/m.exec(step) || [])[1] || "";
    if (PUBLISHES.test(step) && !ifLine.includes("env.DRY_RUN != 'true'")) errors.push(`release.yml step '${name}' signs or publishes but is not guarded by env.DRY_RUN != 'true'`);
    if (ifLine.includes("env.DRY_RUN == 'true'")) {
      // The job's own token, and the optional federation read token in a step that only clones.
      const allowed = new Set(["secrets.GITHUB_TOKEN", ...(/^Clone /.test(name) ? ["secrets.CITRATE_CHAIN_READ_TOKEN"] : [])]);
      for (const s of step.match(/secrets\.[A-Z_]+/g) || []) if (!allowed.has(s)) errors.push(`release.yml dry-run step '${name}' reads ${s}`);
      if (/gh release (create|edit|upload|delete)/.test(step)) errors.push(`release.yml dry-run step '${name}' writes a release`);
    }
  }
  return errors;
}

// 053-UPDATER decision 2: from 0.5.3 the GitHub release carries only latest.json, the checksums
// and the signatures, and the release ceremony puts them there. Installers and update files never
// go to a GitHub release (this repository is public, and a release asset is permanent). So no
// release.yml step creates, edits or uploads to a release (tauri-action does all three), and no job
// may write the repository's contents (which includes its releases).
const RELEASE_WRITE = /tauri-apps\/tauri-action|softprops\/action-gh-release|ncipollo\/release-action|gh release (create|upload|edit|delete)|gh api [^\n]*\/releases/;
export function releaseUploadErrors(text) {
  const errors = [];
  for (const step of workflowSteps(text)) {
    const name = (/name: (.*)/.exec(step) || [])[1] || step.split("\n")[0].trim();
    const code = step.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
    if (RELEASE_WRITE.test(code)) errors.push(`release.yml step '${name}' writes to a GitHub release; installers and update files go to workflow artifacts, the ceremony publishes (053-UPDATER decision 2)`);
  }
  for (const m of text.matchAll(/^\s*contents:\s*write\b.*$/gm)) errors.push(`release.yml grants contents: write (it may create GitHub releases; 053-UPDATER decision 2): '${m[0].trim()}'`);
  return errors;
}

// The bundled node is one consensus: a per-target node rev is allowed only as the base rev
// (source.rev) plus commits that touch no consensus path, so the platforms still run the same
// consensus code (owner 2026-11-24, Windows 0.5.9: #492's fd_limit did not compile on Windows).
// scripts/build-sidecar.sh enforces the "no consensus path" half against the checkout at build time
// (NODE_CONSENSUS_PATHS); here: the record names its base, and a PINNED target rev carries the proof
// that the built node is the same consensus: the fingerprint `citrate consensus --json` reported on
// that platform's binary, equal to the network cut's, and the smoke run that saw the cut's genesis.
// LQ-WP06: the list is class A (rules) of release/chain-touch.json, its one source (Rule 9). Output
// as prefixes for build-sidecar.sh's `case "$f" in "$pfx"*`: a glob (node/src/finality_*.rs) is cut
// at its first wildcard, which only widens what is refused. A leading `**/` (any directory, as in
// **/.cargo/config.toml) cannot be a prefix: it is dropped, so the root-level path is refused here,
// and a nested one is refused by nodeTargetRevErrors' source fingerprint (class A hashes it).
export const consensusPrefix = (p) => p.replace(/^(\*\*\/)+/, "").split(/[*?]/)[0];
// Also the crates the source fingerprint promotes to class A (linked by the node, in neither class),
// from every committed record's `promoted` list (release/evidence/chain/<rev12>/source-fingerprint.json).
export function promotedDirs(evidence = path.join(here, "..", "release", "evidence", "chain")) {
  const out = [];
  for (const d of fs.existsSync(evidence) ? fs.readdirSync(evidence).sort() : []) {
    const f = path.join(evidence, d, "source-fingerprint.json");
    const t = readIf(f);
    if (t === null) continue;
    let p;
    try { p = JSON.parse(t).promoted ?? []; } catch (e) { throw new Error(`${f}: unreadable (${e.message})`); }
    if (!Array.isArray(p) || !p.every((x) => typeof x === "string" && /^[\w.-]+(\/[\w.-]+)*\/$/.test(x))) throw new Error(`${f}: promoted must be a list of directory paths ending in /`);
    out.push(...p);
  }
  return out;
}
export function nodeConsensusPaths(map = path.join(here, "..", "release", "chain-touch.json"), evidence = undefined) {
  const a = JSON.parse(fs.readFileSync(map, "utf8")).classes.A.paths;
  const out = [...new Set([...a.map(consensusPrefix), ...promotedDirs(evidence)])];
  if (out.some((p) => p === "")) throw new Error(`${map}: a class A path starts with a wildcard; it would match every file`);
  return out;
}
// Computed when asked (node-consensus-paths), so one bad evidence file cannot break the other commands.
const SOURCE_FP = path.join(here, "ci", "lq", "consensus-source-fingerprint.py");
// LQ-WP06 source fingerprint of rev against base (scripts/ci/lq/consensus-source-fingerprint.py):
// the parsed JSON, null when the checkout does not have both revs (lenient like revContains), or
// { error } when it cannot be computed.
export function sourceFingerprint(dir, rev, base) {
  if (!dir || !fs.existsSync(dir)) return null;
  const python = process.platform === "win32" ? "python" : "python3";
  try {
    return JSON.parse(execFileSync(python, ["-I", SOURCE_FP, "--chain", dir, "--rev", rev, "--base", base, "--json"], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }));
  } catch (e) {
    if (e.status === 3) return null;
    return { error: String((e.stderr || e.message || "").toString().trim()) };
  }
}
export function nodeTargetRevErrors(c, t, tr, root) {
  const errors = [];
  const at = `'citrate-node' ${t}`;
  if (!tr || typeof tr !== "object") return [`${at}: source.target_revs entry must be { rev, why, base }`];
  if (tr.base !== c.source.rev) errors.push(`${at}: a node target rev must name its base (base = source.rev ${c.source.rev}), got ${tr.base}`);
  const cut = readIf(path.join(root, "release", "network-cut.json"));
  const want = cut ? JSON.parse(cut).consensusFingerprint : null;
  const FP = /^0x[0-9a-f]{32}$/;
  // The chain's fingerprint hashes git_sha with every consensus input, so a node built from another
  // rev reports another fingerprint even when its consensus is the base's. The proof is the
  // reported fingerprint recomputed with git_sha = the base (scripts/ci/consensus-fingerprint.py,
  // a required smoke check): it must be the cut's.
  if ((c.artifacts || {})[t]) {
    if (!FP.test(tr.consensusFingerprint || "")) errors.push(`${at}: a pinned node target rev needs consensusFingerprint, the fingerprint the built binary reports`);
    if (!want || tr.baseEquivalentFingerprint !== want) errors.push(`${at}: a pinned node target rev needs baseEquivalentFingerprint (its fingerprint recomputed with git_sha = the base) equal to release/network-cut.json's (${want}), got ${tr.baseEquivalentFingerprint}`);
    if (!/^https:\/\/github\.com\/CitrateNetwork\/citrate-core\/actions\/runs\/\d+/.test(tr.smokeRun || "")) errors.push(`${at}: a pinned node target rev needs smokeRun, the release-windows run whose smoke test saw the cut's genesis and checked the recomputed fingerprint`);
  } else if (tr.baseEquivalentFingerprint !== undefined && tr.baseEquivalentFingerprint !== want) {
    errors.push(`${at}: baseEquivalentFingerprint ${tr.baseEquivalentFingerprint} is not the network cut's (${want})`);
  }
  if (tr.consensusFingerprint !== undefined && tr.consensusFingerprint === want && tr.rev !== c.source.rev) {
    errors.push(`${at}: consensusFingerprint equals the base's, which a binary of another rev cannot report (the fingerprint hashes git_sha); record what the binary reported`);
  }
  if (tr.rulesSourceFingerprint !== undefined && !/^0x[0-9a-f]{64}$/.test(tr.rulesSourceFingerprint)) errors.push(`${at}: rulesSourceFingerprint must be 0x + 64 hex (consensus-source-fingerprint.py rules_fp)`);
  // LQ-WP06, the proof CI can check without a chain checkout: the committed source fingerprint of the
  // target rev against the pinned base, with equal rules (lq / chain-touch recomputes the record).
  if (HEX40.test(tr.rev || "")) {
    const recPath = path.join(root, "release", "evidence", "chain", tr.rev.slice(0, 12), "source-fingerprint.json");
    const text = readIf(recPath);
    let rec = null;
    try { rec = text === null ? null : JSON.parse(text); } catch { rec = { unreadable: true }; }
    if (rec === null) errors.push(`${at}: no committed source fingerprint for ${tr.rev} (release/evidence/chain/${tr.rev.slice(0, 12)}/source-fingerprint.json, consensus-source-fingerprint.py --rev ${tr.rev} --base ${c.source.rev})`);
    else if (rec.unreadable) errors.push(`${at}: release/evidence/chain/${tr.rev.slice(0, 12)}/source-fingerprint.json is unreadable (fail closed)`);
    else if (rec.rev !== tr.rev) errors.push(`${at}: the committed source fingerprint is not for ${tr.rev} (it names ${rec.rev})`);
    else if (!rec.base || rec.base.rev !== c.source.rev) errors.push(`${at}: the committed source fingerprint is not against the base ${c.source.rev} (it names ${rec.base && rec.base.rev})`);
    else if (rec.base.rules_equal !== true || typeof rec.rules_fp !== "string" || rec.rules_fp !== rec.base.rules_fp) errors.push(`${at}: the committed source fingerprint says the rules differ from the base (${rec.rules_fp} vs ${rec.base.rules_fp}); a per-target rev must be the base's consensus source`);
    else if (tr.rulesSourceFingerprint !== undefined && tr.rulesSourceFingerprint !== rec.rules_fp) errors.push(`${at}: rulesSourceFingerprint ${tr.rulesSourceFingerprint} is not the committed record's (${rec.rules_fp})`);
  }
  if (c.source.checkout) {
    const dir = path.join(root, "..", c.source.checkout);
    if (HEX40.test(tr.rev || "") && revContains(dir, c.source.rev, tr.rev) === false) errors.push(`${at}: target rev ${tr.rev} does not descend from the base ${c.source.rev}`);
    // LQ-WP06: the target rev's consensus source (class A of release/chain-touch.json, the node's
    // Cargo.lock closure, the toolchain) must be the base's.
    const sfp = HEX40.test(tr.rev || "") ? sourceFingerprint(dir, tr.rev, c.source.rev) : null;
    if (sfp && sfp.error) errors.push(`${at}: cannot compute the source fingerprint of ${tr.rev}: ${sfp.error}`);
    else if (sfp) {
      if (!sfp.base.rules_equal) errors.push(`${at}: target rev ${tr.rev} changes the consensus source relative to the base ${c.source.rev} (rules_fp ${sfp.rules_fp} != ${sfp.base.rules_fp}; class A: ${sfp.base.changed.A.join(", ")})`);
      if (tr.rulesSourceFingerprint !== undefined && tr.rulesSourceFingerprint !== sfp.rules_fp) errors.push(`${at}: rulesSourceFingerprint ${tr.rulesSourceFingerprint} is not the target rev's (${sfp.rules_fp})`);
    }
  }
  return errors;
}

// ---------------------------------------------------------------------------------------------
// Version authority (B16; owner 2026-12-09, round 7 item 7)
// ---------------------------------------------------------------------------------------------
// src-tauri/tauri.conf.json `version` is the ONE place the app version is set: installer names,
// the in-app version and the updater feed follow it. release/components.json `release` (the bundle
// version macOS packaged acceptance expects, scripts/ci/macos-acceptance.mjs releaseBundleSpec) is
// generated from it by `sync-release`, and the hand-kept copies the toolchains need (package.json,
// package-lock.json root and packages[""], src-tauri/Cargo.toml, the citrate-core entry of
// Cargo.lock) must equal it. `check` fails on any difference, so a partial bump cannot reach a
// release. Data source: those files in the checkout; nothing else holds a version string.

export const VERSION_AUTHORITY = "src-tauri/tauri.conf.json";
const APP_VERSION = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;
// The top-level `release` line of release/components.json (two-space JSON; no component has one).
const RELEASE_LINE = /^( {2}"release": )"([^"]*)"/m;

/** The authority's version, or throw. */
export function authorityVersion(root) {
  const conf = JSON.parse(fs.readFileSync(path.join(root, VERSION_AUTHORITY), "utf8"));
  if (typeof conf.version !== "string") throw new Error(`${VERSION_AUTHORITY} has no version`);
  return conf.version;
}

/** Each copy of the app version that differs from the authority (empty = converged). */
export function versionAuthorityErrors(root) {
  const errors = [];
  let v;
  try {
    v = authorityVersion(root);
  } catch (e) {
    return [`cannot read the version authority: ${e.message}`];
  }
  if (!APP_VERSION.test(v)) errors.push(`${VERSION_AUTHORITY} version '${v}' is not x.y.z[-pre]`);
  const differs = (label, got) => {
    if (got !== v) errors.push(`${label} version '${got}' is not the ${VERSION_AUTHORITY} version '${v}'`);
  };
  const json = (rel) => JSON.parse(fs.readFileSync(path.join(root, rel), "utf8"));
  try {
    const m = json("release/components.json");
    if (m.release !== v) errors.push(`release/components.json release '${m.release}' is not the ${VERSION_AUTHORITY} version '${v}' (run: node scripts/component-pins.mjs sync-release)`);
  } catch (e) {
    errors.push(`cannot read release/components.json: ${e.message}`);
  }
  try {
    differs("package.json", json("package.json").version);
  } catch (e) {
    errors.push(`cannot read package.json: ${e.message}`);
  }
  try {
    const lock = json("package-lock.json");
    differs("package-lock.json", lock.version);
    differs('package-lock.json packages[""]', ((lock.packages || {})[""] || {}).version);
  } catch (e) {
    errors.push(`cannot read package-lock.json: ${e.message}`);
  }
  const toml = readIf(path.join(root, "src-tauri", "Cargo.toml"));
  const pkg = toml && /^\[package\]\s*$([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(toml);
  const tv = pkg && /^version\s*=\s*"([^"]*)"/m.exec(pkg[1]);
  if (!tv) errors.push("src-tauri/Cargo.toml has no [package] version");
  else differs("src-tauri/Cargo.toml", tv[1]);
  const lockText = readIf(path.join(root, "Cargo.lock"));
  const entries = lockText ? [...lockText.matchAll(/^\[\[package\]\]\nname = "citrate-core"\nversion = "([^"]*)"/gm)] : [];
  if (entries.length !== 1) errors.push(`Cargo.lock has ${entries.length} citrate-core entries (want exactly 1)`);
  else differs("Cargo.lock citrate-core", entries[0][1]);
  for (const n of fs.readdirSync(path.join(root, "src-tauri")).filter((x) => /^tauri\..+\.conf\.json$/.test(x)).sort()) {
    const rel = `src-tauri/${n}`;
    let o;
    try {
      o = json(rel);
    } catch (e) {
      errors.push(`cannot read ${rel}: ${e.message}`);
      continue;
    }
    if (o && Object.prototype.hasOwnProperty.call(o, "version")) errors.push(`${rel} sets "version"; only ${VERSION_AUTHORITY} may`);
  }
  return errors;
}

/** Write the authority's version into release/components.json `release` (that one line only). */
export function syncRelease(root) {
  const to = authorityVersion(root);
  if (!APP_VERSION.test(to)) throw new Error(`${VERSION_AUTHORITY} version '${to}' is not x.y.z[-pre]`);
  const mf = path.join(root, "release", "components.json");
  const text = fs.readFileSync(mf, "utf8");
  const hits = text.match(new RegExp(RELEASE_LINE.source, "gm")) || [];
  if (hits.length !== 1) throw new Error(`release/components.json has ${hits.length} top-level release lines (want exactly 1)`);
  const from = RELEASE_LINE.exec(text)[2];
  if (JSON.parse(text).release !== from) throw new Error("release/components.json: the release line is not the top-level release");
  if (from === to) return { from, to, changed: false };
  fs.writeFileSync(mf, text.replace(RELEASE_LINE, `$1"${to}"`));
  return { from, to, changed: true };
}

export function check(root) {
  const errors = [];
  const err = (m) => errors.push(m);
  const mf = path.join(root, "release", "components.json");
  let m;
  try {
    m = JSON.parse(fs.readFileSync(mf, "utf8"));
  } catch (e) {
    return [`cannot read ${mf}: ${e.message}`];
  }
  if (m.version !== 1) err("manifest version must be 1");
  for (const e of versionAuthorityErrors(root)) err(e);
  const tc = m.toolchain && m.toolchain.rust;
  if (!tc || !/^\d+\.\d+\.\d+$/.test(tc)) err("toolchain.rust must be an exact x.y.z version");
  const pins = pinsFor(root);
  const comps = m.components || [];
  const ids = new Set();
  for (const c of [...comps, ...(m.models || [])]) {
    if (ids.has(c.id)) err(`duplicate id '${c.id}'`);
    ids.add(c.id);
  }

  // Federation drift is recorded, never silent.
  for (const c of comps) {
    const fed = c.federation;
    if (!fed) {
      err(`'${c.id}': no federation record (status match | drift | not-pinned)`);
      continue;
    }
    if (!["match", "drift", "not-pinned"].includes(fed.status)) err(`'${c.id}': federation.status must be match, drift or not-pinned`);
    if (fed.status === "match" && fed.rev !== (c.source && c.source.rev)) err(`'${c.id}': federation.status is match but federation.rev ${fed.rev} != source.rev ${c.source && c.source.rev}`);
    if (fed.status !== "match" && !(fed.note && fed.note.trim())) err(`'${c.id}': federation ${fed.status} needs a note`);
  }

  // Every component: kind, source, artifacts.
  for (const c of comps) {
    const b = c.build || {};
    if (!KINDS.has(b.kind)) {
      err(`'${c.id}': build.kind must be one of ${[...KINDS].join(", ")}`);
      continue;
    }
    const src = c.source || {};
    if (!src.repo) err(`'${c.id}': source.repo missing`);
    if (b.kind === "cargo" || b.kind === "manual") {
      if (!HEX40.test(src.rev || "")) err(`'${c.id}': source.rev must be a full 40-hex commit (got '${src.rev}')`);
    }
    if (b.kind === "cargo") {
      if (!src.checkout) err(`'${c.id}': source.checkout (the sibling checkout dir name) missing`);
      if (!b.package || !b.bin) err(`'${c.id}': cargo build needs package and bin`);
    }
    if (b.kind === "download" && !src.version) err(`'${c.id}': download source needs version`);
    if ("toolchain" in b && !/^\d+\.\d+\.\d+$/.test(String(b.toolchain))) err(`'${c.id}': build.toolchain must be an exact x.y.z version`);
    if ("reproducible" in b) {
      if (typeof b.reproducible !== "boolean") err(`'${c.id}': build.reproducible must be true or false`);
      else if (b.kind !== "cargo") err(`'${c.id}': build.reproducible applies only to cargo builds`);
    }
    if (b.kind === "manual" && !(b.doc && fs.existsSync(path.join(root, b.doc.split("#")[0])))) err(`'${c.id}': manual build needs an existing build.doc`);
    if (b.script && !fs.existsSync(path.join(root, b.script))) err(`'${c.id}': build.script ${b.script} does not exist`);
    const arts = c.artifacts || {};
    if (Object.keys(arts).length === 0) err(`'${c.id}': no artifacts`);
    for (const [t, a] of Object.entries(arts)) {
      const has = ["sha256", "runtime_deps_asset"].filter((k) => a[k]);
      if (has.length !== 1) err(`'${c.id}' ${t}: exactly one of sha256 or runtime_deps_asset (got ${has.join(", ") || "none"})`);
      if (!a.evidence || !String(a.evidence).trim()) err(`'${c.id}' ${t}: evidence missing (where these bytes were built or shipped)`);
      let digest;
      try {
        digest = pinnedDigest(m, pins, c.id, t);
      } catch (e) {
        err(e.message);
      }
      // Non-node Unix sidecars can qualify the rev-based name with the exact checksum.
      const asset = a.runtime_deps_asset;
      if (b.kind === "cargo" && asset) {
        const want = `${path.basename(c.external_bin || "")}-${t}-${(revFor(c, t) || "").slice(0, 12)}`;
        const prefix = `${want}-sha256-`;
        if (c.id !== "citrate-node" && /-(apple-darwin|unknown-linux-gnu)$/.test(t) &&
            typeof asset === "string" && asset.startsWith(prefix) && HEX64.test(asset.slice(prefix.length))) {
          if (asset.slice(prefix.length) !== digest) err(`'${c.id}' ${t}: runtime-deps asset ${asset} does not match its pinned SHA-256 ${digest}`);
        } else if (asset !== want) {
          err(`'${c.id}' ${t}: runtime-deps asset ${asset} is not the build of the pinned rev (expected ${want})`);
        }
      }
      if (b.kind === "download") {
        if (!/^https:\/\//.test(a.url || "")) err(`'${c.id}' ${t}: download url must be https`);
        if (!HEX64.test(a.archive_sha256 || "")) err(`'${c.id}' ${t}: archive_sha256 missing or not 64 hex`);
        if (!a.member) err(`'${c.id}' ${t}: archive member path missing`);
        if (a.url && src.version && !a.url.includes(src.version)) err(`'${c.id}' ${t}: url does not name version ${src.version}`);
      }
    }
  }

  // `source.target_revs`: a per-target source rev, each a full commit with the reason it differs
  // from source.rev, and (where the source checkout sits beside this repo) containing every rev the
  // app requires. Never for the bundled node: a node on another rev is another consensus.
  for (const c of comps) {
    const trs = c.source && c.source.target_revs;
    if (trs === undefined) continue;
    if (!trs || typeof trs !== "object" || Array.isArray(trs)) {
      err(`'${c.id}': source.target_revs must map a target to { rev, why }`);
      continue;
    }
    for (const [t, tr] of Object.entries(trs)) {
      if (c.id === "citrate-node") for (const e of nodeTargetRevErrors(c, t, tr, root)) err(e);
      if (!HEX40.test((tr && tr.rev) || "")) err(`'${c.id}' ${t}: source.target_revs rev must be a full 40-hex commit`);
      if (!(tr && typeof tr.why === "string" && tr.why.trim())) err(`'${c.id}' ${t}: source.target_revs needs a why`);
      if (tr && tr.rev === c.source.rev) err(`'${c.id}' ${t}: source.target_revs rev equals source.rev; drop the entry`);
      if (c.requires && c.source.checkout && tr && HEX40.test(tr.rev || "")) {
        const dir = path.join(root, "..", c.source.checkout);
        for (const r of c.requires) {
          if (revContains(dir, r.rev, tr.rev) === false) err(`'${c.id}' ${t}: target rev ${tr.rev} predates ${r.rev}, which it requires (${r.why})`);
        }
      }
    }
  }

  // `pending`: a target waiting on its builder is named with what is owed, is never also pinned,
  // and is never the macOS target (the release Mac records that one, and release.yml stages it).
  for (const c of comps) {
    if (c.pending === undefined) continue;
    if (!c.pending || typeof c.pending !== "object" || Array.isArray(c.pending)) {
      err(`'${c.id}': pending must map a target to a reason`);
      continue;
    }
    for (const [t, reason] of Object.entries(c.pending)) {
      if ((c.artifacts || {})[t]) err(`'${c.id}' ${t}: pinned and pending at once`);
      if (typeof reason !== "string" || !reason.trim()) err(`'${c.id}' ${t}: pending needs a reason (who builds it and how)`);
      if (t === "aarch64-apple-darwin") err(`'${c.id}' ${t}: may not be pending (the release Mac records the macOS pin)`);
    }
  }

  // `requires`: well formed, and (where a checkout of the source sits beside this repo, as on the
  // release Mac) the pinned rev contains each required rev. build-component.sh checks the
  // ancestry strictly, and the built and staged bytes for the markers.
  for (const c of comps) {
    for (const e of requirementShapeErrors(c)) err(e);
    if (c.requires && c.source && c.source.checkout) for (const e of requirementRevErrors(c, path.join(root, "..", c.source.checkout))) err(e);
  }

  // Overlay coverage: every externalBin of every overlay is a component, and vice versa.
  const bins = overlayExternalBins(root);
  const byBin = new Map(comps.map((c) => [c.external_bin, c]));
  for (const [bin, files] of bins) if (!byBin.has(bin)) err(`externalBin ${bin} (${files.join(", ")}) has no component in release/components.json`);
  for (const c of comps) if (!bins.has(c.external_bin)) err(`'${c.id}': external_bin ${c.external_bin} is in no bundle overlay`);

  // `skip_targets` (ACP-061): a target a component does not ship on, with the reason. Never also
  // pinned or pending there, never a release target of release.yml (those stage every component),
  // and no bundle overlay for that OS lists the component's externalBin.
  for (const c of comps) {
    if (c.skip_targets === undefined) continue;
    if (!c.skip_targets || typeof c.skip_targets !== "object" || Array.isArray(c.skip_targets)) {
      err(`'${c.id}': skip_targets must map a target to a reason`);
      continue;
    }
    for (const [t, reason] of Object.entries(c.skip_targets)) {
      if (typeof reason !== "string" || !reason.trim()) err(`'${c.id}' ${t}: skip_targets needs a reason`);
      if ((c.artifacts || {})[t]) err(`'${c.id}' ${t}: pinned and skipped at once`);
      if (c.pending && c.pending[t]) err(`'${c.id}' ${t}: pending and skipped at once`);
      if (RELEASE_TARGETS.includes(t)) err(`'${c.id}' ${t}: a release target ships every component; it cannot be skipped`);
      const os = SKIP_OVERLAY_OS.find(([re]) => re.test(t));
      if (!os) {
        err(`'${c.id}' ${t}: skip_targets names a target with no known bundle overlay`);
        continue;
      }
      for (const [bin, files] of bins) {
        if (bin === c.external_bin && files.some((f) => os[1].test(f))) err(`'${c.id}' ${t}: skipped, but ${files.filter((f) => os[1].test(f)).join(", ")} lists ${bin}`);
      }
    }
  }

  // Build scripts: each scripts/build-*.sh that builds a component delegates to the pinned engine
  // and never runs cargo or a download itself (the class of bug: building whatever HEAD a local
  // checkout is on, with no digest check).
  const scriptsDir = path.join(root, "scripts");
  const rel = (n) => `scripts/${n}`;
  const buildScripts = fs.existsSync(scriptsDir) ? fs.readdirSync(scriptsDir).filter((n) => /^build-.*\.sh$/.test(n)).map(rel) : [];
  if (!buildScripts.includes(ENGINE)) err(`${ENGINE} is missing`);
  for (const s of buildScripts) {
    if (NON_COMPONENT_SCRIPTS.has(s)) continue;
    const text = fs.readFileSync(path.join(root, s), "utf8");
    const code = text.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
    const m2 = /build-component\.sh"?\s+([a-z0-9.-]+)/.exec(code);
    if (!m2) err(`${s} does not delegate to ${ENGINE} <id>`);
    else if (!ids.has(m2[1])) err(`${s} builds unknown component '${m2[1]}'`);
    else if ((component(m, m2[1]).build || {}).script !== s) err(`${s} builds '${m2[1]}' but the manifest names ${(component(m, m2[1]).build || {}).script} as its script`);
    if (/\bcargo\s+build\b/.test(code)) err(`${s} runs cargo build itself; only ${ENGINE} builds (from the pinned rev)`);
    if (/\b(curl|wget)\b/.test(code)) err(`${s} downloads itself; only ${ENGINE} fetches (and verifies) a component`);
    if (/rev-parse --short HEAD/.test(code)) err(`${s} records a checkout HEAD as provenance; the pinned rev is the provenance`);
  }
  for (const c of comps) {
    if (c.build && c.build.script && !c.build.script.startsWith("scripts/")) err(`'${c.id}': build.script must live in scripts/`);
  }

  // release.yml stages exactly the pinned bytes for each target it builds (RELEASE_TARGETS): every
  // runtime-deps asset it downloads that is a sidecar is the manifest's asset for that target, and
  // every component is staged. A Linux target still `pending` on its builder is not demanded here;
  // the Linux job then has no bytes for it and its bundle build fails closed.
  const wf = readIf(path.join(root, ".github", "workflows", "release.yml"));
  if (wf) {
    const assets = new Set(releaseAssets(wf));
    for (const T of RELEASE_TARGETS) {
      for (const c of comps) {
        const a = (c.artifacts || {})[T];
        if (!a) {
          if (T !== MAC_TARGET && c.pending && c.pending[T]) continue;
          err(`'${c.id}': no ${T} artifact, but release.yml builds the ${T} bundle`);
          continue;
        }
        if (a.runtime_deps_asset) {
          if (!assets.has(a.runtime_deps_asset)) err(`release.yml does not stage '${c.id}' for ${T} (${a.runtime_deps_asset})`);
        } else if (!(c.build && c.build.kind === "download" && wf.includes(`build-component.sh ${c.id} --target ${T}`))) {
          err(`release.yml does not stage '${c.id}' for ${T} from a pinned source`);
        }
      }
    }
    const known = new Set([
      ...comps.flatMap((c) => Object.values(c.artifacts || {}).map((a) => a.runtime_deps_asset).filter(Boolean)),
      ...comps.flatMap((c) => c.runtime_deps_assets || []),
      ...(m.models || []).flatMap((x) => x.runtime_deps_assets || []),
      ...(m.other_runtime_deps || []),
    ]);
    for (const a of assets) if (!known.has(a)) err(`release.yml stages runtime-deps asset ${a}, which release/components.json does not name`);
    for (const a of known) if (!pins.has(a)) err(`runtime-deps asset ${a} (named in release/components.json) has no pin in src-tauri/runtime-deps.sha256`);
    for (const x of wf.matchAll(/^\s*runs-on:\s*(\S+)\s*$/gm)) {
      if (RETIRED_RUNNER.test(x[1])) err(`release.yml runs a job on ${x[1]}, a runner image GitHub no longer starts`);
    }
  }

  if (wf && comps.some((c) => c.requires)) {
    for (const T of RELEASE_TARGETS) {
      if (!wf.includes(`component-pins.mjs verify-staged src-tauri/binaries ${T}`)) {
        err(`release.yml does not run \`component-pins.mjs verify-staged src-tauri/binaries ${T}\` on the staged sidecars`);
      }
    }
  }
  // L0-WP21m: a release candidate stages the pinned bytes on every platform (fresh source builds do
  // not reproduce the pins) and proves each staged file is its pin before bundling.
  if (wf) {
    for (const T of RELEASE_TARGETS) {
      if (!wf.includes(`component-pins.mjs verify-staged-digests src-tauri/binaries ${T}`)) {
        err(`release.yml does not run \`component-pins.mjs verify-staged-digests src-tauri/binaries ${T}\` on the staged sidecars`);
      }
    }
    for (const e of stagePinnedErrors(wf, "release.yml")) err(e);
    const jobsWithDryRun = wf.split(DRY_RUN_ENV).length - 1;
    const jobsWithStagePinned = wf.split(STAGE_PINNED_ENV).length - 1;
    if (jobsWithStagePinned !== jobsWithDryRun) err(`release.yml: every job that sets DRY_RUN must set STAGE_PINNED (${STAGE_PINNED_ENV}); ${jobsWithDryRun} set DRY_RUN, ${jobsWithStagePinned} STAGE_PINNED`);
  }
  const wfWin = readIf(path.join(root, ".github", "workflows", "release-windows.yml"));
  if (wfWin) {
    for (const e of stagePinnedErrors(wfWin, "release-windows.yml")) err(e);
    if (!/component-pins\.mjs verify-staged-digests src-tauri\/binaries ("\$TRIPLE"|x86_64-pc-windows-msvc)/.test(wfWin)) {
      err("release-windows.yml does not run `component-pins.mjs verify-staged-digests src-tauri/binaries \"$TRIPLE\"` on the staged sidecars");
    }
  }
  if (wf) for (const e of dryRunGuardErrors(wf)) err(e);
  if (wf) for (const e of releaseUploadErrors(wf)) err(e);

  // The node sidecar rev is the rev the app's own chain crates and build-sidecar.sh's
  // activation-hardening gate pin.
  const node = comps.find((c) => c.id === "citrate-node");
  if (node) {
    const sidecar = readIf(path.join(root, "scripts", "build-sidecar.sh")) || "";
    const min = /MIN_CHAIN_REV="([0-9a-f]{40})"/.exec(sidecar);
    if (!min) err("scripts/build-sidecar.sh has no MIN_CHAIN_REV");
    else if (min[1] !== node.source.rev) err(`citrate-node rev ${node.source.rev} != build-sidecar.sh MIN_CHAIN_REV ${min[1]}`);
    for (const rel of workspaceManifests(root)) {
      const cargo = readIf(path.join(root, rel)) || "";
      for (const r of new Set([...cargo.matchAll(/citrate-chain\.git", rev = "([0-9a-f]{40})"/g)].map((x) => x[1]))) {
        if (r !== node.source.rev) err(`${rel} pins citrate-chain ${r}, the bundled node is ${node.source.rev}`);
      }
    }
  }

  // Models: the first-run Gemma download is pinned by the app (src-tauri/src/model.rs); the
  // manifest records the same digest and size and a revision-pinned URL.
  for (const x of m.models || []) {
    if (x.app_pin) {
      const src = readIf(path.join(root, x.app_pin));
      if (!src) err(`'${x.id}': app_pin ${x.app_pin} not found`);
      else {
        const sha = /pub const MODEL_SHA256: &str = "([0-9a-f]{64})"/.exec(src);
        const size = /pub const MODEL_SIZE_BYTES: u64 = ([0-9_]+);/.exec(src);
        if (!sha || sha[1] !== x.sha256) err(`'${x.id}': sha256 ${x.sha256} != ${x.app_pin} MODEL_SHA256 ${sha && sha[1]}`);
        if (!size || Number(size[1].replace(/_/g, "")) !== x.size) err(`'${x.id}': size ${x.size} != ${x.app_pin} MODEL_SIZE_BYTES ${size && size[1]}`);
      }
      if (!/^https:\/\/huggingface\.co\/[^/]+\/[^/]+\/resolve\/[0-9a-f]{40}\//.test(x.url || "")) err(`'${x.id}': url must be a Hugging Face resolve URL at a 40-hex revision (not a branch)`);
    }
    for (const a of x.runtime_deps_assets || []) if (!pins.has(a)) err(`'${x.id}': runtime-deps asset ${a} has no pin`);
  }

  // Licence inventory names every component (gate g3-licence) under the same id.
  const lic = readIf(path.join(root, "release", "licences.json"));
  if (lic) {
    const licIds = new Set((JSON.parse(lic).components || []).map((c) => c.id));
    for (const id of ids) if (!licIds.has(id)) err(`'${id}' has no entry in release/licences.json`);
  }
  return errors;
}

// ---------------------------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------------------------

function main(argv) {
  const [cmd, ...rest] = argv;
  const die = (msg) => {
    process.stderr.write(`component-pins: ${msg}\n`);
    process.exit(1);
  };
  try {
    if (cmd === "check") {
      const i = rest.indexOf("--root");
      const root = i >= 0 ? path.resolve(rest[i + 1]) : path.join(here, "..");
      const errors = check(root);
      if (errors.length) {
        for (const e of errors) process.stderr.write(`::error::component pins: ${e}\n`);
        process.exit(1);
      }
      process.stdout.write("component pins: OK\n");
      return;
    }
    if (cmd === "sync-release") {
      const i = rest.indexOf("--root");
      const root = i >= 0 ? path.resolve(rest[i + 1]) : path.join(here, "..");
      const r = syncRelease(root);
      process.stdout.write(r.changed ? `release/components.json release ${r.from} -> ${r.to} (from ${VERSION_AUTHORITY})\n` : `release/components.json release ${r.to}: already the ${VERSION_AUTHORITY} version\n`);
      return;
    }
    const mfPath = defaultManifestPath();
    const m = loadManifest(mfPath);
    const root = path.dirname(path.dirname(path.resolve(mfPath)));
    if (cmd === "field") {
      const [id, dotted] = rest;
      if (!id || !dotted) die("usage: field <id> <dotted.path>");
      const v = id === "-" ? getField(m, dotted) : getField(component(m, id), dotted);
      if (Array.isArray(v)) process.stdout.write(v.join(" ") + "\n");
      else if (v && typeof v === "object") process.stdout.write(Object.entries(v).map(([k, x]) => `${k}=${x}`).join("\n") + (Object.keys(v).length ? "\n" : ""));
      else process.stdout.write(`${v}\n`);
      return;
    }
    if (cmd === "node-consensus-paths") {
      process.stdout.write(nodeConsensusPaths().join("\n") + "\n");
      return;
    }
    if (cmd === "rev") {
      const [id, target] = rest;
      if (!id || !target) die("usage: rev <id> <target>");
      const r = revFor(component(m, id), target);
      if (!r) die(`no source rev for '${id}'`);
      process.stdout.write(`${r}\n`);
      return;
    }
    if (cmd === "artifact") {
      const [id, target] = rest;
      const a = (component(m, id).artifacts || {})[target];
      if (!a) die(`no pinned artifact for '${id}' on ${target}`);
      process.stdout.write(JSON.stringify(a) + "\n");
      return;
    }
    if (cmd === "digest") {
      const [id, target] = rest;
      if (!id || !target) die("usage: digest <id> <target>");
      process.stdout.write(pinnedDigest(m, pinsFor(root), id, target) + "\n");
      return;
    }
    if (cmd === "pending") {
      for (const p of pendingPins(m)) process.stdout.write(`${p.id}\t${p.target}\t${p.reason}\n`);
      return;
    }
    if (cmd === "requires") {
      const [id, flag, dir] = rest;
      if (!id || flag !== "--checkout" || !dir) die("usage: requires <id> --checkout <dir>");
      const c = component(m, id);
      const errors = [...requirementShapeErrors(c), ...requirementRevErrors(c, path.resolve(dir), { strict: true })];
      if (errors.length) die(errors.join("\n"));
      return;
    }
    if (cmd === "verify-bytes") {
      const [id, file] = rest;
      if (!id || !file) die("usage: verify-bytes <id> <file>");
      const errors = requirementByteErrors(component(m, id), file);
      if (errors.length) die(errors.join("\n"));
      return;
    }
    if (cmd === "verify-staged-digests") {
      const allowUnpinned = rest.includes("--allow-unpinned");
      const [dir, target] = rest.filter((x) => x !== "--allow-unpinned");
      if (!dir || !target) die("usage: verify-staged-digests <dir> <target> [--allow-unpinned]");
      const r = stagedDigestErrors(m, pinsFor(root), dir, target, { allowUnpinned });
      for (const id of r.ok) process.stdout.write(`pinned bytes: ${id} ${target}\n`);
      for (const id of r.unpinned) process.stdout.write(`UNPINNED (built from source, not a pin): ${id} ${target}\n`);
      if (r.errors.length) die(r.errors.join("\n"));
      process.stdout.write(`component digests: ${r.ok.length} staged sidecar(s) are their pinned bytes\n`);
      return;
    }
    if (cmd === "verify-staged") {
      const [dir, target] = rest;
      if (!dir || !target) die("usage: verify-staged <dir> <target>");
      const errors = stagedRequirementErrors(m, dir, target);
      if (errors.length) die(errors.join("\n"));
      process.stdout.write("component requires: staged sidecars OK\n");
      return;
    }
    die("usage: component-pins.mjs field|artifact|rev|node-consensus-paths|digest|pending|check|sync-release|requires|verify-bytes|verify-staged|verify-staged-digests ...");
  } catch (e) {
    die(e.message);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
