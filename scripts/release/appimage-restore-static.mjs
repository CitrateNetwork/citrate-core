#!/usr/bin/env node
// created: 2026-12-14 | branch: feat/v60-l0-wp24y-appimage-static-pins | author: Larry Klosowski | status: active
//
// appimage-restore-static.mjs: put every STATIC sidecar back into a built AppImage as staged.
//
// Why: the AppImage step (Tauri's linuxdeploy) sets RUNPATH $ORIGIN/../lib on every ELF in
// usr/bin. A dynamically linked sidecar keeps working (check-bundle compares its code identity).
// A static-pie one does not: patchelf moves its PT_DYNAMIC, and it crashes at start. In 0.6.1 RC1
// the bundled Codex CLI (musl static-pie) exited 139 on `codex --version` from the AppImage, while
// the .deb's copy (the pinned bytes) ran. A static binary loads no shared library, so it needs no
// RUNPATH: it ships exactly as staged.
//
// What it does, after `tauri build` and before the AppImage is hashed or signed:
//   1. reads the squashfs at the offset the runtime's ELF header gives (check-bundle's elfEnd) and
//      extracts it with unsquashfs (reads only; nothing is run from the image);
//   2. for each externalBin of the overlay whose staged file is a static ELF (check-bundle's
//      isStaticElf) and whose bundled copy differs, copies the staged bytes back (mode 0755);
//   3. if anything changed, rebuilds the squashfs with mksquashfs, using the image's own compressor
//      and block size (`unsquashfs -s`), and writes runtime bytes + new squashfs over the file;
//   4. extracts the result again and checks every static sidecar equals its staged file.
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

/** The compressor and block size from `unsquashfs -s` output. */
export function squashfsParams(text) {
  const comp = /Compression\s+(\w+)/.exec(text);
  const block = /Block size\s+(\d+)/.exec(text);
  if (!comp || !block) throw new Error("cannot read the squashfs superblock (compression, block size)");
  return { comp: comp[1], block: Number(block[1]) };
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
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "appimage-static-"));
  const lines = [];
  try {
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
      const params = squashfsParams(execFileSync("unsquashfs", ["-s", "-o", String(off), file], { encoding: "utf8" }));
      const sq = path.join(scratch, "new.squashfs");
      execFileSync("mksquashfs", [root, sq, "-comp", params.comp, "-b", String(params.block), "-root-owned", "-noappend", "-quiet"], {
        stdio: ["ignore", "ignore", "inherit"],
      });
      const runtime = Buffer.alloc(off);
      const rfd = fs.openSync(file, "r");
      fs.readSync(rfd, runtime, 0, off, 0);
      fs.closeSync(rfd);
      const tmpOut = `${file}.static-restore.tmp`;
      fs.writeFileSync(tmpOut, Buffer.concat([runtime, fs.readFileSync(sq)]));
      fs.chmodSync(tmpOut, 0o755);
      fs.renameSync(tmpOut, file);
      lines.push(`rebuilt the squashfs (${params.comp}, block ${params.block}) behind the original runtime (${off} bytes)`);
    }
    // 4. Re-read the image: every static sidecar is the staged file.
    const check = path.join(scratch, "check");
    extract(file, off, check);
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
