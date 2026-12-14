#!/usr/bin/env node
// created: 2026-12-10 | branch: feat/v60-l0-wp24l-release-stage-publish-pq
// author: Larry Klosowski (RELEASE-060, G-SS1; Claude Opus 5.5)
// status: active
//
// The post-quantum half of the updater feed (G-SS1, SOAK-SIGN lane). release-local.sh --stage-only
// writes the final update files and an unsigned latest.json; the lead signs those exact bytes with
// the soak updater keys (soak-sign/sign.sh run B), which yields one `<platform>.pq.json` per feed
// key; release-local.sh --from-stage --pq-dir merges them here, BEFORE SHA256SUMS, and only after
// each one verifies against the pinned keys.
//
//   node scripts/release/feed-pq.mjs merge --feed <latest.json> --dir <OUT> --pq-dir <dir> --keys <pq_release_keys.json>
//   node scripts/release/feed-pq.mjs check --feed <latest.json> --dir <OUT> --keys <pq_release_keys.json>
//
// What is checked is what the app checks (src-tauri/src/lanes/l9/update_pq_sig.rs, update_gate.rs):
//
//   msg = "citrate-core/update-pq/v1" || 0x00 || lp(version) || lp(target) || SHA-512(file)
//   pq  = { "alg": "ml-dsa-65", "ed25519": b64(64), "sig": b64(3309), "sha512": hex(64) }   (no other field)
//   Ed25519 half: Ed25519(ed_pk, "citrate-pqc/dual-sig/v1" || 0x00 || 0x01 || msg)
//   ML-DSA half:  ML-DSA-65.Verify(pq_pk, msg, ctx = "citrate-pqc/dual-sig/v1")       (citrate-pqc sig.rs)
//
// version = the feed's `version`, target = the platform KEY, file = the file the entry's URL names,
// read from --dir (the bytes that will be uploaded). Both halves must verify (RequireBoth); the keys
// are the pinned `updater` role of pq_release_keys.json. Fails closed: unpinned keys, a node without
// ML-DSA-65 (node 24 or newer with OpenSSL 3.5), a missing or extra pq file, an unknown field, a
// digest that is not the file's, either half invalid. Exit 0 OK, 1 refused, 2 usage.
// Zero dependencies: node built-ins only.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const DOMAIN = Buffer.from("citrate-core/update-pq/v1");
export const DUAL_CONTEXT = Buffer.from("citrate-pqc/dual-sig/v1");
const ALG = "ml-dsa-65";
const ALG_BYTE = 0x01; // citrate-pqc PqSigAlg::MlDsa65
const ED_SIG_LEN = 64;
const MLDSA_SIG_LEN = 3309;
const MLDSA_PK_LEN = 1952;
const MAX_B64 = 8 * 1024; // the app's cap (update_pq_sig.rs MAX_B64)
const PQ_FIELDS = ["alg", "ed25519", "sha512", "sig"];

class Refused extends Error {}
class Usage extends Error {}

/** True when this node can verify ML-DSA-65 (node 24+ with OpenSSL 3.5). */
export function mlDsaSupported() {
  try {
    crypto.generateKeyPairSync("ml-dsa-65");
    return true;
  } catch {
    return false;
  }
}

const lp = (b) => {
  const l = Buffer.alloc(4);
  l.writeUInt32BE(b.length);
  return Buffer.concat([l, b]);
};

/** The message both halves sign (update_pq_sig.rs signed_message). */
export function updateMessage(version, target, sha512) {
  if (!version || !target) throw new Refused("an update signature names its version and target");
  return Buffer.concat([DOMAIN, Buffer.from([0]), lp(Buffer.from(version)), lp(Buffer.from(target)), sha512]);
}

export function fileSha512(file) {
  const h = crypto.createHash("sha512");
  const fd = fs.openSync(file, "r");
  try {
    const buf = Buffer.alloc(1 << 20);
    let n;
    while ((n = fs.readSync(fd, buf, 0, buf.length, null)) > 0) h.update(buf.subarray(0, n));
  } finally {
    fs.closeSync(fd);
  }
  return h.digest();
}

/** The pinned updater keys from pq_release_keys.json, or throw (unpinned keys refuse). */
export function pinnedUpdaterKeys(keysJson) {
  const doc = JSON.parse(keysJson);
  if (doc?.format !== "citrate-core pq release keys v1") throw new Refused("pq_release_keys.json: unknown format");
  const ed = String(doc.updater?.ed25519 ?? "").trim();
  const pq = String(doc.updater?.ml_dsa_65 ?? "").trim();
  if (!ed || !pq) throw new Refused("the updater PQ release keys are not pinned (pq_release_keys.json); a 0.6.0+ feed cannot be signed or checked");
  if (!/^[0-9a-f]{64}$/.test(ed)) throw new Refused("updater.ed25519 must be 32 bytes of lower-case hex");
  if (!/^[0-9a-f]+$/.test(pq) || pq.length !== MLDSA_PK_LEN * 2) throw new Refused("updater.ml_dsa_65 must be 1952 bytes of lower-case hex");
  return { ed25519: Buffer.from(ed, "hex"), mlDsa65: Buffer.from(pq, "hex") };
}

function b64(s, what) {
  if (typeof s !== "string") throw new Refused(`${what} is not a string`);
  if (s.length > MAX_B64) throw new Refused(`${what} is too long`);
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(s.trim())) throw new Refused(`${what} is not base64`);
  return Buffer.from(s.trim(), "base64");
}

/**
 * Verify one feed entry's `pq` object against the pinned keys and the file's own bytes (its SHA-512
 * is computed here, never taken from the object). Throws Refused with the reason.
 */
export function verifyEntryPq({ pq, version, target, sha512, keys }) {
  if (!pq || typeof pq !== "object" || Array.isArray(pq)) throw new Refused(`${target}: pq signature missing`);
  const fields = Object.keys(pq).sort();
  if (fields.join(",") !== PQ_FIELDS.join(",")) throw new Refused(`${target}: pq fields must be exactly ${PQ_FIELDS.join(", ")} (got ${fields.join(", ")})`);
  if (pq.alg !== ALG) throw new Refused(`${target}: pq algorithm ${JSON.stringify(pq.alg)} is not ${ALG}`);
  if (typeof pq.sha512 !== "string" || !/^[0-9a-f]{128}$/.test(pq.sha512.trim())) throw new Refused(`${target}: sha512 is not 64 bytes of hex`);
  if (pq.sha512.trim() !== sha512.toString("hex")) throw new Refused(`${target}: the pq sha512 is not the file's SHA-512`);
  const ed = b64(pq.ed25519, `${target}: ed25519`);
  const sig = b64(pq.sig, `${target}: sig`);
  if (ed.length !== ED_SIG_LEN) throw new Refused(`${target}: ed25519 must be ${ED_SIG_LEN} bytes`);
  if (sig.length !== MLDSA_SIG_LEN) throw new Refused(`${target}: sig must be ${MLDSA_SIG_LEN} bytes`);
  const msg = updateMessage(version, target, sha512);
  const edKey = crypto.createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x: keys.ed25519.toString("base64url") }, format: "jwk" });
  const edOk = crypto.verify(null, Buffer.concat([DUAL_CONTEXT, Buffer.from([0, ALG_BYTE]), msg]), edKey, ed);
  let pqOk = false;
  try {
    const pqKey = crypto.createPublicKey({ key: { kty: "AKP", alg: "ML-DSA-65", pub: keys.mlDsa65.toString("base64url") }, format: "jwk" });
    pqOk = crypto.verify(null, msg, { key: pqKey, context: DUAL_CONTEXT }, sig);
  } catch (e) {
    throw new Refused(`${target}: ML-DSA-65 verification is unavailable in this node (${process.version}): ${e.message}`);
  }
  if (!edOk) throw new Refused(`${target}: the Ed25519 half does not verify against the pinned updater key`);
  if (!pqOk) throw new Refused(`${target}: the ML-DSA-65 half does not verify against the pinned updater key`);
}

/** The file a feed entry's URL names, inside dir (a bare file name only). */
function entryFile(dir, target, entry) {
  const name = decodeURIComponent(new URL(entry.url).pathname.split("/").pop() ?? "");
  if (!name || name.includes("/") || name.includes("\\") || name.startsWith(".")) throw new Refused(`${target}: bad file name in ${entry.url}`);
  const file = path.join(dir, name);
  if (!fs.existsSync(file) || fs.lstatSync(file).isSymbolicLink() || !fs.statSync(file).isFile()) throw new Refused(`${target}: no regular file ${file}`);
  return file;
}

/** Check every platform entry of a feed carries a pq object that verifies. Returns the targets. */
export function checkFeed({ feed, dir, keys }) {
  if (!/^\d+\.\d+\.\d+$/.test(feed?.version ?? "")) throw new Refused(`the feed version ${JSON.stringify(feed?.version)} is not x.y.z`);
  const targets = Object.keys(feed.platforms ?? {});
  if (!targets.length) throw new Refused("the feed names no platform");
  for (const t of targets) {
    const e = feed.platforms[t];
    verifyEntryPq({ pq: e.pq, version: feed.version, target: t, sha512: fileSha512(entryFile(dir, t, e)), keys });
  }
  return targets;
}

/**
 * Merge `<pqDir>/<platform>.pq.json` into every platform entry of the feed. The directory must hold
 * exactly one file per feed platform and nothing else; an entry that already has `pq` is refused
 * (the stage writes an unsigned feed). Every object is verified before the feed is returned.
 */
export function mergeFeed({ feed, dir, pqDir, keys }) {
  const targets = Object.keys(feed.platforms ?? {});
  if (!targets.length) throw new Refused("the feed names no platform");
  const want = targets.map((t) => `${t}.pq.json`).sort();
  const have = fs.readdirSync(pqDir).sort();
  const missing = want.filter((f) => !have.includes(f));
  const extra = have.filter((f) => !want.includes(f));
  if (missing.length) throw new Refused(`--pq-dir has no ${missing.join(", ")}`);
  if (extra.length) throw new Refused(`--pq-dir holds files the feed does not name: ${extra.join(", ")}`);
  const out = structuredClone(feed);
  for (const t of targets) {
    if ("pq" in out.platforms[t]) throw new Refused(`${t}: the staged feed already carries pq`);
    const f = path.join(pqDir, `${t}.pq.json`);
    if (fs.lstatSync(f).isSymbolicLink()) throw new Refused(`${f} must not be a symlink`);
    let pq;
    try {
      pq = JSON.parse(fs.readFileSync(f, "utf8"));
    } catch (e) {
      throw new Refused(`${f}: not JSON (${e.message})`);
    }
    out.platforms[t] = { ...out.platforms[t], pq };
  }
  checkFeed({ feed: out, dir, keys });
  return out;
}

function parseArgs(argv) {
  const [cmd, ...rest] = argv;
  const o = { cmd };
  for (let i = 0; i < rest.length; i += 2) {
    const k = rest[i];
    const v = rest[i + 1];
    if (!["--feed", "--dir", "--pq-dir", "--keys"].includes(k) || v === undefined) throw new Usage(`unknown or incomplete argument ${k}`);
    o[k.slice(2).replace("-", "")] = v;
  }
  if (!["merge", "check"].includes(cmd)) throw new Usage("usage: feed-pq.mjs merge|check --feed F --dir D --keys K [--pq-dir P]");
  for (const k of ["feed", "dir", "keys", ...(cmd === "merge" ? ["pqdir"] : [])]) if (!o[k]) throw new Usage(`--${k === "pqdir" ? "pq-dir" : k} is required`);
  return o;
}

function main(argv) {
  const o = parseArgs(argv);
  if (!mlDsaSupported()) throw new Refused(`this node (${process.version}) cannot verify ML-DSA-65; use node 24 or newer (OpenSSL 3.5)`);
  const keys = pinnedUpdaterKeys(fs.readFileSync(o.keys, "utf8"));
  const feed = JSON.parse(fs.readFileSync(o.feed, "utf8"));
  if (o.cmd === "merge") {
    const merged = mergeFeed({ feed, dir: o.dir, pqDir: o.pqdir, keys });
    fs.writeFileSync(o.feed, `${JSON.stringify(merged, null, 2)}\n`);
    process.stdout.write(`feed-pq: merged and verified pq on ${Object.keys(merged.platforms).length} platform(s) of ${merged.version}\n`);
  } else {
    const t = checkFeed({ feed, dir: o.dir, keys });
    process.stdout.write(`feed-pq: every platform carries a pq that verifies against the pinned updater keys (${t.join(", ")})\n`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    process.stderr.write(`feed-pq: ${e instanceof Usage ? "" : "REFUSED: "}${e.message}\n`);
    process.exit(e instanceof Usage ? 2 : 1);
  }
}

export { Refused };
