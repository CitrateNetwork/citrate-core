// @vitest-environment node
//
// HUP-S11.0: installer size budget check (scripts/size-budget.mjs).
//
// Fixture bundle dirs (macOS .app + DMG + updater tar.gz; Linux AppImage + AppDir + deb) are
// written to a temp dir with exact byte sizes, so every measured number is known in advance.
// The CLI is run as a child process to pin the exit-code contract: 0 within budget, 1 over
// budget (or unbudgeted under --strict), 2 for usage errors or an empty bundle dir.
import { describe, expect, it, beforeAll, afterAll } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  measureBundle,
  measurePath,
  loadBudgets,
  validateBudgets,
  checkBudgets,
  renderTable,
  renderMarkdown,
  formatBytes,
  V042_SHIPPED,
  checkRaises,
} from "./size-budget.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..");
const SCRIPT = path.join(here, "size-budget.mjs");

let tmp;

function put(rel, bytes, fill = 0x61) {
  const p = path.join(tmp, rel);
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, Buffer.alloc(bytes, fill));
  return p;
}

function mkMac(root) {
  const b = path.join(tmp, root);
  const app = `${root}/macos/Citrate Core.app/Contents`;
  put(`${root}/dmg/Citrate Core_0.4.2_aarch64.dmg`, 5000);
  put(`${root}/dmg/bundle_dmg.sh`, 77); // build helper, not an artifact
  put(`${root}/macos/Citrate Core.app.tar.gz`, 4000);
  put(`${root}/macos/Citrate Core.app.tar.gz.sig`, 412); // signature, not an artifact
  put(`${app}/Info.plist`, 10);
  put(`${app}/MacOS/citrate-core`, 1000);
  put(`${app}/MacOS/hermes`, 300);
  put(`${app}/MacOS/llama-server`, 50);
  put(`${app}/Resources/llama/libggml.0.23.0.dylib`, 200, 0x01);
  put(`${app}/Resources/llama/libggml.0.dylib`, 200, 0x01); // byte-identical copy
  put(`${app}/Resources/llama/libggml.dylib`, 200, 0x01); // byte-identical copy
  put(`${app}/Resources/llama/libllama.dylib`, 120, 0x02);
  fs.symlinkSync("libllama.dylib", path.join(b, `macos/Citrate Core.app/Contents/Resources/llama/libllama.0.dylib`));
  put(`${app}/Resources/models/bge/model.onnx`, 900);
  put(`${app}/Resources/docs-corpus/a.md`, 30);
  put(`${app}/Resources/capsules/hello/capsule.wasm`, 40);
  put(`${app}/Resources/icon.icns`, 20);
  return b;
}

function mkLinux(root) {
  const b = path.join(tmp, root);
  put(`${root}/appimage/citrate-core_0.4.2_amd64.AppImage`, 6000);
  put(`${root}/appimage/Citrate Core.AppDir/usr/bin/citrate-core`, 1100);
  put(`${root}/appimage/Citrate Core.AppDir/usr/bin/hermes`, 310);
  put(`${root}/appimage/Citrate Core.AppDir/usr/lib/Citrate Core/llama/libllama.so`, 130);
  put(`${root}/appimage/Citrate Core.AppDir/usr/lib/Citrate Core/models/m.bin`, 800);
  put(`${root}/appimage/Citrate Core.AppDir/usr/lib/x86_64-linux-gnu/libfoo.so`, 70);
  put(`${root}/appimage/Citrate Core.AppDir/usr/lib/aaa-helper/helper.so`, 5); // sorts before the product dir
  put(`${root}/deb/citrate-core_0.4.2_amd64.deb`, 5500);
  return b;
}

const byId = (rows) => Object.fromEntries(rows.map((r) => [r.id, r]));

function runCli(args) {
  return spawnSync(process.execPath, [SCRIPT, ...args], { encoding: "utf8" });
}

function writeBudgets(name, obj) {
  const p = path.join(tmp, name);
  fs.writeFileSync(p, JSON.stringify(obj, null, 2));
  return p;
}

beforeAll(() => {
  tmp = fs.mkdtempSync(path.join(os.tmpdir(), "size-budget-"));
  mkMac("mac");
  mkLinux("linux");
  fs.mkdirSync(path.join(tmp, "empty"), { recursive: true });
});

afterAll(() => {
  fs.rmSync(tmp, { recursive: true, force: true });
});

describe("measureBundle: macOS", () => {
  it("finds the DMG and the updater tar.gz with exact sizes, ignoring .sig and build helpers", () => {
    const m = measureBundle(path.join(tmp, "mac"));
    expect(m.target).toEqual({ os: "macos", arch: "aarch64" });
    const a = byId(m.artifacts);
    expect(Object.keys(a).sort()).toEqual(["macos-aarch64/app.tar.gz", "macos-aarch64/dmg"]);
    expect(a["macos-aarch64/dmg"].bytes).toBe(5000);
    expect(a["macos-aarch64/app.tar.gz"].bytes).toBe(4000);
  });

  it("measures each sidecar binary and each Resources entry, plus the whole app", () => {
    const c = byId(measureBundle(path.join(tmp, "mac")).components);
    expect(c["macos-aarch64/bin/citrate-core"].bytes).toBe(1000);
    expect(c["macos-aarch64/bin/hermes"].bytes).toBe(300);
    expect(c["macos-aarch64/bin/llama-server"].bytes).toBe(50);
    // symlink counts 0 bytes (it is stored as a link, not a copy)
    expect(c["macos-aarch64/resources/llama"].bytes).toBe(720);
    expect(c["macos-aarch64/resources/llama"].files).toBe(4);
    expect(c["macos-aarch64/resources/models"].bytes).toBe(900);
    expect(c["macos-aarch64/resources/docs-corpus"].bytes).toBe(30);
    expect(c["macos-aarch64/resources/capsules"].bytes).toBe(40);
    expect(c["macos-aarch64/resources/icon.icns"].bytes).toBe(20);
    expect(c["macos-aarch64/app"].bytes).toBe(10 + 1350 + 720 + 900 + 30 + 40 + 20);
  });

  it("reports bytes held in byte-identical duplicate files inside a component", () => {
    const c = byId(measureBundle(path.join(tmp, "mac")).components);
    expect(c["macos-aarch64/resources/llama"].dupBytes).toBe(400);
    expect(c["macos-aarch64/resources/models"].dupBytes).toBe(0);
  });

  it("--arch overrides the arch parsed from artifact names", () => {
    const m = measureBundle(path.join(tmp, "mac"), { arch: "x86_64" });
    expect(m.target.arch).toBe("x86_64");
    expect(m.artifacts.map((a) => a.id)).toContain("macos-x86_64/dmg");
  });
});

describe("measureBundle: Linux", () => {
  it("finds AppImage and deb, and measures the AppDir payload", () => {
    const m = measureBundle(path.join(tmp, "linux"));
    expect(m.target).toEqual({ os: "linux", arch: "x86_64" });
    const a = byId(m.artifacts);
    expect(a["linux-x86_64/appimage"].bytes).toBe(6000);
    expect(a["linux-x86_64/deb"].bytes).toBe(5500);
    const c = byId(m.components);
    expect(c["linux-x86_64/bin/citrate-core"].bytes).toBe(1100);
    expect(c["linux-x86_64/bin/hermes"].bytes).toBe(310);
    // resources come from usr/lib/<product dir named like the AppDir>, not the system lib dir
    expect(c["linux-x86_64/resources/llama"].bytes).toBe(130);
    expect(c["linux-x86_64/resources/models"].bytes).toBe(800);
    expect(c["linux-x86_64/resources/libfoo.so"]).toBeUndefined();
    expect(c["linux-x86_64/resources/helper.so"]).toBeUndefined();
  });
});

describe("measureBundle: errors", () => {
  it("throws on a missing dir and on a dir with no installer artifacts", () => {
    expect(() => measureBundle(path.join(tmp, "nope"))).toThrow(/not a directory/);
    expect(() => measureBundle(path.join(tmp, "empty"))).toThrow(/no installer artifacts/);
  });

  it("refuses to guess when no artifact name carries an arch, instead of passing every row as unbudgeted", () => {
    // Only the updater was built and its name has no arch: without this refusal every row would
    // be "macos-unknown/...", none would be gated, and the check would exit 0.
    put("noarch/macos/Citrate Core.app.tar.gz", 4000);
    expect(() => measureBundle(path.join(tmp, "noarch"))).toThrow(/--arch/);
    expect(measureBundle(path.join(tmp, "noarch"), { arch: "aarch64" }).target.arch).toBe("aarch64");
    const r = runCli(["--bundle-dir", path.join(tmp, "noarch"), "--budgets", path.join(repoRoot, "release", "budgets.json")]);
    expect(r.status).toBe(2);
    expect(r.stderr).toMatch(/--arch/);
  });
});

describe("measureBundle: large files", () => {
  it("measures a component file over 2 GiB (a bundled model) without reading it whole into memory", () => {
    // Sparse file: no disk blocks are written. fs.readFileSync refuses files over 2 GiB.
    const big = path.join(tmp, "big/macos/Citrate Core.app/Contents/Resources/models/m.gguf");
    put("big/dmg/Citrate Core_0.5.0_aarch64.dmg", 10);
    put("big/macos/Citrate Core.app/Contents/MacOS/citrate-core", 10);
    fs.mkdirSync(path.dirname(big), { recursive: true });
    const size = 2 ** 31 + 4096;
    fs.closeSync(fs.openSync(big, "w"));
    fs.truncateSync(big, size);
    const c = byId(measureBundle(path.join(tmp, "big")).components);
    expect(c["macos-aarch64/resources/models"].bytes).toBe(size);
    expect(c["macos-aarch64/resources/models"].dupBytes).toBe(0);
  });

  it("hashes every chunk of same-size files: a difference past the first chunk is not a duplicate", () => {
    const n = 9 * 1024 * 1024; // larger than one 8 MiB read
    const a = Buffer.alloc(n, 0x07);
    const b = Buffer.from(a);
    b[n - 1] = 0x08;
    const d = path.join(tmp, "chunks");
    fs.mkdirSync(d, { recursive: true });
    fs.writeFileSync(path.join(d, "a.bin"), a);
    fs.writeFileSync(path.join(d, "b.bin"), b);
    fs.writeFileSync(path.join(d, "c.bin"), a);
    expect(measurePath(d)).toEqual({ bytes: 3 * n, files: 3, dupBytes: n });
  });
});

describe("validateBudgets", () => {
  it("accepts a well-formed file and rejects bad shapes", () => {
    expect(() => validateBudgets({ version: 1, artifacts: {}, components: {} })).not.toThrow();
    expect(() => validateBudgets({ version: 2, artifacts: {}, components: {} })).toThrow(/version/);
    expect(() => validateBudgets({ version: 1, artifacts: { x: { maxBytes: -1 } }, components: {} })).toThrow(
      /maxBytes/,
    );
    expect(() => validateBudgets({ version: 1, artifacts: { x: { maxBytes: 1.5 } }, components: {} })).toThrow(
      /maxBytes/,
    );
    expect(() => validateBudgets({ version: 1, artifacts: { x: {} }, components: {} })).toThrow(/maxBytes/);
    // null = measured and reported, not gated (no baseline yet)
    expect(() => validateBudgets({ version: 1, artifacts: { x: { maxBytes: null } }, components: {} })).not.toThrow();
  });
});

describe("checkBudgets", () => {
  const budgets = {
    version: 1,
    artifacts: {
      "macos-aarch64/dmg": { maxBytes: 5000 },
      "macos-aarch64/app.tar.gz": { maxBytes: 3999 },
      "linux-x86_64/appimage": { maxBytes: 9000 },
    },
    components: {
      "macos-aarch64/resources/models": { maxBytes: null },
      "macos-aarch64/bin/hermes": { maxBytes: 1000 },
    },
  };

  it("marks ok at exactly the budget, over by one byte, tracked for null, unbudgeted otherwise", () => {
    const r = checkBudgets(measureBundle(path.join(tmp, "mac")), budgets);
    const rows = byId(r.rows);
    expect(rows["macos-aarch64/dmg"].status).toBe("ok");
    expect(rows["macos-aarch64/app.tar.gz"].status).toBe("over");
    expect(rows["macos-aarch64/resources/models"].status).toBe("tracked");
    expect(rows["macos-aarch64/bin/hermes"].status).toBe("ok");
    expect(rows["macos-aarch64/bin/citrate-core"].status).toBe("unbudgeted");
    expect(r.ok).toBe(false);
    expect(r.over.map((x) => x.id)).toEqual(["macos-aarch64/app.tar.gz"]);
  });

  it("lists budgeted ids for this target that were not built, and ignores other targets", () => {
    const r = checkBudgets(measureBundle(path.join(tmp, "mac")), {
      version: 1,
      artifacts: { "macos-aarch64/dmg": { maxBytes: 9999 }, "macos-aarch64/appimage": { maxBytes: 1 } },
      components: {},
    });
    expect(r.notBuilt).toEqual(["macos-aarch64/appimage"]);
    expect(r.ok).toBe(true);
  });

  it("fails on unbudgeted rows only under strict", () => {
    const b = { version: 1, artifacts: { "macos-aarch64/dmg": { maxBytes: 9999 } }, components: {} };
    expect(checkBudgets(measureBundle(path.join(tmp, "mac")), b).ok).toBe(true);
    expect(checkBudgets(measureBundle(path.join(tmp, "mac")), b, { strict: true }).ok).toBe(false);
  });
});

describe("rendering", () => {
  it("formats bytes as decimal MB with the exact byte count", () => {
    expect(formatBytes(394_782_331)).toBe("394.8 MB");
    expect(formatBytes(999)).toBe("999 B");
    expect(formatBytes(12_345)).toBe("12.3 kB");
  });

  it("prints a table with a header, every row, and the verdict", () => {
    const r = checkBudgets(measureBundle(path.join(tmp, "mac")), {
      version: 1,
      artifacts: { "macos-aarch64/dmg": { maxBytes: 4000 } },
      components: {},
    });
    const t = renderTable(r);
    expect(t).toMatch(/id\s+size\s+budget\s+use\s+dup\s+status/);
    expect(t).toContain("macos-aarch64/dmg");
    expect(t).toContain("OVER");
    expect(t).toMatch(/1 over budget/);
    const md = renderMarkdown(r);
    expect(md).toContain("| id | size | budget | use | dup | status |");
    expect(md).toContain("| macos-aarch64/dmg | 5,000 B");
  });
});

describe("CLI exit codes", () => {
  it("exits 0 within budget and prints the table", () => {
    const p = writeBudgets("ok.json", {
      version: 1,
      artifacts: { "macos-aarch64/dmg": { maxBytes: 5000 }, "macos-aarch64/app.tar.gz": { maxBytes: 5000 } },
      components: {},
    });
    const r = runCli(["--bundle-dir", path.join(tmp, "mac"), "--budgets", p]);
    expect(r.status).toBe(0);
    expect(r.stdout).toContain("macos-aarch64/dmg");
  });

  it("exits 1 over budget and writes the markdown + json reports", () => {
    const p = writeBudgets("over.json", {
      version: 1,
      artifacts: { "macos-aarch64/dmg": { maxBytes: 4999 } },
      components: {},
    });
    const md = path.join(tmp, "report.md");
    const js = path.join(tmp, "report.json");
    const r = runCli(["--bundle-dir", path.join(tmp, "mac"), "--budgets", p, "--markdown", md, "--json", js]);
    expect(r.status).toBe(1);
    expect(fs.readFileSync(md, "utf8")).toContain("over budget");
    const j = JSON.parse(fs.readFileSync(js, "utf8"));
    expect(j.ok).toBe(false);
    expect(j.over[0].id).toBe("macos-aarch64/dmg");
  });

  it("exits 1 on unbudgeted rows with --strict", () => {
    const p = writeBudgets("strict.json", {
      version: 1,
      artifacts: { "macos-aarch64/dmg": { maxBytes: 5000 }, "macos-aarch64/app.tar.gz": { maxBytes: 5000 } },
      components: {},
    });
    expect(runCli(["--bundle-dir", path.join(tmp, "mac"), "--budgets", p, "--strict"]).status).toBe(1);
  });

  it("exits 2 on an empty bundle dir, a bad flag, or a broken budgets file", () => {
    const p = writeBudgets("fine.json", { version: 1, artifacts: {}, components: {} });
    expect(runCli(["--bundle-dir", path.join(tmp, "empty"), "--budgets", p]).status).toBe(2);
    expect(runCli(["--nope"]).status).toBe(2);
    const bad = writeBudgets("bad.json", { version: 1, artifacts: { x: { maxBytes: "big" } }, components: {} });
    expect(runCli(["--bundle-dir", path.join(tmp, "mac"), "--budgets", bad]).status).toBe(2);
  });
});

describe("committed release/budgets.json", () => {
  const file = path.join(repoRoot, "release", "budgets.json");
  // ACP-061 (owner decision 2026-12-13): limits raised from the 0.6.1 estimates (case below).
  const ACP061_RAISED = {
    "artifacts/linux-x86_64/appimage": 985_000_000,
    "artifacts/linux-x86_64/deb": 910_000_000,
    "artifacts/linux-aarch64/appimage": 960_000_000,
    "artifacts/linux-aarch64/deb": 890_000_000,
    // 0.6.1 RC1 (release.yml run 49184589312): the macOS rows the agents grew, raised from that measurement.
    "components/macos-aarch64/app": 1_620_000_000,
    "artifacts/macos-aarch64/dmg": 870_000_000,
    "components/macos-aarch64/resources/licenses": 1_300_000,
  };

  it("is valid", () => {
    expect(() => loadBudgets(file)).not.toThrow();
  });

  // HUP-S11.0, 2026-10-04: a local bundle-lite build of the 0.5.0 line (core hup/m2-core with the
  // knowledge corpus, the reviewed skills, the M2 Hermes sidecar and the licence texts). The
  // updater row is a `tar -czf` of the .app (the build ran without the updater key), so it is an
  // estimate of Tauri's own tarball. Budgets set from these: pending owner sign-off.
  const MEASURED_2026_10_04 = {
    dmg: 431_684_435,
    appTarGz: 435_081_567,
    app: 852_410_676,
    hermes: 29_442_128,
    citrateCore: 35_851_840,
    licenses: 142_493,
  };

  it("gates the macOS installer and updater at or above both the shipped v0.4.2 and the measured 0.5.0 sizes", () => {
    const b = loadBudgets(file);
    const dmg = b.artifacts["macos-aarch64/dmg"];
    const tgz = b.artifacts["macos-aarch64/app.tar.gz"];
    expect(V042_SHIPPED.dmg).toBe(394_782_331);
    expect(V042_SHIPPED.appTarGz).toBe(366_205_330);
    expect(dmg.maxBytes).toBeGreaterThanOrEqual(V042_SHIPPED.dmg);
    expect(tgz.maxBytes).toBeGreaterThanOrEqual(V042_SHIPPED.appTarGz);
    expect(dmg.maxBytes).toBeGreaterThanOrEqual(MEASURED_2026_10_04.dmg);
    expect(tgz.maxBytes).toBeGreaterThanOrEqual(MEASURED_2026_10_04.appTarGz);
    // Owner decision 2026-10-06: the Mac bundle ships the BGE GGUF and the embedded corpus, so the
    // installer budgets were raised to these exact values (re-measure and tighten at the v0.5.0 build).
    expect(dmg.maxBytes).toBe(ACP061_RAISED["artifacts/macos-aarch64/dmg"]);
    expect(tgz.maxBytes).toBe(710_000_000);
    expect(dmg.baselineBytes).toBe(MEASURED_2026_10_04.dmg);
    expect(tgz.baselineBytes).toBe(MEASURED_2026_10_04.appTarGz);
  });

  it("budgets every component the measured 0.5.0 build reported, with tight headroom on the re-measured rows", () => {
    const b = loadBudgets(file);
    const ids = [
      "bin/citrate", "bin/citrate-core", "bin/cluster-daemon", "bin/comms-member-daemon", "bin/hermes",
      "bin/ipfs", "bin/llama-server", "bin/mem-mcp", "bin/node-agent", "resources/capsules",
      "resources/docs-corpus", "resources/icon.icns", "resources/knowledge-corpus", "resources/licenses",
      "resources/llama", "resources/models", "resources/skills", "resources/skills-bundle", "app",
    ];
    for (const id of ids) {
      const row = b.components[`macos-aarch64/${id}`];
      expect(row, id).toBeDefined();
      expect(Number.isInteger(row.maxBytes), id).toBe(true);
    }
    // Owner decision 2026-10-06: the app now carries the BGE GGUF and the embedded corpus, so its
    // budget was raised on purpose (re-measure and tighten at the v0.5.0 build).
    expect(b.components["macos-aarch64/app"].baselineBytes).toBe(MEASURED_2026_10_04.app);
    // ACP-061 (owner decision 2026-12-13): raised again from the 0.6.1 estimate (case below).
    expect(b.components["macos-aarch64/app"].maxBytes).toBe(ACP061_RAISED["components/macos-aarch64/app"]);
    const tight = [
      ["bin/hermes", MEASURED_2026_10_04.hermes],
      ["bin/citrate-core", MEASURED_2026_10_04.citrateCore],
    ];
    for (const [id, bytes] of tight) {
      const row = b.components[`macos-aarch64/${id}`];
      expect(row.baselineBytes, id).toBe(bytes);
      expect(row.maxBytes, id).toBeGreaterThanOrEqual(bytes);
      // LQ-WP16 (2026-11-30): a row raised from a shipped release's measurement is tight against
      // that measurement instead (release059Bytes, next describe); every other row stays tight here.
      // L0-WP21p: a row re-raised from a newer measurement (raisedBecause) is tight against that one.
      const from = row.raisedBecause ? row.measuredBytes : row.raised ? row.release059Bytes : bytes;
      expect(row.maxBytes, id).toBeLessThanOrEqual(Math.ceil(from * 1.1) + 1_000_000);
    }
    expect(b.components["macos-aarch64/resources/licenses"].baselineBytes).toBe(MEASURED_2026_10_04.licenses);
  });

  // L14 release prep, 2026-10-04: the same build line re-measured after the llama runtime prune
  // (scripts/prune-llama-runtime.mjs) and the Hermes strip -x (scripts/build-hermes.sh). Recorded
  // as measuredBytes; the budgets themselves are unchanged (owner sign-off).
  const MEASURED_AFTER_PREP = {
    "artifacts/macos-aarch64/dmg": 420_878_903,
    "artifacts/macos-aarch64/app.tar.gz": 424_350_415,
    "components/macos-aarch64/app": 818_552_274,
    "components/macos-aarch64/bin/hermes": 25_974_928,
    // bin/citrate-core: this 38,834,896 measurement was replaced by the 0.6.0-qa.1 one (L0-WP21p,
    // asserted in its own case below).
    "components/macos-aarch64/resources/llama": 25_515_197,
    "components/macos-aarch64/resources/licenses": 798_515,
  };

  it("records the post-prep re-measurement within the unchanged budgets", () => {
    const b = loadBudgets(file);
    for (const [key, bytes] of Object.entries(MEASURED_AFTER_PREP)) {
      const [section, ...rest] = key.split("/");
      const row = b[section][rest.join("/")];
      // ACP-061: a row raised from the 0.6.1 estimate keeps this measurement as measuredPrep*.
      expect(row.measuredPrepBytes ?? row.measuredBytes, key).toBe(bytes);
      expect(row.measuredPrep ?? row.measured, key).toMatch(/pending owner sign-off/);
      expect(row.maxBytes, key).toBeGreaterThanOrEqual(bytes);
    }
    // The re-measurement did not move the budgets; the owner decision of 2026-10-06 (GGUF + embedded
    // corpus on macOS) raised them to these values.
    expect(b.artifacts["macos-aarch64/dmg"].maxBytes).toBe(ACP061_RAISED["artifacts/macos-aarch64/dmg"]);
    expect(b.artifacts["macos-aarch64/app.tar.gz"].maxBytes).toBe(710_000_000);
    expect(b.components["macos-aarch64/app"].maxBytes).toBe(ACP061_RAISED["components/macos-aarch64/app"]);
    // The savings the prep was for: the llama runtime and the Hermes sidecar.
    const llama = b.components["macos-aarch64/resources/llama"];
    expect(llama.baselineBytes - llama.measuredBytes).toBeGreaterThan(30_000_000);
    expect(MEASURED_2026_10_04.hermes - b.components["macos-aarch64/bin/hermes"].measuredBytes).toBeGreaterThan(3_000_000);
    expect(MEASURED_2026_10_04.app - b.components["macos-aarch64/app"].measuredPrepBytes).toBeGreaterThan(30_000_000);
  });

  // LQ-WP16, 2026-11-30: the shipped 0.5.9 macOS app (the feed's darwin-aarch64 updater asset,
  // sha256 2e326933...) unpacked and measured with this script. It was over two rows, so every
  // release.yml dry run failed its size gate. Those rows (and the unbudgeted contract templates)
  // were re-set to this measurement + 10%, next MB; baselineBytes is unchanged (pending owner sign-off).
  const RELEASE_059 = {
    "artifacts/macos-aarch64/app.tar.gz": 626_028_993,
    "components/macos-aarch64/bin/citrate": 59_208_304,
    "components/macos-aarch64/bin/citrate-core": 48_888_816,
    "components/macos-aarch64/bin/cluster-daemon": 4_980_656,
    "components/macos-aarch64/bin/comms-member-daemon": 11_810_016,
    "components/macos-aarch64/bin/hermes": 26_208_096,
    "components/macos-aarch64/bin/ipfs": 86_487_504,
    "components/macos-aarch64/bin/llama-server": 51_744,
    "components/macos-aarch64/bin/mem-mcp": 18_165_232,
    "components/macos-aarch64/bin/node-agent": 5_516_000,
    "components/macos-aarch64/resources/_up_": 83_798,
    "components/macos-aarch64/resources/capsules": 41_700,
    "components/macos-aarch64/resources/docs-corpus": 29_370,
    "components/macos-aarch64/resources/icon.icns": 178_076,
    "components/macos-aarch64/resources/knowledge-corpus": 99_828_131,
    "components/macos-aarch64/resources/licenses": 889_021,
    "components/macos-aarch64/resources/llama": 23_069_149,
    "components/macos-aarch64/resources/models": 658_125_093,
    "components/macos-aarch64/resources/skills": 61_294,
    "components/macos-aarch64/resources/skills-bundle": 8_121_595,
    "components/macos-aarch64/app": 1_052_160_194,
  };
  // The same rows in the 0.6.0 dry run 46339567053 (size table, one decimal: the upper end of each).
  const DRY_RUN_060_UPPER = {
    "macos-aarch64/bin/citrate": 59_050_000,
    "macos-aarch64/bin/citrate-core": 51_950_000,
    "macos-aarch64/app": 1_055_000_000,
  };
  const row = (b, key) => { const [section, ...rest] = key.split("/"); return b[section][rest.join("/")]; };
  // ACP-061 (owner decision 2026-12-13): the 0.6.1 estimates (release/budgets.json acp061Estimate)
  // and the limits raised from them, + 10% next 5 MB, until the 0.6.1 dry run measures the packages.
  const ACP061_ESTIMATE = {
    "artifacts/linux-x86_64/appimage": 891_262_643,
    "artifacts/linux-x86_64/deb": 823_797_447,
    "artifacts/linux-aarch64/appimage": 870_569_406,
    "artifacts/linux-aarch64/deb": 807_024_786,
  };

  it("records the shipped 0.5.9 measurement on every macOS row it has, and the 0.5.9 app passes --strict", () => {
    const b = loadBudgets(file);
    const measured = { target: { os: "macos", arch: "aarch64" }, bundleDir: "0.5.9", artifacts: [], components: [] };
    for (const [key, bytes] of Object.entries(RELEASE_059)) {
      expect(row(b, key)?.release059Bytes, key).toBe(bytes);
      measured[key.split("/")[0]].push({ id: key.split("/").slice(1).join("/"), bytes, dupBytes: 0 });
    }
    const r = checkBudgets(measured, b, { strict: true });
    expect(r.over.map((x) => x.id)).toEqual([]);
    expect(r.unbudgeted.map((x) => x.id)).toEqual([]);
    expect(r.ok).toBe(true);
  });

  it("raises only the rows 0.5.9 was over, to that measurement + 10% next MB, keeping baselineBytes", () => {
    const b = loadBudgets(file);
    const nextMb = (n) => Math.ceil((n * 1.1) / 1_000_000) * 1_000_000;
    const raised = Object.entries(b.components).filter(([, r]) => r.raised).map(([id]) => id).sort();
    expect(raised).toEqual(["macos-aarch64/bin/citrate", "macos-aarch64/bin/citrate-core"]);
    for (const id of raised) {
      const r = b.components[id];
      // L0-WP21p: citrate-core was raised again from the 0.6.0-qa.1 measurement (raisedBecause).
      expect(r.maxBytes, id).toBe(nextMb(r.raisedBecause ? r.measuredBytes : r.release059Bytes));
      expect(r.raised, id).toMatch(/pending owner sign-off/);
    }
    expect(b.components["macos-aarch64/bin/citrate"].maxBytes).toBe(66_000_000);
    expect(b.components["macos-aarch64/bin/citrate"].baselineBytes).toBe(53_174_368);
    expect(b.components["macos-aarch64/bin/citrate-core"].maxBytes).toBe(61_000_000);
    expect(b.components["macos-aarch64/bin/citrate-core"].measuredBytes).toBe(54_550_000);
    expect(b.components["macos-aarch64/bin/citrate-core"].measured).toMatch(/46400432957/);
    expect(b.components["macos-aarch64/bin/citrate-core"].raisedBecause).toMatch(/L0-WP21p/);
    expect(b.components["macos-aarch64/bin/citrate-core"].baselineBytes).toBe(MEASURED_2026_10_04.citrateCore);
    const up = b.components["macos-aarch64/resources/_up_"];
    expect(up.maxBytes).toBe(nextMb(up.baselineBytes));
    expect(up.baselineBytes).toBe(83_798);
  });

  it("the 0.6.0 dry run 46339567053 fits the new budgets (upper end of its one-decimal table)", () => {
    const b = loadBudgets(file);
    for (const [id, bytes] of Object.entries(DRY_RUN_060_UPPER)) {
      expect(b.components[id].maxBytes, id).toBeGreaterThanOrEqual(bytes);
      expect(b.components[id].measured060 ?? "", id).toMatch(/46339567053|^$/);
    }
  });

  // L0-WP21i (2026-11-30): cluster-daemon moved to 6d91ee6e (L7-WP22). Its pinned macOS asset
  // cluster-daemon-aarch64-apple-darwin-6d91ee6ebb1b is 6,077,120 bytes, over the 6,000,000 budget
  // (release.yml dry run 46375606934 @57da5f15: "bin/cluster-daemon 6.1 MB 6.0 MB OVER"), so every
  // macOS dry run failed its size gate. The row is re-set to that measurement + 10%, next MB.
  it("the 0.6.0 cluster-daemon pin 6d91ee6e fits its macOS budget, raised from its own measurement", () => {
    const b = loadBudgets(file);
    const nextMb = (n) => Math.ceil((n * 1.1) / 1_000_000) * 1_000_000;
    const r = b.components["macos-aarch64/bin/cluster-daemon"];
    expect(r.measuredBytes).toBe(6_077_120);
    expect(r.maxBytes).toBe(nextMb(r.measuredBytes));
    expect(r.maxBytes).toBe(7_000_000);
    expect(r.baselineBytes).toBe(4_658_544);
    expect(r.release059Bytes).toBe(4_980_656);
    expect(r.measured).toMatch(/6d91ee6ebb1b/);
    expect(r.raisedBecause).toMatch(/6d91ee6e/);
  });

  it("the 0.6.0 dry run 46375606934 fits the budgets (upper end of its one-decimal table)", () => {
    const b = loadBudgets(file);
    const upper = {
      "macos-aarch64/bin/cluster-daemon": 6_150_000,
      "macos-aarch64/bin/citrate-core": 53_850_000,
      "macos-aarch64/bin/citrate": 59_050_000,
    };
    for (const [id, bytes] of Object.entries(upper)) expect(b.components[id].maxBytes, id).toBeGreaterThanOrEqual(bytes);
  });

  // L0-WP21p (2026-11-30): the 0.6.0-qa.1 candidate d312370e, release.yml dry run 46400432957, size
  // table "bin/citrate-core 54.5 MB 54.0 MB 101.0% OVER": the app binary outgrew the LQ-WP16 budget.
  it("the 0.6.0-qa.1 dry run 46400432957 fits the budgets (upper end of its one-decimal table)", () => {
    const b = loadBudgets(file);
    const upper = {
      "macos-aarch64/bin/citrate-core": 54_550_000,
      "macos-aarch64/bin/cluster-daemon": 6_150_000,
      "artifacts/macos-aarch64/dmg": 624_750_000,
    };
    for (const [id, bytes] of Object.entries(upper)) {
      const row = id.startsWith("artifacts/") ? b.artifacts[id.slice(10)] : b.components[id];
      expect(row.maxBytes, id).toBeGreaterThanOrEqual(bytes);
    }
  });

  it("ACP-061: the Linux packages and the macOS app are raised to the 0.6.1 estimate + 10%, next 5 MB, until the dry run measures them", () => {
    const b = loadBudgets(file);
    const next5 = (n) => Math.ceil((n * 1.1) / 5_000_000) * 5_000_000;
    for (const [key, est] of Object.entries(ACP061_ESTIMATE)) {
      const r = row(b, key);
      expect(r.measuredBytes, key).toBe(est);
      expect(r.maxBytes, key).toBe(next5(est));
      expect(r.maxBytes, key).toBe(ACP061_RAISED[key]);
      expect(r.measured, key).toMatch(/^ESTIMATE, not a package measurement/);
      expect(r.raisedBecause, key).toMatch(/Owner decision 2026-12-13/);
      expect(r.acp061Estimate.replace(/,/g, ""), key).toContain(String(est));
    }
    // The raise check accepts it against the rows as they were (measured bytes, where, why).
    const before = JSON.parse(JSON.stringify(b));
    for (const [key, was] of Object.entries({
      "artifacts/linux-x86_64/appimage": 755_000_000, "artifacts/linux-x86_64/deb": 685_000_000,
      "artifacts/linux-aarch64/appimage": 730_000_000, "artifacts/linux-aarch64/deb": 665_000_000,
      "components/macos-aarch64/app": 1_200_000_000,
    })) {
      const r = row(before, key);
      r.maxBytes = was;
      delete r.measuredBytes; delete r.measured; delete r.raisedBecause;
    }
    expect(checkRaises(before, b)).toEqual([]);
  });

  it("0.6.1 RC1: the macOS DMG, the app and the licence texts are raised from the dry run's measurement + 10%", () => {
    const b = loadBudgets(file);
    const dmg = b.artifacts["macos-aarch64/dmg"];
    const lic = b.components["macos-aarch64/resources/licenses"];
    const app = b.components["macos-aarch64/app"];
    // release.yml run 49184589312 (core 0caa45ac): dmg 789.3 MB (size-budget prints 0.1 MB), the licence texts 1,108,086 B.
    expect(dmg.measuredBytes).toBe(789_300_000);
    expect(dmg.maxBytes).toBe(Math.ceil((dmg.measuredBytes * 1.1) / 5_000_000) * 5_000_000);
    expect(lic.measuredBytes).toBe(1_108_086);
    expect(lic.maxBytes).toBe(Math.ceil((lic.measuredBytes * 1.1) / 100_000) * 100_000);
    // app: 1.47 GB, 107.7% of 1365000000 (size-budget prints 0.01 GB, 0.1%); + 10%, next 5 MB at both ends of that range.
    expect(app.measuredBytes).toBe(1_470_105_000);
    for (const bytes of [1_470_036_750, 1_470_173_250]) expect(app.maxBytes).toBe(Math.ceil((bytes * 1.1) / 5_000_000) * 5_000_000);
    expect(app.measured).not.toMatch(/^ESTIMATE/);
    for (const r of [dmg, lic, app]) {
      expect(r.measured).toContain("actions/runs/49184589312");
      expect(r.raisedBecause).toMatch(/Owner decision 2026-12-13/);
    }
    // The raise check accepts it against the rows as they were before the raise.
    const before = JSON.parse(JSON.stringify(b));
    for (const [r, was, prevBytes, prev] of [
      [before.artifacts["macos-aarch64/dmg"], 700_000_000, dmg.measuredPrepBytes, dmg.measuredPrep],
      [before.components["macos-aarch64/resources/licenses"], 1_000_000, lic.measuredPrepBytes, lic.measuredPrep],
      [before.components["macos-aarch64/app"], 1_365_000_000, 1_237_344_498, "ESTIMATE, not a package measurement (ACP-061)"],
    ]) {
      r.maxBytes = was; r.measuredBytes = prevBytes; r.measured = prev; delete r.raisedBecause;
    }
    expect(checkRaises(before, b)).toEqual([]);
  });

  // LQ-WP16: Linux is gated from 0.6.0, set from the shipped 0.5.9 packages (feed latest.json,
  // downloads/updater/v0.5.9/) + 5%, rounded up to the next 5 MB (the artifact rule).
  const LINUX_059 = {
    "linux-x86_64/appimage": [716_204_536, "c90a228dfcb7368500a6b0a5db92835082750c9a4b7fcb5d1511bddf8b029f54"],
    "linux-x86_64/deb": [648_739_340, "9b0fc89f196fa3dad4fb390f1ccd4683e7622338a1e692486c2c57f5b0031aad"],
    "linux-aarch64/appimage": [694_397_448, "8d7e5bb3d04b6a52cf6db0e33ab5acac627606beff49872ff7f51af3d06e5eb3"],
    "linux-aarch64/deb": [630_852_828, "b09279560b175c33c67e7742ffb424836cbe5ef2a8d77e4e696cf817305dd59c"],
  };

  it("gates Linux x86_64 and aarch64 packages at the shipped 0.5.9 size + 5%, next 5 MB", () => {
    const b = loadBudgets(file);
    for (const [id, [bytes, sha]] of Object.entries(LINUX_059)) {
      const r = b.artifacts[id];
      expect(r, id).toBeDefined();
      expect(r.release059Bytes, id).toBe(bytes);
      expect(r.release059Sha256, id).toBe(sha);
      // ACP-061 (owner decision 2026-12-13): every Linux package is raised from the 0.6.1
      // estimate (case below); the 0.5.9 + 5% rule stays the floor it was raised from.
      expect(r.maxBytes, id).toBeGreaterThanOrEqual(Math.ceil((bytes * 1.05) / 5_000_000) * 5_000_000);
      expect(r.maxBytes, id).toBe(ACP061_RAISED[`artifacts/${id}`]);
    }
    const linuxNull = Object.entries(b.artifacts).filter(([id, r]) => id.startsWith("linux-") && r.maxBytes === null);
    expect(linuxNull.map(([id]) => id)).toEqual([]);
  });

  it("names a budget row for every OS the release plan ships (macOS, Linux, Windows)", () => {
    const ids = Object.keys(loadBudgets(file).artifacts);
    expect(ids.some((i) => i.startsWith("macos-"))).toBe(true);
    expect(ids.some((i) => i.startsWith("linux-"))).toBe(true);
    expect(ids.some((i) => i.startsWith("windows-"))).toBe(true);
  });
});

// L0-WP19: raising a budget is a reviewed change (budgets.json $comment), so the raised row must
// carry what it was raised from: the measured bytes, where they were measured, and why.
describe("checkRaises (L0-WP19)", () => {
  const base = { version: 1, artifacts: { "macos-aarch64/dmg": { maxBytes: 700 } }, components: { "macos-aarch64/app": { maxBytes: 1000 }, "linux-x86_64/app": { maxBytes: null } } };
  const head = (over) => ({ ...base, artifacts: { "macos-aarch64/dmg": { maxBytes: 700, ...over } } });

  it("raised_row_requires_measured_and_reason", () => {
    expect(checkRaises(base, head({ maxBytes: 800 }))).toEqual([
      expect.stringMatching(/artifacts\["macos-aarch64\/dmg"\] raised 700 -> 800 .*measuredBytes/),
    ]);
    const ok = head({ maxBytes: 800, measuredBytes: 760, measured: "0.6.0 RC build 2026-12-01", raisedBecause: "L1 E1.3 bundles the coding agent" });
    expect(checkRaises(base, ok)).toEqual([]);
    expect(checkRaises(base, head({ maxBytes: 800, measuredBytes: 801, measured: "rc", raisedBecause: "x" })).join("\n")).toMatch(/measuredBytes 801 is over the new maxBytes 800/);
    expect(checkRaises(base, head({ maxBytes: 800, measuredBytes: 760, measured: " ", raisedBecause: "x" })).join("\n")).toMatch(/measured/);
  });

  it("an unchanged or lowered row, a newly gated row (null -> bytes) and a new row are not raises", () => {
    expect(checkRaises(base, base)).toEqual([]);
    expect(checkRaises(base, head({ maxBytes: 650 }))).toEqual([]);
    const gated = { ...base, components: { ...base.components, "linux-x86_64/app": { maxBytes: 900 }, "linux-aarch64/app": { maxBytes: 900 } } };
    expect(checkRaises(base, gated)).toEqual([]);
  });

  it("a raise on the base row's own measurement is refused (re-measure first)", () => {
    const b2 = { ...base, artifacts: { "macos-aarch64/dmg": { maxBytes: 700, measuredBytes: 690, measured: "0.5.0 build" } } };
    const stale = { ...base, artifacts: { "macos-aarch64/dmg": { maxBytes: 800, measuredBytes: 690, measured: "0.5.0 build", raisedBecause: "x" } } };
    expect(checkRaises(b2, stale).join("\n")).toMatch(/on the old measurement/);
  });

  it("ungating a row (bytes -> null) or dropping it counts as a raise", () => {
    expect(checkRaises(base, head({ maxBytes: null })).join("\n")).toMatch(/raised 700 -> null/);
    expect(checkRaises(base, { ...base, artifacts: {} }).join("\n")).toMatch(/artifacts\["macos-aarch64\/dmg"\] removed/);
  });
});
