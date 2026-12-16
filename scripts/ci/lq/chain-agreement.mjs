#!/usr/bin/env node
// created: 2026-11-28 | branch: feat/v60-lq-wp07-chain-agreement
// author: Larry Klosowski (LQ lane, LQ-WP07; Claude Opus 5.5)
// status: active
//
// LQ-WP07 (planset 2026-11-07-v060, lanes/LQ_NON_REGRESSION_GUARD.md): reference-network block-hash agreement,
// the check `lq / chain-agreement` (.github/workflows/lq-chain-agreement.yml).
//
// Data source (Rule 7): scripts/e2e/cold-sync.py verdict.json files from a cold start of the pinned
// runtime-deps node asset against the live reference network (rpc.citrate.ai and the cut's bootnodes),
// bounded mode, anchored-prefix agreement (sync.by_number: the node's and the network's block hash
// at height 0, every K-th height and the anchor). Pins: release/components.json (citrate-node rev,
// via scripts/component-pins.mjs digest) and release/network-cut.json (consensus fingerprint).
//
//   node scripts/ci/lq/chain-agreement.mjs plan --root <dir> --arch x86_64|aarch64 --reference <base profiles.json>
//       refuses a head whose reference rpcUrl, bootnodes, active profile, genesisProfile or that genesis
//       profile's nodeGenesisProfiles compiledActivations differ from the base branch's,
//       or whose node.rs launch constants are not shaped like the app's, then prints asset=, sha256=, rev=, fingerprint= lines (shape-checked) for $GITHUB_OUTPUT
//   node scripts/ci/lq/chain-agreement.mjs wrong-genesis --root <dir> --profiles <file> [--name <p>] --out <dir>
//       writes wrong-profile.json and wrong-book.json (the profile with its genesis flipped)
//   node scripts/ci/lq/chain-agreement.mjs summarize --verdict <f> --negative <f> --arch <a> --rev <sha>
//        --expect-sha256 <hex> --expect-fingerprint <0x..> --reference <base profiles.json> --out <agreement-<arch>.json>
//   node scripts/ci/lq/chain-agreement.mjs compare --out <file> <agreement-a.json> <agreement-b.json>...
// Exit 0 pass, 1 refused (nothing written), 2 usage.
//
// The reference network (chain id and genesis) is the base branch's active profile
// (LQ-WP22d, core#1695 item 2: genesis-2026-12, TOK1B, since the reroll), never the tree under
// test: the workflow runs the base branch's copy of this file with the base branch's profiles.json
// (plan and summarize --reference), so a PR that moves the profile or the cut to another chain is
// refused by rules and data it did not write. R1007 stays as the retired network's identity. Honest label: a pass is "agreement to
// height N" on a bounded run, never "sync complete".
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
// Imported, never executed from the tree under test: the workflow runs this file and
// component-pins.mjs from the base branch, and only reads the head's pins as data.
import { component, parsePins, pinnedDigest, revFor } from "../../component-pins.mjs";

/** The retired r1007 network (replaced by the TOK1B genesis in 0.6.0). Not the reference: see referenceOf. */
export const R1007 = Object.freeze({
  chainId: 40204,
  genesisHash: "0xcf68634502b4fca1e977ac8dd35aa006bb40c04208d5cd55f1c2b508bba96631",
});
export const MIN_SAMPLED = 3;
// LQ-WP07: a bounded run passes once past 5000 blocks; an anchor below that is no agreement evidence.
export const MIN_HEIGHT = 5000;
const ARCHES = new Set(["x86_64", "aarch64"]);
const HASH = /^0x[0-9a-f]{64}$/;
const FP = /^0x[0-9a-f]{32}$/;
const SHA = /^[0-9a-f]{64}$/;
const REV = /^[0-9a-f]{40}$/;
// cold-sync.py rules that must be ok on the positive run (the rest may be ok or skip, never FAIL).
const MUST_OK = ["profile", "node_binary", "endpoint_identity", "local_genesis", "node_chain_id", "fingerprint", "reaches_target", "agrees"];

export class Refused extends Error {}
class UsageError extends Error {}
const refuse = (msg) => { throw new Refused(msg); };
const readJson = (p) => JSON.parse(fs.readFileSync(p, "utf8"));
const statusOf = (v) => Object.fromEntries((Array.isArray(v?.rules) ? v.rules : []).map((r) => [r?.rule, r?.status]));

/** The pinned node asset, its sha256 pin and the fingerprint it must report, for one Linux arch. */
export function plan(root, arch) {
  if (!ARCHES.has(arch)) refuse(`arch ${String(arch)} has no runner here (x86_64 or aarch64)`);
  const triple = `${arch}-unknown-linux-gnu`;
  const comps = readJson(path.join(root, "release/components.json"));
  const node = component(comps, "citrate-node");
  const target = node.source?.target_revs?.[triple];
  const rev = String(revFor(node, triple) ?? "");
  if (!REV.test(rev)) refuse(`citrate-node rev for ${triple} is not a 40-hex commit: ${rev}`);
  const asset = `citrate-${triple}-${rev.slice(0, 12)}`;
  const named = node.artifacts?.[triple]?.runtime_deps_asset;
  if (named !== undefined && named !== asset) refuse(`components.json names ${named} for ${triple}, the rev gives ${asset}`);
  const pinsFile = path.join(root, "src-tauri/runtime-deps.sha256");
  const pins = parsePins(fs.existsSync(pinsFile) ? fs.readFileSync(pinsFile, "utf8") : "");
  let sha256;
  try { sha256 = pinnedDigest(comps, pins, "citrate-node", triple); } catch (e) { refuse(String(e.message)); }
  if (!SHA.test(sha256)) refuse(`no sha256 pin for citrate-node ${triple}`);
  // An asset the runtime-deps manifest also pins must carry the same digest there.
  const listed = pins.get(asset) || [];
  if (listed.length && (listed.length !== 1 || listed[0] !== sha256)) refuse(`src-tauri/runtime-deps.sha256 pins ${asset} as ${listed.join(", ")}, components.json as ${sha256}`);
  const cut = readJson(path.join(root, "release/network-cut.json"));
  if (!FP.test(cut.consensusFingerprint ?? "")) refuse("release/network-cut.json has no consensusFingerprint");
  let fingerprint;
  if (rev === cut.chainRev) fingerprint = cut.consensusFingerprint;
  else if (target && target.baseEquivalentFingerprint === cut.consensusFingerprint && FP.test(target.consensusFingerprint ?? "")) fingerprint = target.consensusFingerprint;
  else refuse(`citrate-node ${rev.slice(0, 12)} for ${triple} is not the cut's rev ${String(cut.chainRev).slice(0, 12)} and records no consensusFingerprint with a baseEquivalentFingerprint equal to the cut's (LQ-WP06)`);
  return { arch, triple, rev, asset, sha256, fingerprint };
}

/**
 * The node launch constants the base's cold-sync.py reads from the head's src-tauri/src/node.rs
 * (the base's harness, the head's data) and puts into the node's env. Same extraction as
 * cold-sync.py rust_const (first `const NAME: &str = "...";`); every value must be shaped like the
 * app's, so a head cannot put PATH, a loader variable or a path into the env of the process that
 * produces the agreement evidence. cold-sync.py sets CITRATE_METRICS_ADDR itself.
 */
export function checkLaunchConstants(src) {
  const get = (name) => {
    const m = String(src).match(new RegExp(`const ${name}: &str = "([^"]*)";`));
    if (!m) refuse(`src-tauri/src/node.rs declares no ${name} (fail closed)`);
    return m[1];
  };
  const env = (name) => {
    const v = get(name);
    if (!/^CITRATE_[A-Z0-9_]{1,64}$/.test(v) || v === "CITRATE_METRICS_ADDR") refuse(`src-tauri/src/node.rs ${name} = ${JSON.stringify(v)} is not a CITRATE_* node variable`);
    return v;
  };
  const int = (name) => {
    const v = get(name);
    if (!/^[0-9]{1,12}$/.test(v)) refuse(`src-tauri/src/node.rs ${name} = ${JSON.stringify(v)} is not a decimal integer`);
    return v;
  };
  const keyFile = get("NODE_STORAGE_KEY_FILE");
  if (!/^[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}$/.test(keyFile) || keyFile.includes("..")) refuse(`src-tauri/src/node.rs NODE_STORAGE_KEY_FILE = ${JSON.stringify(keyFile)} is not a plain file name`);
  const c = {
    keyFileEnv: env("NODE_STORAGE_KEY_FILE_ENV"), keyFile,
    consensus: [[env("NODE_BLOCK_V2_ENV"), int("NODE_BLOCK_V2_VALUE")]],
    activation: [env("NODE_VALIDATOR_ACTIVATION_HEIGHT_ENV"), int("NODE_VALIDATOR_ACTIVATION_HEIGHT_VALUE")],
    registryEnv: env("NODE_VALIDATOR_REGISTRY_ENV"), neverEnv: env("NODE_DAG_PRUNE_RETAIN_ENV"),
  };
  const names = [c.keyFileEnv, c.consensus[0][0], c.activation[0], c.registryEnv, c.neverEnv];
  if (new Set(names).size !== names.length) refuse(`src-tauri/src/node.rs launch variables are not distinct: ${names.join(", ")}`);
  return c;
}

/**
 * The reference network (chain id, genesis, the RPC the legs compare against and the bootnodes the
 * node peers with) is the base branch's active profile: the head's profiles.json may not move it.
 * Otherwise a head could point both legs at another network that shares the reference's chain id and
 * genesis, and agreement there would read as reference evidence. A change to the reference lands in
 * its own PR, judged against the old one. A retired or malformed active profile is refused.
 */
export function referenceOf(trusted) {
  const name = trusted?.active;
  const t = trusted?.profiles?.[name];
  if (typeof name !== "string" || !t || typeof t !== "object") refuse("the base branch's profiles.json has no active profile (fail closed)");
  if (t.retired) refuse(`the base branch's active profile ${name} is retired (fail closed)`);
  if (!Number.isInteger(t.chainId) || t.chainId <= 0) refuse(`the base branch's active profile ${name} has no chain id (fail closed)`);
  const genesisHash = String(t.genesisHash ?? "").toLowerCase();
  if (!HASH.test(genesisHash)) refuse(`the base branch's active profile ${name} genesis is not 0x + 64 hex (fail closed)`);
  return { name, chainId: t.chainId, genesisHash };
}

export function checkReference(head, trusted) {
  const { name } = referenceOf(trusted);
  const t = trusted.profiles[name];
  if (head?.active !== name) refuse(`the head's active profile ${String(head?.active)} is not the base branch's ${name}`);
  const p = head.profiles?.[name] || {};
  if (p.rpcUrl !== t.rpcUrl) refuse(`the head's ${name} rpcUrl ${String(p.rpcUrl)} is not the base branch's ${t.rpcUrl}: change the reference endpoint in its own PR`);
  const norm = (b) => (Array.isArray(b) ? b.map(String) : []).sort();
  const hb = norm(p.bootnodes), tb = norm(t.bootnodes);
  if (!tb.length || hb.length !== tb.length || hb.some((b, i) => b !== tb[i])) refuse(`the head's ${name} bootnodes differ from the base branch's: change them in their own PR`);
  // L0-WP01y (LQ-FU round 5): the base's cold-sync.py reads the head's genesisProfile and its
  // nodeGenesisProfiles entry to decide where the node's validator activations come from (compiled
  // into the genesis, or a ValidatorRegistry from the book). Both are the base branch's here.
  const gp = t.genesisProfile;
  if (typeof gp !== "string" || !gp) refuse(`the base branch's ${name} has no genesisProfile (fail closed)`);
  if (p.genesisProfile !== gp) refuse(`the head's ${name} genesisProfile ${String(p.genesisProfile)} is not the base branch's ${gp}: change it in its own PR`);
  const base = trusted.nodeGenesisProfiles?.[gp]?.compiledActivations;
  if (typeof base !== "boolean") refuse(`the base branch's nodeGenesisProfiles.${gp}.compiledActivations is not true or false (fail closed)`);
  const own = head.nodeGenesisProfiles?.[gp]?.compiledActivations;
  if (own !== base) refuse(`the head's nodeGenesisProfiles.${gp}.compiledActivations ${String(own)} is not the base branch's ${base}: change it in its own PR`);
}

/** The same profile and address book with another genesis (last hex digit flipped). */
export function wrongGenesis(root, profilesPath, name, out) {
  let doc = readJson(profilesPath);
  if (doc.profiles && typeof doc.profiles === "object") doc = doc.profiles[name || doc.active] || refuse(`no profile ${name || doc.active}`);
  const g = String(doc.genesisHash || "").toLowerCase();
  if (!HASH.test(g)) refuse("profile genesisHash is not 0x + 64 hex");
  doc = { ...doc, genesisHash: g.slice(0, -1) + (g.at(-1) !== "0" ? "0" : "1") };
  const book = { ...readJson(path.join(root, "src-tauri", doc.addressBook)), genesisHash: doc.genesisHash };
  fs.mkdirSync(out, { recursive: true });
  fs.writeFileSync(path.join(out, "wrong-profile.json"), JSON.stringify(doc));
  fs.writeFileSync(path.join(out, "wrong-book.json"), JSON.stringify(book));
}

/** One arch's evidence record from the positive and wrong-genesis verdicts. */
export function summarize(v, neg, o) {
  if (!ARCHES.has(o.arch)) refuse(`arch ${String(o.arch)} is not x86_64 or aarch64`);
  if (!REV.test(o.rev ?? "")) refuse("--rev must be the 40-hex node rev");
  if (!SHA.test(o.expectSha256 ?? "")) refuse("--expect-sha256 must be 64 hex");
  if (!FP.test(o.expectFingerprint ?? "")) refuse("--expect-fingerprint must be 0x + 32 hex");
  const ref = o.reference;
  if (!Number.isInteger(ref?.chainId) || !HASH.test(ref?.genesisHash ?? "")) refuse("summarize needs the reference network (the base branch's active profile)");
  const st = statusOf(v);
  const bad = MUST_OK.filter((r) => st[r] !== "ok").concat(Object.keys(st).filter((r) => st[r] === "FAIL"));
  if (v?.verdict !== "PASS" || bad.length) refuse(`the cold-sync verdict is not PASS (${v?.verdict}; rules not ok: ${[...new Set(bad)].join(", ") || "none listed"})`);
  if (v.profile?.chainId !== ref.chainId) refuse(`chain id ${v.profile?.chainId} is not the reference network's ${ref.chainId}`);
  if (v.profile?.genesisHash !== ref.genesisHash || v.node?.local_genesis !== ref.genesisHash)
    refuse(`block 0 ${v.node?.local_genesis} (profile ${v.profile?.genesisHash}) is not the reference genesis ${ref.genesisHash}`);
  if (v.node?.sha256 !== o.expectSha256) refuse(`node bytes sha256 ${v.node?.sha256} are not the pinned ${o.expectSha256} (a dirty or other binary)`);
  if (v.node?.consensus_fingerprint !== o.expectFingerprint) refuse(`node consensus fingerprint ${v.node?.consensus_fingerprint} is not the expected ${o.expectFingerprint}`);
  const by = v.sync?.by_number;
  if (!Array.isArray(by) || by.length < MIN_SAMPLED) refuse(`fewer than ${MIN_SAMPLED} sampled heights (${Array.isArray(by) ? by.length : "no by_number"}); run bounded with --every below the target`);
  if ((v.sync.mismatches || []).length) refuse(`cold-sync recorded a mismatch at height ${v.sync.mismatches[0]?.height}`);
  let prev = -1;
  for (const s of by) {
    if (!Number.isInteger(s?.height) || s.height <= prev) refuse(`sampled heights are not strictly increasing at ${s?.height}`);
    if (!HASH.test(s.node ?? "") || s.node !== s.network) refuse(`height ${s.height}: node ${s.node}, network ${s.network}`);
    prev = s.height;
  }
  if (by[0].height !== 0 || by[0].node !== ref.genesisHash) refuse("the first sampled height is not block 0 at the reference genesis");
  const anchor = v.sync.anchor;
  if (!anchor || anchor.height !== prev || anchor.hash !== by.at(-1).node) refuse("the last sampled height is not the agreement anchor");
  if (anchor.height < MIN_HEIGHT) refuse(`agreement anchor ${anchor.height} is below ${MIN_HEIGHT} blocks (run bounded to at least ${MIN_HEIGHT})`);
  const ns = statusOf(neg);
  if (neg?.verdict !== "FAIL" || ns.endpoint_identity !== "FAIL" || ns.local_genesis !== "FAIL" || ns.reaches_target !== "skip")
    refuse("the wrong genesis case was not refused by both the endpoint and the node");
  // A refusal counts only as an observed mismatch: both sides served block 0, it is the reference's, and the
  // (altered) profile genesis is not. A transport error or a node that exited is no evidence.
  const detail = (rule) => String((neg.rules || []).find((r) => r?.rule === rule)?.detail ?? "");
  const seen = [
    detail("endpoint_identity").match(/ block 0 is (0x[0-9a-f]{64}), the profile genesis is (0x[0-9a-f]{64})$/),
    detail("local_genesis").match(/^the node's block 0 is (0x[0-9a-f]{64}), the profile genesis is (0x[0-9a-f]{64}):/),
  ];
  if (!seen.every((m) => m && m[1] === ref.genesisHash && m[2] !== ref.genesisHash))
    refuse("the wrong genesis case was not refused by both the endpoint and the node (no observed block-0 mismatch: an unreachable endpoint or a node that exited is not a refusal)");
  return {
    version: 1, tool: "lq chain-agreement", arch: o.arch, rev: o.rev, chainId: ref.chainId, genesisHash: ref.genesisHash,
    consensusFingerprint: o.expectFingerprint, node_sha256: o.expectSha256, height: anchor.height,
    label: `agreement to height ${anchor.height}`, sampled: by.map((s) => ({ height: s.height, hash: s.node })),
    negative: "wrong genesis refused (endpoint and node)", ...(o.run ? { run: o.run } : {}),
  };
}

/** Cross-arch: every arch reports the same block hash at every common sampled height. */
export function compare(list) {
  const arches = new Set(list.map((s) => s?.arch));
  if (list.length < 2 || arches.size !== list.length) refuse(`needs at least two arches, each once (got ${list.map((s) => s?.arch).join(", ")})`);
  for (const s of list) {
    if (s?.version !== 1 || !Array.isArray(s.sampled) || !s.sampled.every((x) => Number.isInteger(x?.height) && HASH.test(x?.hash ?? "")))
      refuse(`${s?.arch}: not an agreement summary (version 1 with sampled heights)`);
    for (const k of ["rev", "chainId", "genesisHash", "consensusFingerprint"])
      if (s[k] !== list[0][k]) refuse(`${s.arch} ${k} ${s[k]} differs from ${list[0].arch}'s ${list[0][k]}`);
  }
  const maps = list.map((s) => new Map(s.sampled.map((x) => [x.height, x.hash])));
  const common = [...maps[0].keys()].filter((ht) => maps.every((m) => m.has(ht))).sort((a, b) => a - b);
  if (common.length < MIN_SAMPLED) refuse(`fewer than ${MIN_SAMPLED} common sampled heights (${common.join(", ")})`);
  for (const ht of common) {
    const hs = maps.map((m) => m.get(ht));
    if (new Set(hs).size !== 1) refuse(`height ${ht}: ${list.map((s, i) => `${s.arch} ${hs[i]}`).join(", ")}`);
  }
  const names = list.map((s) => s.arch).join(" and ");
  return {
    version: 1, tool: "lq chain-agreement compare", rev: list[0].rev, arches: list.map((s) => s.arch),
    heights: Object.fromEntries(list.map((s) => [s.arch, s.height])), common_heights: common,
    label: `${names} report the same block hash at ${common.length} common sampled heights (agreement to height ${common.at(-1)})`,
  };
}

function args(argv) {
  const o = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith("--")) {
      if (i + 1 >= argv.length) throw new UsageError(`${argv[i]} needs a value`);
      o[argv[i].slice(2)] = argv[++i];
    } else o._.push(argv[i]);
  }
  return o;
}

function main(argv) {
  const [cmd, ...rest] = argv;
  const o = args(rest);
  const write = (file, doc) => { fs.writeFileSync(file, JSON.stringify(doc, null, 2) + "\n"); console.log(doc.label ?? file); };
  if (cmd === "plan") {
    if (!o.reference) throw new UsageError("plan needs --reference <the base branch's src-tauri/network/profiles.json>");
    const root = path.resolve(o.root || ".");
    checkReference(readJson(path.join(root, "src-tauri/network/profiles.json")), readJson(o.reference));
    checkLaunchConstants(fs.readFileSync(path.join(root, "src-tauri/src/node.rs"), "utf8"));
    const p = plan(root, o.arch);
    for (const k of ["asset", "sha256", "rev", "fingerprint"]) console.log(`${k}=${p[k]}`);
  } else if (cmd === "wrong-genesis") {
    if (!o.profiles || !o.out) throw new UsageError("wrong-genesis needs --profiles and --out");
    wrongGenesis(path.resolve(o.root || "."), o.profiles, o.name || null, o.out);
  } else if (cmd === "summarize") {
    if (!o.verdict || !o.out) throw new UsageError("summarize needs --verdict and --out");
    if (!o.reference) throw new UsageError("summarize needs --reference <the base branch's src-tauri/network/profiles.json>");
    const reference = referenceOf(readJson(o.reference));
    const neg = o.negative && fs.existsSync(o.negative) ? readJson(o.negative) : null;
    write(o.out, summarize(readJson(o.verdict), neg, { arch: o.arch, rev: o.rev, expectSha256: o["expect-sha256"], expectFingerprint: o["expect-fingerprint"], run: o.run, reference }));
  } else if (cmd === "compare") {
    if (!o.out || o._.length === 0) throw new UsageError("compare needs --out and the summaries");
    write(o.out, compare(o._.map(readJson)));
  } else throw new UsageError("usage: chain-agreement.mjs plan|wrong-genesis|summarize|compare ... (see the header)");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    const usage = e instanceof UsageError;
    // Text from the verdicts is data: strip control characters so it can never form a workflow command.
    const msg = String(e?.message ?? e).replace(/[\u0000-\u001f\u007f]/g, " ");
    console.error(`::error title=lq / chain-agreement::${usage ? "usage: " : "refused: "}${msg}`);
    process.exit(usage ? 2 : 1);
  }
}
