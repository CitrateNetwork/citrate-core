// created: 2026-12-14 | branch: feat/v60-l0-wp24y-appimage-static-pins | author: Larry Klosowski | status: active
// appimage-restore-static.mjs: the squashfs settings it carries over, the listing it parses and the
// full-tree comparison that must refuse any difference other than a restored static sidecar.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { parseListing, squashfsParams, treeDiff } from "./appimage-restore-static.mjs";

// `unsquashfs -s` of a release candidate's x86_64 AppImage (squashfs at offset 944632).
const SUPERBLOCK = `Found a valid SQUASHFS 4:0 superblock on rc1.AppImage.
Creation or last append time Thu Jan  1 00:00:00 1970
Filesystem size 880719049 bytes (860077.20 Kbytes / 839.92 Mbytes)
Compression zstd
Block size 131072
Filesystem is exportable via NFS
Inodes are compressed
Data is compressed
Uids/Gids (Id table) are compressed
Fragments are compressed
Always-use-fragments option is not specified
Xattrs are compressed
Duplicates are removed
Number of fragments 120
Number of inodes 2065
Number of ids 1
Number of xattr ids 0
`;

describe("squashfsParams: the settings the rebuild must reproduce", () => {
  it("reads a release AppImage's superblock: zstd at the default level, no xattrs, mkfs-time 0", () => {
    expect(squashfsParams(SUPERBLOCK)).toEqual({ comp: "zstd", block: 131072, level: null, xattrs: "table, 0 ids", ids: 1, mkfsEpoch: 0 });
  });
  it("tells an empty xattr table from none (the rebuild must keep which one the image had)", () => {
    const none = SUPERBLOCK.replace("Xattrs are compressed\n", "Xattrs are not stored\n").replace("Number of xattr ids 0\n", "");
    expect(squashfsParams(none).xattrs).toBe("none");
  });
  it("carries a stored compression level", () => {
    const s = SUPERBLOCK.replace("Compression zstd\n", "Compression zstd\n\tcompression-level 19\n");
    expect(squashfsParams(s).level).toBe(19);
  });
  it("refuses a compressor option it does not carry over, and a superblock it cannot read", () => {
    expect(() => squashfsParams(SUPERBLOCK.replace("Compression zstd\n", "Compression xz\n\tDictionary size 1048576\n"))).toThrow(/does not carry over/);
    expect(() => squashfsParams("Compression zstd\n")).toThrow(/cannot read the squashfs superblock/);
  });
});

const LISTING = `drwxr-xr-x 0/0                     186 2026-12-14 01:05 squashfs-root
lrwxrwxrwx 0/0                      16 2026-12-14 01:04 squashfs-root/.DirIcon -> Citrate Core.png
-rwxr-xr-x 0/0                     274 2026-12-14 01:05 squashfs-root/AppRun
lrwxrwxrwx 0/0                      43 2026-12-14 01:05 squashfs-root/Citrate Core.desktop -> usr/share/applications/Citrate Core.desktop
-rw-r--r-- 0/0                   16829 2026-12-14 01:04 squashfs-root/Citrate Core.png
`;

describe("parseListing: unsquashfs -lln, mtimes dropped", () => {
  it("keeps mode, owner, size and symlink target per path, names with spaces included", () => {
    const l = parseListing(LISTING);
    expect([...l.keys()]).toEqual(["/", "/.DirIcon", "/AppRun", "/Citrate Core.desktop", "/Citrate Core.png"]);
    expect(l.get("/AppRun")).toEqual({ mode: "-rwxr-xr-x", owner: "0/0", size: 274, link: null });
    expect(l.get("/Citrate Core.desktop").link).toBe("usr/share/applications/Citrate Core.desktop");
  });
});

let dir;
beforeEach(() => { dir = fs.mkdtempSync(path.join(os.tmpdir(), "ais-tree-")); });
afterEach(() => { fs.rmSync(dir, { recursive: true, force: true }); });

/** Two trees with usr/bin/codex and usr/bin/goose-acp, and their listings. */
function trees() {
  const a = path.join(dir, "a");
  const b = path.join(dir, "b");
  for (const r of [a, b]) {
    fs.mkdirSync(path.join(r, "usr/bin"), { recursive: true });
    fs.writeFileSync(path.join(r, "usr/bin/goose-acp"), "goose");
  }
  fs.writeFileSync(path.join(a, "usr/bin/codex"), "patched codex");
  fs.writeFileSync(path.join(b, "usr/bin/codex"), "pinned codex!");
  const ls = (codexSize) =>
    new Map([
      ["/", { mode: "drwxr-xr-x", owner: "0/0", size: 3, link: null }],
      ["/usr/bin/codex", { mode: "-rwxr-xr-x", owner: "0/0", size: codexSize, link: null }],
      ["/usr/bin/goose-acp", { mode: "-rwxr-xr-x", owner: "0/0", size: 5, link: null }],
      ["/.DirIcon", { mode: "lrwxrwxrwx", owner: "0/0", size: 9, link: "icon.png" }],
    ]);
  return { a, b, before: ls(13), after: ls(13) };
}

describe("treeDiff: nothing but a restored static sidecar may differ", () => {
  const allowed = new Set(["/usr/bin/codex"]);
  it("passes when only the restored sidecar's bytes differ", () => {
    const t = trees();
    expect(treeDiff(t.before, t.after, t.a, t.b, allowed)).toEqual([]);
  });
  it("refuses another file whose content changed", () => {
    const t = trees();
    fs.writeFileSync(path.join(t.b, "usr/bin/goose-acp"), "GOOSE");
    expect(treeDiff(t.before, t.after, t.a, t.b, allowed)).toEqual(["/usr/bin/goose-acp: content differs"]);
  });
  it("refuses a changed mode, owner or symlink target, even on the restored path", () => {
    const t = trees();
    t.after.set("/usr/bin/codex", { ...t.after.get("/usr/bin/codex"), mode: "-rw-r--r--" });
    t.after.set("/usr/bin/goose-acp", { ...t.after.get("/usr/bin/goose-acp"), owner: "1000/1000" });
    t.after.set("/.DirIcon", { ...t.after.get("/.DirIcon"), link: "other.png" });
    expect(treeDiff(t.before, t.after, t.a, t.b, allowed).sort()).toEqual(
      ["/.DirIcon: link icon.png -> other.png", "/usr/bin/codex: mode -rwxr-xr-x -> -rw-r--r--", "/usr/bin/goose-acp: owner 0/0 -> 1000/1000"].sort(),
    );
  });
  it("refuses a path added to or missing from the rebuilt image", () => {
    const t = trees();
    t.after.delete("/usr/bin/goose-acp");
    t.after.set("/usr/bin/extra", { mode: "-rwxr-xr-x", owner: "0/0", size: 1, link: null });
    expect(treeDiff(t.before, t.after, t.a, t.b, allowed).sort()).toEqual(
      ["/usr/bin/extra: added to the rebuilt image", "/usr/bin/goose-acp: missing from the rebuilt image"].sort(),
    );
  });
});
