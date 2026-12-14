// @vitest-environment node
//
// G-SS1: scripts/release/feed-pq.mjs merges and verifies the PQ half of every updater feed entry
// exactly as the app checks it (src-tauri/src/lanes/l9/update_pq_sig.rs). The golden vector is the
// app's own fixture (src-tauri/src/lanes/l9/fixtures/release-update-v1.json, frozen by citrate-pqc),
// so a JS verifier that disagrees with the Rust one fails here.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { checkFeed, DUAL_CONTEXT, fileSha512, mergeFeed, mlDsaSupported, pinnedUpdaterKeys, updateMessage, verifyEntryPq } from "./feed-pq.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");
const golden = JSON.parse(fs.readFileSync(path.join(repo, "src-tauri/src/lanes/l9/fixtures/release-update-v1.json"), "utf8"));
const CAN_MLDSA = mlDsaSupported();
const hx = (s) => Buffer.from(s, "hex");

const FILES = { "darwin-aarch64": "Citrate-Core.app.tar.gz", "linux-x86_64": "Citrate-Core-linux-x86_64.AppImage" };
let dir;
beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "feed-pq-"));
  fs.mkdirSync(path.join(dir, "out"));
  fs.mkdirSync(path.join(dir, "pq"));
  for (const [p, f] of Object.entries(FILES)) fs.writeFileSync(path.join(dir, "out", f), `bytes of ${p}`);
});
afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

const feedOf = (version = "0.6.0") => ({
  version,
  notes: "n",
  pub_date: "2026-12-10T00:00:00Z",
  platforms: Object.fromEntries(Object.entries(FILES).map(([p, f]) => [p, { signature: "minisig", url: `https://cdn.example/downloads/updater/v${version}/${f}` }])),
});
const keysJson = (ed, pq) => JSON.stringify({ format: "citrate-core pq release keys v1", updater: { ed25519: ed, ml_dsa_65: pq }, catalog: { ed25519: "", ml_dsa_65: "" } });

/** A throwaway signer (the release tool's construction, citrate-pqc sig.rs sign_dual). */
function signer() {
  const ed = crypto.generateKeyPairSync("ed25519");
  const pq = crypto.generateKeyPairSync("ml-dsa-65");
  const edPub = Buffer.from(ed.publicKey.export({ format: "jwk" }).x, "base64url");
  const pqPub = Buffer.from(pq.publicKey.export({ format: "jwk" }).pub, "base64url");
  const sign = (version, target, sha512) => {
    const msg = updateMessage(version, target, sha512);
    return {
      alg: "ml-dsa-65",
      ed25519: crypto.sign(null, Buffer.concat([DUAL_CONTEXT, Buffer.from([0, 1]), msg]), ed.privateKey).toString("base64"),
      sig: crypto.sign(null, msg, { key: pq.privateKey, context: DUAL_CONTEXT }).toString("base64"),
      sha512: sha512.toString("hex"),
    };
  };
  return { keys: pinnedUpdaterKeys(keysJson(edPub.toString("hex"), pqPub.toString("hex"))), sign };
}
const writePq = (s, feed, over = {}) => {
  for (const [p, f] of Object.entries(FILES)) {
    const obj = over[p] ?? s.sign(feed.version, p, fileSha512(path.join(dir, "out", f)));
    fs.writeFileSync(path.join(dir, "pq", `${p}.pq.json`), JSON.stringify(obj));
  }
};

describe("feed-pq message and keys", () => {
  it("builds the app's signed message for the golden vector", () => {
    const sha = crypto.createHash("sha512").update(hx(golden.artifact)).digest();
    expect(updateMessage(golden.version, golden.target, sha).toString("hex")).toBe(golden.msg);
  });
  it("refuses unpinned, half-pinned or malformed updater keys", () => {
    expect(() => pinnedUpdaterKeys(keysJson("", ""))).toThrow(/not pinned/);
    expect(() => pinnedUpdaterKeys(keysJson("00".repeat(32), ""))).toThrow(/not pinned/);
    expect(() => pinnedUpdaterKeys(keysJson("00".repeat(31), "00".repeat(1952)))).toThrow(/32 bytes/);
    expect(() => pinnedUpdaterKeys(keysJson("00".repeat(32), "00".repeat(1951)))).toThrow(/1952 bytes/);
    expect(() => pinnedUpdaterKeys('{"format":"other"}')).toThrow(/unknown format/);
  });
});

describe("feed-pq refusals before any signature check", () => {
  const keys = { ed25519: Buffer.alloc(32), mlDsa65: Buffer.alloc(1952) };
  it("a missing or extra pq file", () => {
    fs.writeFileSync(path.join(dir, "pq", "darwin-aarch64.pq.json"), "{}");
    expect(() => mergeFeed({ feed: feedOf(), dir: path.join(dir, "out"), pqDir: path.join(dir, "pq"), keys })).toThrow(/has no linux-x86_64\.pq\.json/);
    fs.writeFileSync(path.join(dir, "pq", "linux-x86_64.pq.json"), "{}");
    fs.writeFileSync(path.join(dir, "pq", "windows-x86_64.pq.json"), "{}");
    expect(() => mergeFeed({ feed: feedOf(), dir: path.join(dir, "out"), pqDir: path.join(dir, "pq"), keys })).toThrow(/does not name: windows-x86_64\.pq\.json/);
  });
  it("an unknown field, another alg, or a digest that is not the file's", () => {
    const sha = fileSha512(path.join(dir, "out", FILES["darwin-aarch64"]));
    const ok = { alg: "ml-dsa-65", ed25519: "AA==", sig: "AA==", sha512: sha.toString("hex") };
    const v = (pq) => () => verifyEntryPq({ pq, version: "0.6.0", target: "darwin-aarch64", sha512: sha, keys });
    expect(v(undefined)).toThrow(/pq signature missing/);
    expect(v({ ...ok, extra: 1 })).toThrow(/fields must be exactly/);
    expect(v({ ...ok, alg: "ml-dsa-87" })).toThrow(/is not ml-dsa-65/);
    expect(v({ ...ok, sha512: "00".repeat(64) })).toThrow(/not the file's SHA-512/);
    expect(v({ ...ok, ed25519: "not base64!" })).toThrow(/not base64/);
    expect(v(ok)).toThrow(/ed25519 must be 64 bytes/);
  });
  it("a staged feed that already carries pq", () => {
    const feed = feedOf();
    feed.platforms["darwin-aarch64"].pq = {};
    for (const p of Object.keys(FILES)) fs.writeFileSync(path.join(dir, "pq", `${p}.pq.json`), "{}");
    expect(() => mergeFeed({ feed, dir: path.join(dir, "out"), pqDir: path.join(dir, "pq"), keys })).toThrow(/already carries pq/);
  });
});

// ML-DSA-65 needs node 24+ (OpenSSL 3.5); the release Mac has it, CI's node 22 does not (#1675).
describe.skipIf(!CAN_MLDSA)("feed-pq signatures (node with ML-DSA-65)", () => {
  it("verifies the app's golden vector (JS and Rust agree)", () => {
    const sha = crypto.createHash("sha512").update(hx(golden.artifact)).digest();
    const keys = { ed25519: hx(golden.ed25519_pk), mlDsa65: hx(golden.ml_dsa_65_pk) };
    const pq = { alg: "ml-dsa-65", ed25519: hx(golden.classical_ed25519).toString("base64"), sig: hx(golden.pq).toString("base64"), sha512: golden.sha512 };
    expect(() => verifyEntryPq({ pq, version: golden.version, target: golden.target, sha512: sha, keys })).not.toThrow();
    // Moved to another version or platform, it no longer verifies.
    expect(() => verifyEntryPq({ pq, version: "0.6.1", target: golden.target, sha512: sha, keys })).toThrow(/does not verify/);
    expect(() => verifyEntryPq({ pq, version: golden.version, target: "linux-x86_64", sha512: sha, keys })).toThrow(/does not verify/);
  });
  it("merges every platform's pq and the result checks", () => {
    const s = signer();
    const feed = feedOf();
    writePq(s, feed);
    const merged = mergeFeed({ feed, dir: path.join(dir, "out"), pqDir: path.join(dir, "pq"), keys: s.keys });
    expect(Object.values(merged.platforms).every((e) => e.pq?.alg === "ml-dsa-65")).toBe(true);
    expect(checkFeed({ feed: merged, dir: path.join(dir, "out"), keys: s.keys })).toEqual(Object.keys(FILES));
    expect(feed.platforms["darwin-aarch64"].pq).toBeUndefined(); // the input is not mutated
  });
  it("refuses pq objects swapped between platforms, a changed file, another key, or a version bump", () => {
    const s = signer();
    const feed = feedOf();
    const sha = (p) => fileSha512(path.join(dir, "out", FILES[p]));
    const out = path.join(dir, "out");
    const pqDir = path.join(dir, "pq");
    writePq(s, feed, { "darwin-aarch64": s.sign("0.6.0", "linux-x86_64", sha("darwin-aarch64")) });
    expect(() => mergeFeed({ feed, dir: out, pqDir, keys: s.keys })).toThrow(/darwin-aarch64: the Ed25519 half does not verify/);
    writePq(s, feed);
    fs.appendFileSync(path.join(out, FILES["linux-x86_64"]), "x");
    expect(() => mergeFeed({ feed, dir: out, pqDir, keys: s.keys })).toThrow(/linux-x86_64: the pq sha512 is not the file's SHA-512/);
    writePq(s, feed);
    expect(() => mergeFeed({ feed, dir: out, pqDir, keys: signer().keys })).toThrow(/does not verify against the pinned updater key/);
    expect(() => mergeFeed({ feed: feedOf("0.6.1"), dir: out, pqDir, keys: s.keys })).toThrow();
  });
  it("refuses a valid Ed25519 half paired with another key's ML-DSA half", () => {
    const a = signer();
    const b = signer();
    const feed = feedOf();
    const sha = fileSha512(path.join(dir, "out", FILES["darwin-aarch64"]));
    const pa = a.sign("0.6.0", "darwin-aarch64", sha);
    const pb = b.sign("0.6.0", "darwin-aarch64", sha);
    expect(() => verifyEntryPq({ pq: { ...pa, sig: pb.sig }, version: "0.6.0", target: "darwin-aarch64", sha512: sha, keys: a.keys })).toThrow(/ML-DSA-65 half does not verify/);
    expect(feed).toBeTruthy();
  });
  it("the CLI merges in place and exits 0; a bad object exits 1 and leaves latest.json unchanged", () => {
    const s = signer();
    const feed = feedOf();
    writePq(s, feed);
    const keysFile = path.join(dir, "keys.json");
    fs.writeFileSync(keysFile, keysJson(s.keys.ed25519.toString("hex"), s.keys.mlDsa65.toString("hex")));
    const feedFile = path.join(dir, "out", "latest.json");
    fs.writeFileSync(feedFile, JSON.stringify(feed));
    const cli = (...a) => spawnSync(process.execPath, [path.join(here, "feed-pq.mjs"), ...a], { encoding: "utf8" });
    fs.writeFileSync(path.join(dir, "pq", "linux-x86_64.pq.json"), JSON.stringify({ ...JSON.parse(fs.readFileSync(path.join(dir, "pq", "linux-x86_64.pq.json"))), sha512: "00".repeat(64) }));
    const before = fs.readFileSync(feedFile, "utf8");
    const bad = cli("merge", "--feed", feedFile, "--dir", path.join(dir, "out"), "--pq-dir", path.join(dir, "pq"), "--keys", keysFile);
    expect(bad.status).toBe(1);
    expect(fs.readFileSync(feedFile, "utf8")).toBe(before);
    writePq(s, feed);
    const good = cli("merge", "--feed", feedFile, "--dir", path.join(dir, "out"), "--pq-dir", path.join(dir, "pq"), "--keys", keysFile);
    expect(good.status, good.stderr).toBe(0);
    expect(cli("check", "--feed", feedFile, "--dir", path.join(dir, "out"), "--keys", keysFile).status).toBe(0);
  });
});

describe("feed-pq CLI on a node without ML-DSA-65", () => {
  // Skipped only on a node that has ML-DSA-65 (it checks the refusal on one that lacks it), #1675.
  it.skipIf(CAN_MLDSA)("refuses instead of skipping the PQ check (#1675)", () => {
    const r = spawnSync(process.execPath, [path.join(here, "feed-pq.mjs"), "check", "--feed", "x", "--dir", "y", "--keys", "z"], { encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stderr).toMatch(/cannot verify ML-DSA-65/);
  });
});

// #1675: CI's vitest job runs on node 22, where the ML-DSA-65 cases above are skipped. ci.yml's
// `feed-pq (node 24)` job runs this file on node 24 with FEED_PQ_REQUIRE_MLDSA=1, and there a node
// without ML-DSA-65 is a failure, never a skip.
describe("feed-pq signature cases run in CI (#1675)", () => {
  it("where the job says ML-DSA-65 is required, this node has it", () => {
    if (process.env.FEED_PQ_REQUIRE_MLDSA === "1") expect(CAN_MLDSA).toBe(true);
    else expect(["0", undefined]).toContain(process.env.FEED_PQ_REQUIRE_MLDSA);
  });

  it("ci.yml runs this file on node 24 or newer with ML-DSA-65 required", () => {
    const ci = fs.readFileSync(path.join(repo, ".github/workflows/ci.yml"), "utf8");
    const at = ci.indexOf("\n  feed-pq:\n");
    expect(at).toBeGreaterThan(0);
    const rest = ci.slice(at + 1);
    const lines = rest.split("\n");
    // The job's own lines: up to the next top-level job key.
    const end = lines.findIndex((l, i) => i > 0 && l.startsWith("  ") && !l.startsWith("   ") && l.trim().endsWith(":"));
    const job = (end < 0 ? lines : lines.slice(0, end)).join("\n");
    const version = job.split("node-version: ")[1]?.split("\n")[0].trim();
    expect(Number(version)).toBeGreaterThanOrEqual(24);
    expect(job).toContain('FEED_PQ_REQUIRE_MLDSA: "1"');
    // The job only reads the repository: its token is limited to that, stated on the job.
    expect(job).toContain("\n    permissions:\n      contents: read\n    timeout-minutes:");
    expect(job).toContain("npx vitest run scripts/release/feed-pq.test.mjs");
    expect(job).toContain("npm ci");
    // Every action is pinned to a commit, as in the rest of the file.
    for (const l of job.split("\n").filter((x) => x.includes("uses: "))) expect(l.split("@")[1].split(" ")[0]).toHaveLength(40);
    // It runs wherever the node job runs (the merge queue included): the job carries no `if:`.
    expect(job.includes("\n    if:")).toBe(false);
  });
});
