#!/usr/bin/env node
// created: 2026-12-12 | branch: feat/v60-l0-wp18h-bundled-agents-061
// author: Larry Klosowski (ACP-061 A61-1b; Claude Opus 5.5)
// status: active
//
// Stages the bundle resources of the ACP agents Core ships on its bundled Node (release/
// agents.lock.json rows with delivery "bundled" and runtime "node"; today Codex's codex-acp) into
// src-tauri/agents/<package>/, and checks Core's committed Node preload. Run before `tauri build`
// on every macOS and Linux release job (release.yml, scripts/release/linux-x86_64-build.sh).
//
// For each such row: the npm tarball named by its `any` artifact is fetched (or read from
// --from <dir>, where it sits under its URL's basename), refused unless its sha256 is the lock's,
// and only `package/<entry.path>` and `package/LICENSE` are extracted; the entry is refused unless
// its sha256 is the lock's entry sha256. Nothing else from the package ships.
//
// The preload (src-tauri/agents/node/citrate/preload.cjs) must be byte-identical to
// citrate-acp-host's NODE_PRELOAD_JS, the text the launch pins at spawn.
//
// Data sources (Rule 7): release/agents.lock.json; the npm registry (or a directory of the same
// tarballs); crates/citrate-acp-host/src/install.rs.
//
//   node scripts/stage-agent-resources.mjs [--from <dir>] [--check-only]
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
export const LOCK = "release/agents.lock.json";
export const PRELOAD = "src-tauri/agents/node/citrate/preload.cjs";
export const INSTALL_RS = "crates/citrate-acp-host/src/install.rs";

const sha256 = (b) => createHash("sha256").update(b).digest("hex");
const die = (m) => {
  throw new Error(m);
};

/** The NODE_PRELOAD_JS text compiled into Core (install.rs). */
export function preloadText(root = ROOT) {
  const src = fs.readFileSync(path.join(root, INSTALL_RS), "utf8");
  const m = /pub const NODE_PRELOAD_JS: &str = r#"([\s\S]*?)"#;/.exec(src);
  if (!m) die(`${INSTALL_RS}: NODE_PRELOAD_JS not found`);
  return m[1];
}

/** Errors when the committed preload is not Core's text. */
export function preloadErrors(root = ROOT) {
  const f = path.join(root, PRELOAD);
  if (!fs.existsSync(f)) return [`${PRELOAD} is missing`];
  return fs.readFileSync(f, "utf8") === preloadText(root)
    ? []
    : [`${PRELOAD} is not citrate-acp-host's NODE_PRELOAD_JS (the launch pins that text)`];
}

/** The bundled Node rows: what to stage and where. */
export function nodeRows(root = ROOT) {
  const lock = JSON.parse(fs.readFileSync(path.join(root, LOCK), "utf8"));
  const out = [];
  for (const a of lock.agents || []) {
    if (a.delivery !== "bundled" || a.runtime !== "node") continue;
    const art = (a.artifacts || []).find((x) => x.platform === "any");
    if (!art || !/^https:\/\//.test(art.url || "") || !/^[0-9a-f]{64}$/.test(art.sha256 || "")) die(`${a.id}: no pinned npm tarball (platform any, https url, sha256)`);
    const e = a.entry || {};
    if (!e.path || e.path.split("/").some((p) => !p || p === "." || p === "..") || !/^[0-9a-f]{64}$/.test(e.sha256 || "")) die(`${a.id}: malformed entry`);
    // @scope/name-<version>.tgz -> name
    const pkg = /\/-\/([a-z0-9._-]+?)-\d[^/]*\.tgz$/.exec(art.url);
    if (!pkg) die(`${a.id}: cannot read the package name from ${art.url}`);
    out.push({ id: a.id, url: art.url, sha256: art.sha256, entry: e.path, entrySha256: e.sha256, dir: `src-tauri/agents/${pkg[1]}` });
  }
  return out;
}

async function tarball(row, from) {
  if (from) return fs.readFileSync(path.join(from, path.basename(row.url)));
  const r = await fetch(row.url);
  if (!r.ok) die(`${row.id}: ${row.url}: HTTP ${r.status}`);
  return Buffer.from(await r.arrayBuffer());
}

/** Stages one row from its tarball bytes; throws (nothing written) on any mismatch. */
export function stageRow(root, row, tgz) {
  const got = sha256(tgz);
  if (got !== row.sha256) die(`${row.id}: ${path.basename(row.url)} has sha256 ${got}, pinned ${row.sha256}; nothing staged`);
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "agent-res-"));
  try {
    const t = path.join(tmp, "pkg.tgz");
    fs.writeFileSync(t, tgz);
    execFileSync("tar", ["-xzf", t, "-C", tmp, `package/${row.entry}`, "package/LICENSE"]);
    const entry = fs.readFileSync(path.join(tmp, "package", row.entry));
    const es = sha256(entry);
    if (es !== row.entrySha256) die(`${row.id}: ${row.entry} has sha256 ${es}, pinned ${row.entrySha256}; nothing staged`);
    const dest = path.join(root, row.dir);
    fs.rmSync(dest, { recursive: true, force: true });
    fs.mkdirSync(path.dirname(path.join(dest, row.entry)), { recursive: true });
    fs.writeFileSync(path.join(dest, row.entry), entry, { mode: 0o644 });
    fs.copyFileSync(path.join(tmp, "package", "LICENSE"), path.join(dest, "LICENSE"));
    return { id: row.id, dest: row.dir, entrySha256: es };
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

async function main(argv) {
  const fromAt = argv.indexOf("--from");
  const from = fromAt >= 0 ? argv[fromAt + 1] : null;
  const errors = preloadErrors();
  if (errors.length) die(errors.join("\n"));
  const rows = nodeRows();
  if (argv.includes("--check-only")) {
    process.stdout.write(`preload ok; ${rows.length} bundled Node agent(s): ${rows.map((r) => r.id).join(", ")}\n`);
    return;
  }
  for (const row of rows) {
    const s = stageRow(ROOT, row, await tarball(row, from));
    process.stdout.write(`✓ ${s.id}: ${s.dest} (entry sha256 ${s.entrySha256}, matches the lock)\n`);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main(process.argv.slice(2)).catch((e) => {
    process.stderr.write(`stage-agent-resources: ${e.message}\n`);
    process.exit(1);
  });
}
