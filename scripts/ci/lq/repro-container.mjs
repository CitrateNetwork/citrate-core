#!/usr/bin/env node
// created: 2026-11-30 | branch: feat/v60-lq-wp08j-build-container | author: Larry Klosowski | status: active
// =====================================================================
// LQ-WP08j (lead decision 2026-11-30): the node builds inside ONE pinned container
// (scripts/ci/lq/container/Containerfile). This judges the outcome over two build roots on each of
// two hosts (two GitHub runner images whose system compilers differ):
//
//   repro-container.mjs record --who <host/root> --target-dir <cargo target dir> --node <binary> --out <file.json>
//       writes { who, node: sha256 of the binary, clibs: [{ path, sha256 }] } where clibs is every
//       .a and .o a build script wrote in its Cargo output directory (blst, OpenSSL, zlib, RocksDB, ...)
//   repro-container.mjs judge [--strict] <record.json>...
//       All C outputs must match. --strict also requires identical node binaries.
//       Exit 0 pass, 1 fail, 2 usage or unreadable input.
//
// Data source (Rule 7): the kept target dirs of scripts/check-reproducible.sh --keep runs inside the
// container (lq-repro-container.yml). Nothing is re-measured here. Node built-ins only.
// =====================================================================
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const sha256 = (p) => crypto.createHash("sha256").update(fs.readFileSync(p)).digest("hex");

/** Every .a / .o in a Cargo build script's OUT_DIR, sorted by its original relative path. */
export function clibs(targetDir) {
  const out = [];
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile() && /\.(a|o)$/.test(e.name)) {
        const rel = path.relative(targetDir, p).split(path.sep).join("/");
        // Cargo 1.101 separates the crate and unit hash. Match that layout
        // directly under the profile, with an optional target triple, so a
        // nested build/ under metadata cannot stand in for missing outputs.
        const legacy = /(^|\/)build\/[^/]+\/out\//.test(rel);
        const split = /^(?:[^/]+\/)?(?:debug|release)\/build\/[^/]+\/[0-9a-f]{16}\/out\//.test(rel);
        if (legacy || split) {
          out.push({ path: rel, sha256: sha256(p) });
        }
      }
    }
  };
  walk(targetDir);
  return out.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

/** { ok, node: "same"|"differs"|"unverified", differs: [{ path, by: { who: sha|null } }], errors } */
export function judge(records, opts = {}) {
  const errors = [];
  if (records.length !== 4) errors.push(`needs exactly four records (two roots on two hosts), got ${records.length}`);
  const hosts = new Map();
  const seenWho = new Set();
  const digest = v => typeof v === "string" && /^[a-f0-9]{64}$/.test(v);
  let malformed = false;
  for (const r of records) {
    if (!r || typeof r.who !== "string" || !digest(r.node) || !Array.isArray(r.clibs)) {
      malformed = true;
      errors.push("invalid identity, node digest or C output list");
      continue;
    }
    const paths = new Set();
    for (const x of r.clibs) {
      if (!x || typeof x.path !== "string" || !x.path || !digest(x.sha256) || paths.has(x.path)) {
        malformed = true;
        errors.push("invalid or duplicate C output");
        break;
      }
      paths.add(x.path);
    }
  }
  if (malformed) return { ok: false, node: "unverified", differs: [], errors, records: records.length, clibs: 0 };
  for (const r of records) {
    if (seenWho.has(r.who)) errors.push(`duplicate build record ${r.who}`);
    seenWho.add(r.who);
    const m = /^([^/]+)\/([ab])$/.exec(r.who);
    if (!m) { errors.push(`invalid build identity ${r.who} (expected host/a or host/b)`); continue; }
    const roots = hosts.get(m[1]) ?? new Set();
    roots.add(m[2]);
    hosts.set(m[1], roots);
  }
  if (hosts.size !== 2) errors.push(`needs two independent hosts, got ${hosts.size}`);
  for (const [host, roots] of hosts) {
    if (roots.size !== 2 || !roots.has("a") || !roots.has("b")) errors.push(`${host} needs root a and root b`);
  }
  const paths = [...new Set(records.flatMap((r) => r.clibs.map((x) => x.path)))].sort();
  if (records.length && paths.length === 0) errors.push("no C outputs in any record: nothing was judged");
  const differs = [];
  for (const p of paths) {
    const by = Object.fromEntries(records.map((r) => [r.who, r.clibs.find((x) => x.path === p)?.sha256 ?? null]));
    if (new Set(Object.values(by)).size !== 1) differs.push({ path: p, by });
  }
  const node = new Set(records.map((r) => r.node)).size === 1 ? "same" : "differs";
  const ok = errors.length === 0 && differs.length === 0 && !(opts.strict && node !== "same");
  return { ok, node, differs, errors, records: records.length, clibs: paths.length };
}

export function render(r) {
  const out = [];
  for (const e of r.errors) out.push(`REFUSED ${e}`);
  for (const d of r.differs) {
    out.push(`DIFFERS ${d.path} ${Object.entries(d.by).map(([w, s]) => `${w}=${s ? s.slice(0, 12) : "missing"}`).join(" ")}`);
  }
  out.push(`C outputs: ${r.clibs - r.differs.length}/${r.clibs} identical across ${r.records} builds`);
  out.push(`node binary: ${r.node}${r.ok && r.node === "differs" ? " (dated exception: rustc 1.96 LLVM, until 1.101)" : ""}`);
  out.push(r.ok ? "PASS" : "FAIL");
  return out.join("\n");
}

export function main(argv) {
  const [cmd, ...rest] = argv;
  try {
    if (cmd === "record") {
      const o = {};
      for (let i = 0; i < rest.length; i += 2) o[rest[i].replace(/^--/, "")] = rest[i + 1];
      for (const k of ["who", "target-dir", "node", "out"]) if (!o[k]) throw new Error(`--${k} is required`);
      const r = { who: o.who, node: sha256(o.node), clibs: clibs(o["target-dir"]) };
      fs.writeFileSync(o.out, JSON.stringify(r, null, 1) + "\n");
      console.log(`${o.who}: node ${r.node}, ${r.clibs.length} C outputs`);
      return 0;
    }
    if (cmd === "judge") {
      const strict = rest.includes("--strict");
      const files = rest.filter((x) => x !== "--strict");
      const r = judge(files.map((f) => JSON.parse(fs.readFileSync(f, "utf8"))), { strict });
      console.log(render(r));
      return r.ok ? 0 : 1;
    }
    console.error("usage: repro-container.mjs record --who w --target-dir d --node f --out f | judge [--strict] <record.json>...");
    return 2;
  } catch (e) {
    console.error(String(e.message || e));
    return 2;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) process.exit(main(process.argv.slice(2)));
