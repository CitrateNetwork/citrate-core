#!/usr/bin/env node
// created: 2026-12-14 | branch: feat/v60-l0-wp24y-appimage-static-pins | author: Larry Klosowski | status: active
//
// appimage-restore-static.mjs: put every STATIC sidecar back into a built AppImage as staged.
//
// Why: the AppImage step (Tauri's linuxdeploy) sets RUNPATH $ORIGIN/../lib on every ELF in
// usr/bin. A dynamically linked sidecar keeps working (check-bundle compares its code identity).
// A static-pie one does not: patchelf moves its PT_DYNAMIC, and it crashes at start (a release
// candidate's bundled Codex CLI, a musl static-pie, exited 139 on `codex --version` from the
// AppImage, while the .deb's copy, the pinned bytes, ran). A static binary loads no shared library, so it needs no
// RUNPATH: it ships exactly as staged.
//
// What it does, after `tauri build` and before the AppImage is hashed or signed:
//   1. reads the squashfs at the offset the runtime's ELF header gives (check-bundle's elfEnd) and
//      extracts it with unsquashfs (reads only; nothing is run from the image);
//   2. for each externalBin of the overlay whose staged file is a static ELF (check-bundle's
//      isStaticElf) and whose bundled copy differs, copies the staged bytes back (mode 0755);
//   3. if anything changed, rebuilds the squashfs with mksquashfs using the image's own settings
//      (`unsquashfs -s`: compressor and its level, block size, xattrs, the creation time; every
//      entry root-owned as in the original, else it refuses), and writes runtime bytes + new
//      squashfs over the file;
//   4. compares the FULL tree of the new image with the original: the superblock settings, every
//      path, its type, mode, owner, symlink target and size (`unsquashfs -lln`), and the sha256 of
//      every regular file (both extracted). Anything that differs other than the bytes (and size) of
//      a restored static sidecar fails; mtimes are not compared (the restored file is new). Then
//      every static sidecar must equal its staged file.
//   --smoke additionally runs `<sidecar> --version` for each static sidecar built for this host's
//   architecture and requires exit 0 (a static binary needs nothing else to start).
//
// Usage: node scripts/release/appimage-restore-static.mjs --appimage <file> --overlay <conf>
//          --target <triple> [--smoke]
// Exit 0: done (prints what it restored, or that nothing needed it); 1: any check failed.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { elfEnd, expectedFromStaged, isStaticElf } from "../check-bundle.mjs";

const sha = (b) => createHash("sha256").update(b).digest("hex");
const die = (m) => {
  console.error(`appimage-restore-static: ${m}`);
  process.exit(1);
};

/** The settings mksquashfs must reproduce, from `unsquashfs -s` output. Fails closed on a
 *  compressor option it cannot carry over. */
export function squashfsParams(text) {
  const comp = /^Compression\s+(\w+)/m.exec(text);
  const block = /^Block size\s+(\d+)/m.exec(text);
  const xattrIds = /^Number of xattr ids\s+(\d+)/m.exec(text);
  const ids = /^Number of ids\s+(\d+)/m.exec(text);
  // An xattr table (even an empty one, "Number of xattr ids 0") or none ("Xattrs are not stored").
  const xattrs = xattrIds ? `table, ${xattrIds[1]} ids` : /^Xattrs are not stored/m.test(text) ? "none" : null;
  if (!comp || !block || !xattrs || !ids) throw new Error("cannot read the squashfs superblock (compression, block size, ids, xattrs)");
  const level = /^\s*compression-level\s+(\d+)/im.exec(text) || /^\s*Compression level\s+(\d+)/m.exec(text);
  // Any other compressor option line (dictionary size, filters, window size, ...) is not carried.
  const known = /^(Compression|Block size|Filesystem|Creation|Inodes|Data|Uids|Fragments|Always|Xattrs|Duplicates|Number of|Found a valid|No |\s*compression-level|\s*Compression level)/;
  const unknown = text.split("\n").filter((l) => l.trim() && !known.test(l));
  if (unknown.length) throw new Error(`squashfs options this script does not carry over: ${unknown.join("; ")}`);
  const mkfs = /^Creation or last append time\s+(.+)$/m.exec(text);
  return {
    comp: comp[1],
    block: Number(block[1]),
    level: level ? Number(level[1]) : null,
    xattrs,
    ids: Number(ids[1]),
    mkfsEpoch: mkfs && /1970/.test(mkfs[1]) && /00:00:00/.test(mkfs[1]) ? 0 : null,
  };
}

/** `unsquashfs -lln` lines as { path: { mode, owner, size, link } } (mtime dropped). */
export function parseListing(text) {
  const out = new Map();
  for (const line of text.split("\n")) {
    const m = /^(\S{10})\s+(\d+\/\d+)\s+(\d+)\s+\d{4}-\d{2}-\d{2}\s+\d{2}:\d{2}\s+squashfs-root(\/.*)?$/.exec(line);
    if (!m) continue;
    let p = m[4] || "/";
    let link = null;
    if (m[1][0] === "l") {
      const i = p.indexOf(" -> ");
      link = p.slice(i + 4);
      p = p.slice(0, i);
    }
    out.set(p, { mode: m[1], owner: m[2], size: Number(m[3]), link });
  }
  return out;
}

/** Every difference between two images' listings and trees except the content of `allowed`
 *  (paths like /usr/bin/codex). */
export function treeDiff(before, after, beforeRoot, afterRoot, allowed) {
  const problems = [];
  for (const p of new Set([...before.keys(), ...after.keys()])) {
    const a = before.get(p);
    const b = after.get(p);
    if (!a || !b) {
      problems.push(`${p}: ${a ? "missing from" : "added to"} the rebuilt image`);
      continue;
    }
    for (const k of ["mode", "owner", "link"]) if (a[k] !== b[k]) problems.push(`${p}: ${k} ${a[k]} -> ${b[k]}`);
    if (a.mode[0] === "-" && !allowed.has(p)) {
      if (a.size !== b.size) problems.push(`${p}: size ${a.size} -> ${b.size}`);
      else if (sha(fs.readFileSync(path.join(beforeRoot, p))) !== sha(fs.readFileSync(path.join(afterRoot, p)))) problems.push(`${p}: content differs`);
    }
  }
  return problems;
}

/** e_machine of an ELF file, and whether this host can run it. */
export function elfMachine(b) {
  return b[5] === 1 ? b.readUInt16LE(18) : b.readUInt16BE(18);
}
const HOST_MACHINE = { x64: 62, arm64: 183 }[process.arch];

function extract(file, off, dir) {
  execFileSync("unsquashfs", ["-q", "-n", "-o", String(off), "-d", dir, file], { stdio: ["ignore", "ignore", "inherit"] });
}

export function restore({ appimage, overlay, target, smoke = false, srcTauri }) {
  const file = path.resolve(appimage);
  const exp = expectedFromStaged({ overlay, target, srcTauri });
  const statics = exp.binaries.filter((b) => fs.existsSync(b.staged) && isStaticElf(fs.readFileSync(b.staged)));
  const head = Buffer.alloc(64);
  const fd = fs.openSync(file, "r");
  fs.readSync(fd, head, 0, 64, 0);
  fs.closeSync(fd);
  const off = elfEnd(head);
  const scratch = fs.mkdtempSync(path.join(path.dirname(file), ".appimage-static-"));
  const lines = [];
  try {
    const listOf = (img) => parseListing(execFileSync("unsquashfs", ["-lln", "-o", String(off), img], { encoding: "utf8", maxBuffer: 1 << 28 }));
    const paramsOf = (img) => squashfsParams(execFileSync("unsquashfs", ["-s", "-o", String(off), img], { encoding: "utf8" }));
    const orig = path.join(scratch, "orig");
    extract(file, off, orig);
    const origList = listOf(file);
    const origParams = paramsOf(file);
    const root = path.join(scratch, "root");
    extract(file, off, root);
    const restored = [];
    for (const b of statics) {
      const p = path.join(root, "usr", "bin", b.name);
      if (!fs.existsSync(p)) throw new Error(`usr/bin/${b.name} is missing from the AppImage`);
      const want = fs.readFileSync(b.staged);
      if (sha(fs.readFileSync(p)) === sha(want)) {
        lines.push(`${b.name}: static, already as staged (${sha(want).slice(0, 16)})`);
        continue;
      }
      fs.writeFileSync(p, want);
      fs.chmodSync(p, 0o755);
      restored.push(b.name);
      lines.push(`${b.name}: static, restored to the staged bytes (${sha(want).slice(0, 16)})`);
    }
    if (restored.length) {
      const params = origParams;
      const owners = new Set([...origList.values()].map((e) => e.owner));
      if (owners.size !== 1 || !owners.has("0/0")) throw new Error(`the image has owners other than 0/0 (${[...owners].join(", ")}); this script rebuilds root-owned images only`);
      const sq = path.join(scratch, "new.squashfs");
      const opt = [root, sq, "-comp", params.comp, "-b", String(params.block), "-root-owned", "-noappend", "-quiet"];
      if (params.level !== null) opt.push("-Xcompression-level", String(params.level));
      opt.push(params.xattrs === "none" ? "-no-xattrs" : "-xattrs");
      if (params.mkfsEpoch !== null) opt.push("-mkfs-time", String(params.mkfsEpoch));
      execFileSync("mksquashfs", opt, { stdio: ["ignore", "ignore", "inherit"] });
      const runtime = Buffer.alloc(off);
      const rfd = fs.openSync(file, "r");
      fs.readSync(rfd, runtime, 0, off, 0);
      fs.closeSync(rfd);
      const tmpOut = `${file}.static-restore.tmp`;
      fs.writeFileSync(tmpOut, Buffer.concat([runtime, fs.readFileSync(sq)]));
      fs.chmodSync(tmpOut, 0o755);
      fs.renameSync(tmpOut, file);
      lines.push(
        `rebuilt the squashfs (${params.comp}${params.level !== null ? ` level ${params.level}` : " default level"}, block ${params.block}, ` +
          `xattrs ${params.xattrs}, root-owned${params.mkfsEpoch !== null ? ", mkfs-time 0" : ""}) behind the original runtime (${off} bytes)`,
      );
    }
    // 4. The full tree of the image now against the original: only the restored files may differ.
    const check = path.join(scratch, "check");
    extract(file, off, check);
    const newParams = paramsOf(file);
    for (const k of ["comp", "block", "level", "xattrs", "ids"]) {
      if (origParams[k] !== newParams[k]) throw new Error(`the rebuilt squashfs changed ${k}: ${origParams[k]} -> ${newParams[k]}`);
    }
    const allowed = new Set(restored.map((n) => `/usr/bin/${n}`));
    const diff = treeDiff(origList, listOf(file), orig, check, allowed);
    if (diff.length) throw new Error(`the rebuilt image differs from the original beyond the restored sidecars:\n  ${diff.slice(0, 40).join("\n  ")}`);
    lines.push(`full tree compared with the original: ${origList.size} entries; only ${restored.length ? [...allowed].join(", ") : "nothing"} differs`);
    for (const b of statics) {
      const got = sha(fs.readFileSync(path.join(check, "usr", "bin", b.name)));
      if (got !== sha(fs.readFileSync(b.staged))) throw new Error(`usr/bin/${b.name} is still not the staged file after the restore`);
      if (smoke && elfMachine(fs.readFileSync(b.staged)) === HOST_MACHINE) {
        const r = spawnSync(path.join(check, "usr", "bin", b.name), ["--version"], { encoding: "utf8", timeout: 30_000 });
        const out = `${r.stdout || ""}${r.stderr || ""}`.trim().split("\n")[0];
        if (r.status !== 0) throw new Error(`${b.name} --version from the AppImage exited ${r.status ?? r.signal}: ${out}`);
        lines.push(`${b.name} --version from the AppImage: ${out}`);
      }
    }
    lines.push(statics.length ? `${statics.length} static sidecar(s) as staged: ${statics.map((b) => b.name).join(", ")}` : "no static sidecar in the overlay");
    return lines;
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

function arg(args, name) {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const a = process.argv.slice(2);
  const o = { appimage: arg(a, "--appimage"), overlay: arg(a, "--overlay"), target: arg(a, "--target"), smoke: a.includes("--smoke") };
  if (!o.appimage || !o.overlay || !o.target) die("usage: --appimage <file> --overlay <conf> --target <triple> [--smoke]");
  try {
    for (const l of restore(o)) console.log(`appimage-restore-static: ${l}`);
  } catch (e) {
    die(e.message);
  }
}
