// @vitest-environment node
//
// release/components.json consistency check (scripts/component-pins.mjs check), the CI tripwire
// that keeps the component pins, the build scripts, the bundle overlays, the runtime-deps pins,
// release.yml and the app's model pin in step. Each case copies the files the check reads into a
// scratch tree, breaks one thing, and expects the check to name it.
import { afterEach, describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";
import {
  check,
  pendingPins,
  pinnedDigest,
  parsePins,
  requirementByteErrors,
  requirementRevErrors,
  revContains,
  nodeConsensusPaths,
  nodeTargetRevErrors,
  revFor,
  stagedDigestErrors,
  stagedRequirementErrors,
  syncRelease,
  VERSION_AUTHORITY,
  versionAuthorityErrors,
} from "./component-pins.mjs";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const FILES = [
  "release/components.json",
  "release/licences.json",
  "release/network-cut.json",
  "src-tauri/runtime-deps.sha256",
  "Cargo.toml",
  "src-tauri/Cargo.toml",
  "kit/Cargo.toml",
  "templates/renderer/Cargo.toml",
  "components/Cargo.toml",
  "src-tauri/src/model.rs",
  ".github/workflows/release.yml",
  ".github/workflows/release-windows.yml",
  "docs/RELEASE.md",
  "package.json",
  "package-lock.json",
  "Cargo.lock",
];

const tmpDirs = [];
afterEach(() => {
  for (const d of tmpDirs.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

function fixture() {
  // <tmp>/core, so the check's sibling checkouts (<root>/../<checkout>) are only what a test puts there.
  const parent = fs.mkdtempSync(path.join(os.tmpdir(), "component-pins-"));
  tmpDirs.push(parent);
  const root = path.join(parent, "core");
  fs.mkdirSync(root);
  const copy = (rel) => {
    fs.mkdirSync(path.dirname(path.join(root, rel)), { recursive: true });
    fs.copyFileSync(path.join(repo, rel), path.join(root, rel));
  };
  FILES.forEach(copy);
  for (const n of fs.readdirSync(path.join(repo, "src-tauri")).filter((x) => /^tauri.*\.conf\.json$/.test(x))) copy(`src-tauri/${n}`);
  for (const n of fs.readdirSync(path.join(repo, "scripts")).filter((x) => /^build-.*\.sh$/.test(x))) copy(`scripts/${n}`);
  // The committed source-fingerprint records (a per-target node rev needs its own).
  for (const d of fs.readdirSync(path.join(repo, "release/evidence/chain"))) {
    if (fs.existsSync(path.join(repo, "release/evidence/chain", d, "source-fingerprint.json"))) copy(`release/evidence/chain/${d}/source-fingerprint.json`);
  }
  return root;
}
const read = (root, rel) => fs.readFileSync(path.join(root, rel), "utf8");
const write = (root, rel, text) => fs.writeFileSync(path.join(root, rel), text);
const edit = (root, rel, from, to) => {
  const t = read(root, rel);
  if (!t.includes(from)) throw new Error(`fixture: '${from}' not in ${rel}`);
  write(root, rel, t.split(from).join(to));
};
const manifest = (root) => JSON.parse(read(root, "release/components.json"));
const setManifest = (root, m) => write(root, "release/components.json", JSON.stringify(m, null, 2));
const comp = (m, id) => m.components.find((c) => c.id === id);
const errorsOf = (root) => check(root).join("\n");

describe("component-pins check", () => {
  it("passes on this repository", () => {
    expect(check(repo)).toEqual([]);
  });

  it("passes on an unmodified copy (the fixture is faithful)", () => {
    expect(check(fixture())).toEqual([]);
  });

  // The Linux packages bundle every cargo sidecar, and build-component.sh installs one only if
  // its bytes match a pin for that exact triple; a component with no Linux pin stops the Linux
  // release at the build step. An x86_64 pin is an inline sha256 recorded by the Linux builder;
  // an aarch64 pin is the line of its runtime-deps asset (release.yml's Linux aarch64 job stages
  // those bytes, as the macOS job does).
  it("pins every cargo sidecar for both Linux triples, except a target the owner marked not built", () => {
    const m = JSON.parse(read(repo, "release/components.json"));
    const pins = parsePins(read(repo, "src-tauri/runtime-deps.sha256"));
    // release/network-cut.json notBuilt (0.5.3, owner 2026-11-12: no Linux aarch64 node): such a
    // target is pending on citrate-node with that reason, never pinned.
    const notBuilt = JSON.parse(read(repo, "release/network-cut.json")).notBuilt || {};
    const node = m.components.find((x) => x.id === "citrate-node");
    for (const t of Object.keys(notBuilt)) expect(node.pending?.[t]).toMatch(/not built/);
    const missing = [];
    for (const c of m.components.filter((x) => x.build && x.build.kind === "cargo")) {
      for (const t of ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]) {
        if (c.id === "citrate-node" && notBuilt[t]) continue;
        // 0.5.4 (owner 2026-11-16, as 0.5.3): a sidecar whose rev moved this release and has no
        // builder for a Linux triple is pending with an owner "not built" reason, never pinned.
        if (/^not built for this release: owner /.test(c.pending?.[t] ?? "")) continue;
        let d = "";
        try {
          d = pinnedDigest(m, pins, c.id, t);
        } catch {
          d = "";
        }
        if (!/^[0-9a-f]{64}$/.test(d)) missing.push(`${c.id} ${t}`);
      }
    }
    expect(missing).toEqual([]);
  });

  it("refuses a bundle externalBin with no component", () => {
    const r = fixture();
    const m = manifest(r);
    m.components = m.components.filter((c) => c.id !== "cluster-daemon");
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/externalBin binaries\/cluster-daemon .* has no component/);
  });

  it("refuses a source rev that is not a full commit", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "comms-member-daemon").source.rev = "9cd12c4";
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'comms-member-daemon': source.rev must be a full 40-hex commit/);
  });

  it("refuses federation drift that is not explained", () => {
    const r = fixture();
    const m = manifest(r);
    // cluster-daemon matches its federation pin since L7-WP22; mark it drift to exercise the rule.
    comp(m, "cluster-daemon").federation.status = "drift";
    delete comp(m, "cluster-daemon").federation.note;
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'cluster-daemon': federation drift needs a note/);
  });

  it("refuses a 'match' that does not match", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "node-agent").federation.status = "match";
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'node-agent': federation.status is match but/);
  });

  it("refuses an artifact whose runtime-deps asset has no pin", () => {
    const r = fixture();
    edit(r, "src-tauri/runtime-deps.sha256", "  cluster-daemon-aarch64-apple-darwin-88056aae3ff5", "  cluster-daemon-aarch64-apple-darwin-renamed");
    expect(errorsOf(r)).toMatch(/runtime-deps asset cluster-daemon-aarch64-apple-darwin-88056aae3ff5 is pinned 0 times/);
  });

  it("refuses an asset pinned twice (ambiguous)", () => {
    const r = fixture();
    const line = read(r, "src-tauri/runtime-deps.sha256").split("\n").find((l) => l.endsWith("  mem-mcp-aarch64-apple-darwin-b1e3cf10f353-sha256-9a18b4a1da7019077b82ef9a5689d48a05566b57e443eb96fed9424f2c031688"));
    write(r, "src-tauri/runtime-deps.sha256", read(r, "src-tauri/runtime-deps.sha256") + line + "\n");
    expect(errorsOf(r)).toMatch(/mem-mcp-aarch64-apple-darwin-b1e3cf10f353-sha256-9a18b4a1da7019077b82ef9a5689d48a05566b57e443eb96fed9424f2c031688 is pinned 2 times/);
  });

  it("refuses an artifact with no evidence", () => {
    const r = fixture();
    const m = manifest(r);
    delete comp(m, "kubo").artifacts["aarch64-apple-darwin"].evidence;
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'kubo' aarch64-apple-darwin: evidence missing/);
  });

  it("refuses a download whose archive is not pinned", () => {
    const r = fixture();
    const m = manifest(r);
    delete comp(m, "kubo").artifacts["x86_64-unknown-linux-gnu"].archive_sha256;
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'kubo' x86_64-unknown-linux-gnu: archive_sha256 missing/);
  });

  it("refuses a component build script that runs cargo itself", () => {
    const r = fixture();
    write(r, "scripts/build-rogue.sh", "#!/usr/bin/env bash\ncd ../citrate-cluster && cargo build --release -p cluster-daemon\n");
    expect(errorsOf(r)).toMatch(/scripts\/build-rogue.sh does not delegate/);
    expect(errorsOf(r)).toMatch(/scripts\/build-rogue.sh runs cargo build itself/);
  });

  it("refuses a script that records the checkout HEAD as provenance", () => {
    const r = fixture();
    edit(r, "scripts/build-cluster-daemon.sh", "set -euo pipefail", 'set -euo pipefail\nREV="$(git -C x rev-parse --short HEAD)"');
    expect(errorsOf(r)).toMatch(/build-cluster-daemon.sh records a checkout HEAD/);
  });

  it("refuses a wrapper that builds a component the manifest does not give it", () => {
    const r = fixture();
    write(r, "scripts/build-mislabeled.sh", '#!/usr/bin/env bash\nexec "$(dirname "$0")/build-component.sh" cluster-daemon "$@"\n');
    expect(errorsOf(r)).toMatch(/build-mislabeled.sh builds 'cluster-daemon' but the manifest names scripts\/build-cluster-daemon.sh/);
  });

  it("refuses release.yml that does not stage a pinned sidecar", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "              cluster-daemon-aarch64-apple-darwin-88056aae3ff5\n", "");
    expect(errorsOf(r)).toMatch(/release.yml does not stage 'cluster-daemon'/);
  });

  it("refuses release.yml that stages an asset the manifest does not name", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "            knowledge-corpus.tar.gz\n", "            knowledge-corpus.tar.gz\n            gemma-4-E4B-it-Q4_0.gguf\n");
    expect(errorsOf(r)).toMatch(/release.yml stages runtime-deps asset gemma-4-E4B-it-Q4_0.gguf, which release\/components.json does not name/);
  });

  it("refuses release.yml that fetches Kubo without the pinned engine", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "scripts/build-component.sh kubo --target aarch64-apple-darwin", "cp /tmp/ipfs src-tauri/binaries/ipfs-aarch64-apple-darwin");
    expect(errorsOf(r)).toMatch(/release.yml does not stage 'kubo' for aarch64-apple-darwin from a pinned source/);
  });

  // The Linux aarch64 job (ubuntu-24.04-arm) stages like the macOS one: every sidecar from its
  // pinned runtime-deps asset, Kubo through the pinned engine, requirements verified.
  it("refuses release.yml that does not stage a pinned Linux aarch64 sidecar", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "              cluster-daemon-aarch64-unknown-linux-gnu-88056aae3ff5\n", "");
    expect(errorsOf(r)).toMatch(/release.yml does not stage 'cluster-daemon' for aarch64-unknown-linux-gnu \(cluster-daemon-aarch64-unknown-linux-gnu-88056aae3ff5\)/);
  });

  it("refuses release.yml that stages the Linux aarch64 llama-server outside its pin", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "              llama-server-aarch64-unknown-linux-gnu-b9438\n", "");
    expect(errorsOf(r)).toMatch(/release.yml does not stage 'llama.cpp' for aarch64-unknown-linux-gnu/);
  });

  it("refuses release.yml that fetches Kubo for Linux aarch64 without the pinned engine", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "scripts/build-component.sh kubo --target aarch64-unknown-linux-gnu", "cp /tmp/ipfs src-tauri/binaries/ipfs-aarch64-unknown-linux-gnu");
    expect(errorsOf(r)).toMatch(/release.yml does not stage 'kubo' for aarch64-unknown-linux-gnu from a pinned source/);
  });

  it("refuses release.yml that does not verify the Linux aarch64 sidecars' requirements", () => {
    const r = fixture();
    const wf = read(r, ".github/workflows/release.yml");
    expect(wf).toContain("verify-staged src-tauri/binaries aarch64-unknown-linux-gnu");
    write(r, ".github/workflows/release.yml", wf.split("\n").filter((l) => !l.includes("verify-staged src-tauri/binaries aarch64-unknown-linux-gnu")).join("\n"));
    expect(errorsOf(r)).toMatch(/release.yml does not run `component-pins.mjs verify-staged src-tauri\/binaries aarch64-unknown-linux-gnu`/);
  });

  it("does not demand a pending Linux aarch64 target of release.yml", () => {
    const r = fixture();
    const m = manifest(r);
    delete comp(m, "node-agent").artifacts["aarch64-unknown-linux-gnu"];
    comp(m, "node-agent").pending = { "aarch64-unknown-linux-gnu": "release.yml dry run on ubuntu-24.04-arm: build-component.sh --print-digest, then upload and pin" };
    setManifest(r, m);
    edit(r, ".github/workflows/release.yml", "              node-agent-aarch64-unknown-linux-gnu-0148b013616d-sha256-83f223de077cda66b70c14eee1a8921f32ec7d462c67dd720f2b5fa614b32552\n", "");
    edit(r, "src-tauri/runtime-deps.sha256", "  node-agent-aarch64-unknown-linux-gnu-0148b013616d-sha256-83f223de077cda66b70c14eee1a8921f32ec7d462c67dd720f2b5fa614b32552\n", "  node-agent-aarch64-unknown-linux-gnu-unused\n");
    expect(check(r)).toEqual([]);
  });

  // GitHub stopped starting macos-14 jobs ("The configuration 'macos-14-arm64-us-default' is not
  // supported"): a release job on a retired image never runs, and a tag push publishes nothing.
  it("refuses a release job on a runner image GitHub no longer starts", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "    runs-on: macos-15\n", "    runs-on: macos-14\n");
    expect(errorsOf(r)).toMatch(/release.yml runs a job on macos-14, a runner image GitHub no longer starts/);
  });

  // 053-UPDATER decision 2: from 0.5.3 the GitHub release carries only latest.json, the checksums
  // and the signatures; installers and update files never go to a (public, permanent) release.
  // release.yml builds into workflow artifacts and the release ceremony publishes.
  const UPLOADS = /release.yml step .* writes to a GitHub release.*053-UPDATER decision 2/;
  it("refuses a release job that uploads an installer to a GitHub release with gh", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "      - name: Knowledge corpus staged (pre-bundle check)\n", "      - name: Upload the DMG\n        if: ${{ env.DRY_RUN != 'true' }}\n        run: gh release upload \"$TAG\" out/Citrate-Core_0.5.3_aarch64.dmg\n\n      - name: Knowledge corpus staged (pre-bundle check)\n");
    expect(errorsOf(r)).toMatch(UPLOADS);
  });

  it("refuses tauri-action, which creates a release and uploads the bundle to it", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "      - name: Knowledge corpus staged (pre-bundle check)\n", "      - name: Build and publish\n        if: ${{ env.DRY_RUN != 'true' }}\n        uses: tauri-apps/tauri-action@84b9d35b5fc46c1e45415bdb6144030364f7ebc5 # v0\n        with:\n          tagName: v0.5.3\n\n      - name: Knowledge corpus staged (pre-bundle check)\n");
    expect(errorsOf(r)).toMatch(UPLOADS);
  });

  it("refuses a release job that can write the repository's releases", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "      contents: read\n", "      contents: write\n");
    expect(errorsOf(r)).toMatch(/release.yml grants contents: write/);
  });

  it("runs the release jobs on macos-15 and ubuntu-24.04-arm", () => {
    const wf = read(repo, ".github/workflows/release.yml");
    const labels = [...wf.matchAll(/^ {4}runs-on: (\S+)$/gm)].map((x) => x[1]);
    expect(labels.sort()).toEqual(["macos-15", "ubuntu-24.04-arm"]);
  });

  it("refuses a signing or publishing step that runs in a dry run", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "      - name: Build · sign · notarize (macOS arm64)\n        if: ${{ env.DRY_RUN != 'true' }}\n", "      - name: Build · sign · notarize (macOS arm64)\n");
    expect(errorsOf(r)).toMatch(/step 'Build · sign · notarize \(macOS arm64\)' signs or publishes but is not guarded/);
  });

  it("refuses a 1Password load of the release vault that runs in a dry run", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "        id: op\n        if: ${{ env.DRY_RUN != 'true' }}\n", "        id: op\n");
    expect(errorsOf(r)).toMatch(/step 'Load the signing credentials \(1Password, citrate-release\)' signs or publishes but is not guarded/);
  });

  it("refuses a dry-run step that reads a signing secret", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "      - name: Build the bundle unsigned (dry run)\n        if: ${{ env.DRY_RUN == 'true' }}\n", "      - name: Build the bundle unsigned (dry run)\n        if: ${{ env.DRY_RUN == 'true' }}\n        env:\n          K: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}\n");
    expect(errorsOf(r)).toMatch(/dry-run step 'Build the bundle unsigned \(dry run\)' reads secrets.TAURI_SIGNING_PRIVATE_KEY/);
  });

  it("refuses a DRY_RUN that a tag push could set", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", "DRY_RUN: ${{ github.event_name == 'workflow_dispatch' && inputs.dry_run == true }}", "DRY_RUN: ${{ inputs.dry_run }}");
    expect(errorsOf(r)).toMatch(/release.yml must set job env DRY_RUN/);
  });

  it("refuses a node pin that differs from build-sidecar.sh's floor or the app's chain crates", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "citrate-node").source.rev = "f9f6257b2dcde21149fe9c09236231ccfc32da68";
    setManifest(r, m);
    const e = errorsOf(r);
    // The current floor is read from build-sidecar.sh, so a node rev change is the pin lines only.
    const floor = /^MIN_CHAIN_REV="([0-9a-f]{40})"/m.exec(fs.readFileSync(path.join(r, "scripts", "build-sidecar.sh"), "utf8"))[1];
    const short = floor.slice(0, 8);
    expect(e).toMatch(new RegExp(`citrate-node rev f9f6257b\\S+ != build-sidecar.sh MIN_CHAIN_REV ${short}`));
    expect(e).toMatch(new RegExp(`src-tauri/Cargo.toml pins citrate-chain ${short}\\S+, the bundled node is f9f6257b`));
  });

  it("refuses a Gemma pin that differs from the app's own model pin", () => {
    const r = fixture();
    edit(r, "src-tauri/src/model.rs", "a555b900214b477d8880e7832e0b8925e139b0159640036b09fe472b6f2097f2", "0".repeat(64));
    expect(errorsOf(r)).toMatch(/'gemma-4-e4b': sha256 a555b900\S+ != src-tauri\/src\/model.rs MODEL_SHA256 0{64}/);
  });

  it("refuses a Gemma size that differs from the app's", () => {
    const r = fixture();
    edit(r, "src-tauri/src/model.rs", "4_590_807_392", "4_590_807_391");
    expect(errorsOf(r)).toMatch(/'gemma-4-e4b': size 4590807392 != src-tauri\/src\/model.rs MODEL_SIZE_BYTES/);
  });

  it("refuses a Gemma URL on a branch instead of a revision", () => {
    const r = fixture();
    const m = manifest(r);
    m.models.find((x) => x.id === "gemma-4-e4b").url = "https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF/resolve/main/gemma-4-E4B-it-Q4_0.gguf";
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'gemma-4-e4b': url must be a Hugging Face resolve URL at a 40-hex revision/);
  });

  it("refuses a component the licence inventory does not cover", () => {
    const r = fixture();
    const lic = JSON.parse(read(r, "release/licences.json"));
    lic.components = lic.components.filter((c) => c.id !== "kubo");
    write(r, "release/licences.json", JSON.stringify(lic));
    expect(errorsOf(r)).toMatch(/'kubo' has no entry in release\/licences.json/);
  });

  it("refuses a component toolchain that is not an exact version", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "citrate-node").build.toolchain = "stable";
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'citrate-node': build.toolchain must be an exact x.y.z version/);
  });

  it("refuses build.reproducible that is not true or false", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "citrate-node").build.reproducible = "yes";
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'citrate-node': build.reproducible must be true or false/);
  });

  it("refuses build.reproducible on a component that is not a cargo build", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "kubo").build.reproducible = true;
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'kubo': build.reproducible applies only to cargo builds/);
  });

  it("refuses a workspace crate that pins the chain at a rev other than the bundled node's", () => {
    // kit/Cargo.toml carries citrate-wallet-core too; a re-pin that moves only src-tauri leaves
    // two chain revs in the lock and a kit built against the old chain.
    const r = fixture();
    const node = comp(manifest(r), "citrate-node").source.rev;
    const kit = read(r, "kit/Cargo.toml");
    write(r, "kit/Cargo.toml", kit.replace(`citrate-chain.git", rev = "${node}"`, `citrate-chain.git", rev = "${"3".repeat(40)}"`));
    expect(read(r, "kit/Cargo.toml")).toContain("3".repeat(40));
    expect(errorsOf(r)).toMatch(new RegExp(`kit/Cargo.toml pins citrate-chain ${"3".repeat(40)}, the bundled node is ${node}`));
  });

  it("checks every workspace member named in the root Cargo.toml", () => {
    const r = fixture();
    const node = comp(manifest(r), "citrate-node").source.rev;
    const extra = `\ncitrate-wallet-core = { git = "https://github.com/CitrateNetwork/citrate-chain.git", rev = "${"4".repeat(40)}" }\n`;
    write(r, "components/Cargo.toml", read(r, "components/Cargo.toml") + extra);
    expect(errorsOf(r)).toMatch(new RegExp(`components/Cargo.toml pins citrate-chain ${"4".repeat(40)}, the bundled node is ${node}`));
  });

  it("refuses a toolchain that is not an exact version", () => {
    const r = fixture();
    const m = manifest(r);
    m.toolchain.rust = "stable";
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/toolchain.rust must be an exact x.y.z version/);
  });
});

// citrate-core hands mem-mcp its store key in an owner-only file named by
// CITRATE_MEM_STORE_KEY_FILE; mem-mcp reads it from citrate-memories 5aeda317 (#25) on. An older
// mem-mcp ignores the file and runs under a different daemon identity.
const KEY_FILE_REV = "5aeda31723693edf577f0bad238f691586ccde39";
const KEY_FILE_MARKER = "CITRATE_MEM_STORE_KEY_FILE";
const PRE_KEY_FILE_REV = "0e9d48822054f6c9d644e691909569d0bc19be02";

/** A git repo with a linear history a <- b <- c, beside a fixture root; returns its shas. */
function sourceRepo(root, name) {
  const dir = path.join(path.dirname(root), name);
  fs.mkdirSync(dir);
  const git = (...a) => execFileSync("git", ["-C", dir, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...a], { encoding: "utf8" }).trim();
  git("init", "-q");
  const shas = [];
  for (const n of ["a", "b", "c"]) {
    fs.writeFileSync(path.join(dir, n), n);
    git("add", n);
    git("commit", "-q", "-m", n);
    shas.push(git("rev-parse", "HEAD"));
  }
  return { dir, a: shas[0], b: shas[1], c: shas[2] };
}

describe("component requires (mem-mcp store key file)", () => {
  const memories = path.join(repo, "..", "citrate-memories");
  // The sibling citrate-memories checkout (the release Mac's layout), with both revs; CI has none.
  const hasCommit = (sha) => {
    try {
      execFileSync("git", ["-C", memories, "cat-file", "-e", `${sha}^{commit}`], { stdio: "ignore" });
      return true;
    } catch {
      return false;
    }
  };
  const haveMemories = fs.existsSync(memories) && hasCommit(KEY_FILE_REV) && hasCommit(PRE_KEY_FILE_REV);

  it("mem-mcp declares the store-key-file intake it must be built with", () => {
    const req = comp(manifest(repo), "mem-mcp").requires || [];
    expect(req).toEqual(expect.arrayContaining([expect.objectContaining({ rev: KEY_FILE_REV, marker: KEY_FILE_MARKER })]));
  });

  it.skipIf(!haveMemories)("the pinned mem-mcp contains citrate-memories#25 (key file)", () => {
    const rev = comp(manifest(repo), "mem-mcp").source.rev;
    expect(revContains(memories, KEY_FILE_REV, rev)).toBe(true);
  });

  it.skipIf(!haveMemories)("the 0.5.1 mem-mcp rev predates the key file (the pin this replaces)", () => {
    const c = { id: "mem-mcp", source: { rev: PRE_KEY_FILE_REV }, requires: [{ rev: KEY_FILE_REV, marker: KEY_FILE_MARKER, why: "key file" }] };
    expect(requirementRevErrors(c, memories).join("\n")).toMatch(/'mem-mcp': pinned rev 0e9d4882\S+ predates 5aeda317/);
  });

  it("refuses a pinned rev older than a required rev", () => {
    const r = fixture();
    const src = sourceRepo(r, "citrate-memories");
    const m = manifest(r);
    const c = comp(m, "mem-mcp");
    c.source.rev = src.a;
    c.requires = [{ rev: src.b, marker: KEY_FILE_MARKER, why: "store key file" }];
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(new RegExp(`'mem-mcp': pinned rev ${src.a} predates ${src.b}`));
  });

  it("accepts a pinned rev at or after the required rev, and is strict only on request", () => {
    const r = fixture();
    const src = sourceRepo(r, "citrate-memories");
    const at = (rev, need) => ({ id: "x", source: { rev }, requires: [{ rev: need, marker: KEY_FILE_MARKER, why: "w" }] });
    expect(requirementRevErrors(at(src.b, src.b), src.dir)).toEqual([]);
    expect(requirementRevErrors(at(src.c, src.b), src.dir)).toEqual([]);
    expect(requirementRevErrors(at(src.b, src.c), src.dir).join()).toMatch(/predates/);
    // A commit the checkout does not have: unknown. Lenient in CI's check, an error for a build.
    const missing = "1".repeat(40);
    expect(requirementRevErrors(at(missing, src.b), src.dir)).toEqual([]);
    expect(requirementRevErrors(at(missing, src.b), src.dir, { strict: true }).join()).toMatch(/cannot tell whether 1{40} contains/);
    expect(requirementRevErrors(at(src.c, src.b), path.join(src.dir, "nope"), { strict: true }).join()).toMatch(/cannot tell/);
  });

  it("refuses bytes without the required marker", () => {
    const r = fixture();
    const c = comp(manifest(r), "mem-mcp");
    c.requires = [{ rev: KEY_FILE_REV, marker: KEY_FILE_MARKER, why: "store key file" }];
    const old = path.join(r, "mem-mcp-old");
    const now = path.join(r, "mem-mcp-new");
    // 0.5.1's mem-mcp names only the inline env var, which is a prefix of the file one.
    fs.writeFileSync(old, Buffer.concat([Buffer.alloc(32), Buffer.from("CITRATE_MEM_STORE_KEY unset"), Buffer.alloc(8)]));
    fs.writeFileSync(now, Buffer.concat([Buffer.alloc(32), Buffer.from("CITRATE_MEM_STORE_KEY_FILECITRATE_MEM_STORE_KEY"), Buffer.alloc(8)]));
    expect(requirementByteErrors(c, old).join()).toMatch(/does not carry CITRATE_MEM_STORE_KEY_FILE, so it predates 5aeda317/);
    expect(requirementByteErrors(c, now)).toEqual([]);
    expect(requirementByteErrors(c, path.join(r, "absent")).join()).toMatch(/does not exist/);
  });

  it("checks every staged sidecar that has requirements", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "mem-mcp").requires = [{ rev: KEY_FILE_REV, marker: KEY_FILE_MARKER, why: "store key file" }];
    const dir = path.join(r, "bins");
    fs.mkdirSync(dir);
    expect(stagedRequirementErrors(m, dir, "aarch64-apple-darwin").join()).toMatch(/mem-mcp-aarch64-apple-darwin does not exist/);
    fs.writeFileSync(path.join(dir, "mem-mcp-aarch64-apple-darwin"), "usage: mem-mcp <store-path> <sock-path>");
    expect(stagedRequirementErrors(m, dir, "aarch64-apple-darwin").join()).toMatch(/does not carry CITRATE_MEM_STORE_KEY_FILE/);
    fs.writeFileSync(path.join(dir, "mem-mcp-aarch64-apple-darwin"), "CITRATE_MEM_STORE_KEY_FILE");
    expect(stagedRequirementErrors(m, dir, "aarch64-apple-darwin")).toEqual([]);
  });

  it("refuses a malformed requirement", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "mem-mcp").requires = [{ rev: "5aeda31", marker: "KEY", why: "" }];
    setManifest(r, m);
    const e = errorsOf(r);
    expect(e).toMatch(/'mem-mcp' requires\[0\]: rev must be a full 40-hex commit/);
    expect(e).toMatch(/'mem-mcp' requires\[0\]: marker must be a string of at least 8 characters/);
    expect(e).toMatch(/'mem-mcp' requires\[0\]: why missing/);
  });

  it("refuses a rev bump that keeps the old build's runtime-deps asset", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "node-agent").source.rev = "2".repeat(40);
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'node-agent' aarch64-apple-darwin: runtime-deps asset node-agent-aarch64-apple-darwin-0148b013616d-sha256-c0b45bc0c22b0109bf32f637fa82505e94fb5d927f6eb191df1a8070af688b72 is not the build of the pinned rev \(expected node-agent-aarch64-apple-darwin-222222222222\)/);
  });

  it.each([true, false])("checks a digest-named sidecar against its exact pin (match = %s)", (matches) => {
    const r = fixture();
    const m = manifest(r);
    const t = "aarch64-apple-darwin";
    const artifact = comp(m, "node-agent").artifacts[t];
    const old = artifact.runtime_deps_asset;
    const digest = pinnedDigest(m, parsePins(read(r, "src-tauri/runtime-deps.sha256")), "node-agent", t);
    const suffix = matches ? digest : (digest[0] === "a" ? "b" : "a") + digest.slice(1);
    // The pin may already be digest-named (node-agent 0148b013, L0-WP18f): name it from the rev-named base.
    const named = `${old.replace(/-sha256-[0-9a-f]{64}$/, "")}-sha256-${suffix}`;
    artifact.runtime_deps_asset = named;
    setManifest(r, m);
    edit(r, "src-tauri/runtime-deps.sha256", old, named);
    edit(r, ".github/workflows/release.yml", old, named);
    const errors = errorsOf(r);
    if (matches) expect(errors).toBe("");
    else expect(errors).toMatch(/does not match its pinned SHA-256/);
  });

  it.each([true, false])("checks a digest-named sidecar against its exact pin (match = %s)", (matches) => {
    const r = fixture();
    const m = manifest(r);
    const t = "aarch64-apple-darwin";
    const artifact = comp(m, "node-agent").artifacts[t];
    const old = artifact.runtime_deps_asset;
    const digest = pinnedDigest(m, parsePins(read(r, "src-tauri/runtime-deps.sha256")), "node-agent", t);
    const suffix = matches ? digest : (digest[0] === "a" ? "b" : "a") + digest.slice(1);
    // The pin may already be digest-named (node-agent 0148b013, L0-WP18f): name it from the rev-named base.
    const named = `${old.replace(/-sha256-[0-9a-f]{64}$/, "")}-sha256-${suffix}`;
    artifact.runtime_deps_asset = named;
    setManifest(r, m);
    edit(r, "src-tauri/runtime-deps.sha256", old, named);
    edit(r, ".github/workflows/release.yml", old, named);
    const errors = errorsOf(r);
    if (matches) expect(errors).toBe("");
    else expect(errors).toMatch(/does not match its pinned SHA-256/);
  });

  it("refuses release.yml that does not verify the staged sidecars' requirements", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "mem-mcp").requires = [{ rev: KEY_FILE_REV, marker: KEY_FILE_MARKER, why: "store key file" }];
    setManifest(r, m);
    const wf = read(r, ".github/workflows/release.yml");
    write(r, ".github/workflows/release.yml", wf.split("\n").filter((l) => !l.includes("verify-staged")).join("\n"));
    expect(errorsOf(r)).toMatch(/release.yml does not run `component-pins.mjs verify-staged src-tauri\/binaries aarch64-apple-darwin`/);
  });
});

// A target whose bytes another machine builds (the DGX records the Linux pins) is `pending` until
// that builder posts its digest: it names what is owed, and nothing can build or stage it.
describe("pending pins (a target waiting on its builder)", () => {
  const LINUX = "x86_64-unknown-linux-gnu";
  const REASON = "DGX (citrate-core-linux-build): build-component.sh --print-digest at the pinned rev";
  const pend = (r, id, target, reason = REASON) => {
    const m = manifest(r);
    const c = comp(m, id);
    delete c.artifacts[target];
    c.pending = { ...(c.pending || {}), [target]: reason };
    setManifest(r, m);
    return m;
  };

  it("a pending target has no digest, and the refusal names what is owed", () => {
    const r = fixture();
    const m = pend(r, "citrate-node", LINUX);
    const pins = parsePins(read(r, "src-tauri/runtime-deps.sha256"));
    expect(() => pinnedDigest(m, pins, "citrate-node", LINUX)).toThrow(/'citrate-node' x86_64-unknown-linux-gnu: pin pending: DGX \(citrate-core-linux-build\)/);
  });

  it("the check passes with a pending Linux target and lists it", () => {
    const r = fixture();
    const m = pend(r, "citrate-node", LINUX);
    expect(check(r)).toEqual([]);
    expect(pendingPins(m)).toContainEqual({ id: "citrate-node", target: LINUX, reason: REASON });
  });

  it("refuses a target that is both pinned and pending", () => {
    const r = fixture();
    const m = manifest(r);
    comp(m, "cluster-daemon").pending = { [LINUX]: REASON };
    setManifest(r, m);
    expect(comp(m, "cluster-daemon").artifacts[LINUX]).toBeDefined();
    expect(errorsOf(r)).toMatch(/'cluster-daemon' x86_64-unknown-linux-gnu: pinned and pending at once/);
  });

  it("refuses a pending target with no reason", () => {
    const r = fixture();
    pend(r, "hermes-sidecar", LINUX, "  ");
    expect(errorsOf(r)).toMatch(/'hermes-sidecar' x86_64-unknown-linux-gnu: pending needs a reason/);
  });

  it("refuses the macOS target as pending (the release Mac records it)", () => {
    const r = fixture();
    pend(r, "hermes-sidecar", "aarch64-apple-darwin");
    expect(errorsOf(r)).toMatch(/'hermes-sidecar' aarch64-apple-darwin: may not be pending/);
  });
});

describe("L0-WP18: mem-mcp on one rev on every OS, with the tenant keyring wrapped at rest", () => {
  // citrate-memories main b1e3cf10: 7e16645a (#34 candle 0.11.1 + bge golden, #36 per-install Windows
  // pipe, #39 RUSTSEC-2026-0620) + serde_json 1.0.157 (RUSTSEC-2026-0649/0650) + #41 (L9-WP15 part 1:
  // the tenant keyring in the KEYS column family is wrapped under a KEK outside the store).
  const MEM_REV = "b1e3cf10f353ae043f042e513a5e8c147e630985";
  it("no_target_revs_for_mem_mcp: every target builds from source.rev", () => {
    const c = comp(manifest(repo), "mem-mcp");
    expect(c.source.target_revs ?? {}).toEqual({});
    expect(c.source.rev).toBe(MEM_REV);
  });
  it("mem-mcp requires the keyring KEK intake (CITRATE_MEM_KEK_FILE, memories#41)", () => {
    const req = comp(manifest(repo), "mem-mcp").requires || [];
    expect(req).toEqual(expect.arrayContaining([
      expect.objectContaining({ rev: KEY_FILE_REV, marker: KEY_FILE_MARKER }),
      expect.objectContaining({ rev: MEM_REV, marker: "CITRATE_MEM_KEK_FILE" }),
    ]));
  });
  it("every mem-mcp release target is pinned to bytes of that rev", () => {
    const c = comp(manifest(repo), "mem-mcp");
    for (const t of ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]) {
      expect(c.artifacts[t].runtime_deps_asset).toMatch(new RegExp(`^mem-mcp-${t}-b1e3cf10f353-sha256-[0-9a-f]{64}$`));
    }
    expect(c.artifacts["x86_64-pc-windows-msvc"].runtime_deps_asset).toBe("mem-mcp-x86_64-pc-windows-msvc-b1e3cf10f353");
    expect(c.pending ?? {}).toEqual({});
  });
});

describe("Core 0.6.10: comms-member-daemon pinned to the Groups recovery build", () => {
  // citrate-comms main 250d1fc2: bb6a515e (serde_json RUSTSEC fix) + #92 (new MLS groups use the
  // post-quantum suite by default) + #89 (L9-WP12 part 2: the member daemon's MLS state snapshot is
  // written as CPS-1, HKDF-SHA-256 + AES-256-GCM via citrate-pqc sym). 6386e571 = 250d1fc2 + #97 (release
  // profile: fat LTO, 1 CGU, stripped; the 0.6.0 size gate), no code change.
  // Core 0.6.10 advances to the Comms #106 merge for Groups recovery.
  const COMMS_REV = "840c8cae4bd8a4bfe6da62b5eefa267564b0ac51";
  it("one rev on every target", () => {
    const c = comp(manifest(repo), "comms-member-daemon");
    expect(c.source.rev).toBe(COMMS_REV);
    expect(c.source.target_revs ?? {}).toEqual({});
  });
  it("every unix release target is pinned to digest-named runner bytes of that rev", () => {
    const c = comp(manifest(repo), "comms-member-daemon");
    for (const t of ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]) {
      expect(c.artifacts[t].runtime_deps_asset).toMatch(new RegExp(`^comms-member-daemon-${t}-${COMMS_REV.slice(0, 12)}-sha256-[0-9a-f]{64}$`));
    }
    expect(c.artifacts["x86_64-pc-windows-msvc"].runtime_deps_asset).toBe(`comms-member-daemon-x86_64-pc-windows-msvc-${COMMS_REV.slice(0, 12)}`);
    expect(c.pending ?? {}).toEqual({});
  });
});

describe("per-target source revs (source.target_revs)", () => {
  const WIN = "x86_64-pc-windows-msvc";
  const REV = "a".repeat(40);

  it("builds a target from its own rev and every other target from source.rev", () => {
    const r = fixture();
    const m = manifest(r);
    const c = comp(m, "cluster-daemon");
    // The real Windows pin names its asset after the real target rev; this case sets a synthetic one.
    delete c.artifacts[WIN];
    c.source.target_revs = { [WIN]: { rev: REV, why: "Windows pipe-name fix only" } };
    setManifest(r, m);
    expect(revFor(c, WIN)).toBe(REV);
    expect(revFor(c, "aarch64-apple-darwin")).toBe(c.source.rev);
    expect(errorsOf(r)).toBe("");
  });

  it("names a target's runtime-deps asset after that target's rev", () => {
    const r = fixture();
    const m = manifest(r);
    const c = comp(m, "cluster-daemon");
    c.source.target_revs = { "aarch64-apple-darwin": { rev: REV, why: "test" } };
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'cluster-daemon' aarch64-apple-darwin: runtime-deps asset cluster-daemon-aarch64-apple-darwin-88056aae3ff5 is not the build of the pinned rev \(expected cluster-daemon-aarch64-apple-darwin-aaaaaaaaaaaa\)/);
  });

  it("refuses a target rev that is not a full commit, has no why, or equals source.rev", () => {
    const r = fixture();
    const m = manifest(r);
    const c = comp(m, "mem-mcp");
    c.source.target_revs = { [WIN]: { rev: "abc123" }, "x86_64-unknown-linux-gnu": { rev: c.source.rev, why: "same" } };
    setManifest(r, m);
    const e = errorsOf(r);
    expect(e).toMatch(/'mem-mcp' x86_64-pc-windows-msvc: source.target_revs rev must be a full 40-hex commit/);
    expect(e).toMatch(/'mem-mcp' x86_64-pc-windows-msvc: source.target_revs needs a why/);
    expect(e).toMatch(/'mem-mcp' x86_64-unknown-linux-gnu: source.target_revs rev equals source.rev/);
  });

  // The bundled node: one consensus. A per-target node rev must name its base (= source.rev), and a
  // PINNED one carries the network cut's fingerprint and the smoke run (owner 2026-11-24).
  const FP = JSON.parse(fs.readFileSync(path.join(repo, "release/network-cut.json"), "utf8")).consensusFingerprint;
  const RUN = "https://github.com/CitrateNetwork/citrate-core/actions/runs/1";
  const nodeWin = (r, entry, pinned) => {
    const m = manifest(r);
    const n = comp(m, "citrate-node");
    // The real Windows pin names its asset after the real target rev; these cases set a synthetic one.
    delete n.artifacts[WIN];
    n.source.target_revs = { [WIN]: { rev: REV, why: "cfg-only Windows build fix", base: n.source.rev, ...entry } };
    if (pinned) n.artifacts[WIN] = { sha256: "b".repeat(64), evidence: "test" };
    setManifest(r, m);
    // LQ-WP06: a per-target rev carries its committed source fingerprint against the base.
    // The committed 98c513ec record is against the r1007 node rev; the synthetic one is re-based on
    // the shipped node rev (the TOK1B cut's), which is what the check compares it with.
    const rec = JSON.parse(read(r, "release/evidence/chain/98c513ec47d8/source-fingerprint.json"));
    fs.mkdirSync(path.join(r, "release/evidence/chain", REV.slice(0, 12)), { recursive: true });
    write(r, `release/evidence/chain/${REV.slice(0, 12)}/source-fingerprint.json`, JSON.stringify({ ...rec, rev: REV, base: { ...rec.base, rev: n.source.rev } }));
    return n;
  };

  it("lets the node build an unpinned target from the base plus a later rev", () => {
    const r = fixture();
    nodeWin(r, {}, false);
    expect(errorsOf(r)).toBe("");
  });

  it("refuses a node target rev that does not name the base it extends", () => {
    const r = fixture();
    nodeWin(r, { base: "1".repeat(40) }, false);
    expect(errorsOf(r)).toMatch(/'citrate-node' x86_64-pc-windows-msvc: a node target rev must name its base/);
    const r2 = fixture();
    const m = manifest(r2);
    comp(m, "citrate-node").source.target_revs = { [WIN]: { rev: REV, why: "x" } };
    setManifest(r2, m);
    expect(errorsOf(r2)).toMatch(/a node target rev must name its base/);
  });

  const REPORTED = "0x2b0f96ee2bb3ff72d69370dc19a7ffd4";
  it("refuses a pinned node target rev without both fingerprints and a smoke run", () => {
    const r = fixture();
    nodeWin(r, {}, true);
    const e = errorsOf(r);
    expect(e).toMatch(/a pinned node target rev needs consensusFingerprint, the fingerprint the built binary reports/);
    expect(e).toMatch(/a pinned node target rev needs baseEquivalentFingerprint/);
    expect(e).toMatch(/a pinned node target rev needs smokeRun/);
    const r2 = fixture();
    nodeWin(r2, { consensusFingerprint: REPORTED, baseEquivalentFingerprint: "0x" + "0".repeat(32), smokeRun: RUN }, true);
    expect(errorsOf(r2)).toMatch(/needs baseEquivalentFingerprint .* equal to release\/network-cut.json's/);
    const r3 = fixture();
    nodeWin(r3, { consensusFingerprint: REPORTED, baseEquivalentFingerprint: FP, smokeRun: "https://example.com/run/1" }, true);
    expect(errorsOf(r3)).toMatch(/needs smokeRun/);
  });

  it("accepts a pinned node target rev with its reported fingerprint, the base-equivalent one and its smoke run", () => {
    const r = fixture();
    nodeWin(r, { consensusFingerprint: REPORTED, baseEquivalentFingerprint: FP, smokeRun: RUN }, true);
    expect(errorsOf(r)).toBe("");
  });

  it("refuses a recorded fingerprint equal to the base's for another rev (it cannot be what the binary reported)", () => {
    const r = fixture();
    nodeWin(r, { consensusFingerprint: FP, baseEquivalentFingerprint: FP, smokeRun: RUN }, true);
    expect(errorsOf(r)).toMatch(/consensusFingerprint equals the base's, which a binary of another rev cannot report/);
  });

  it("refuses a base-equivalent fingerprint that is not the cut's, even before the pin", () => {
    const r = fixture();
    nodeWin(r, { baseEquivalentFingerprint: "0xdeadbeef" }, false);
    expect(errorsOf(r)).toMatch(/baseEquivalentFingerprint 0xdeadbeef is not the network cut's/);
  });
});

describe("the committed Windows pins", () => {
  // Since the TOK1B cut (go-day F2) the Windows node is built from the cut's own chain rev: no
  // per-target rev, one node rev on every OS (chain-touch policy 4).
  it("pin the node at the cut's own rev on Windows (no target rev), and pass the check", () => {
    const m = JSON.parse(fs.readFileSync(path.join(repo, "release/components.json"), "utf8"));
    const n = m.components.find((c) => c.id === "citrate-node");
    const cut = JSON.parse(fs.readFileSync(path.join(repo, "release/network-cut.json"), "utf8"));
    expect(n.source.target_revs).toBeUndefined();
    expect(n.source.rev).toBe(cut.chainRev);
    expect(n.artifacts["x86_64-pc-windows-msvc"].runtime_deps_asset).toBe(`citrate-x86_64-pc-windows-msvc-${cut.chainRev.slice(0, 12)}`);
    expect(read(repo, "src-tauri/runtime-deps.sha256")).toMatch(new RegExp(`^[0-9a-f]{64}  citrate-x86_64-pc-windows-msvc-${cut.chainRev.slice(0, 12)}\\.PROVENANCE\\.txt$`, "m"));
    expect(check(repo)).toEqual([]);
  });
});

// L0-WP21m (coordinator HIGH, 2026-11-30): fresh source builds of the sidecars differ from their
// pins (LQ, REPRO_BUILDS_0.6.0), so a release candidate stages the PINNED runtime-deps bytes on
// every platform and proves each staged file's sha256 equals its pin, failing closed.
describe("the release candidate stages the pinned bytes (dry_run_stage pinned)", () => {
  const MAC = "aarch64-apple-darwin";
  const WIN = "x86_64-pc-windows-msvc";
  const sha = (b) => execFileSync("shasum", ["-a", "256"], { input: b }).toString().split(" ")[0];
  function staged(target, { only } = {}) {
    // A staging dir whose files hash to the pins: a fake manifest + pins with one byte string each.
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "staged-"));
    tmpDirs.push(dir);
    const ext = target.includes("-windows-") ? ".exe" : "";
    const m = { components: [] };
    const pins = new Map();
    for (const id of only ?? ["node-agent", "cluster-daemon"]) {
      const bytes = Buffer.from(`bytes of ${id} for ${target}`);
      fs.writeFileSync(path.join(dir, `${id}-${target}${ext}`), bytes);
      const asset = `${id}-${target}-aaaaaaaaaaaa`;
      pins.set(asset, [sha(bytes)]);
      m.components.push({ id, external_bin: `binaries/${id}`, artifacts: { [target]: { runtime_deps_asset: asset } } });
    }
    return { dir, m, pins, ext };
  }

  it("passes when every staged sidecar hashes to its pin", () => {
    const { dir, m, pins } = staged(MAC);
    expect(stagedDigestErrors(m, pins, dir, MAC).errors).toEqual([]);
  });

  it("fails closed on a staged sidecar whose sha256 is not its pin (a fresh build)", () => {
    const { dir, m, pins } = staged(MAC);
    fs.writeFileSync(path.join(dir, `cluster-daemon-${MAC}`), "rebuilt on the runner");
    expect(stagedDigestErrors(m, pins, dir, MAC).errors.join("\n")).toMatch(/'cluster-daemon' aarch64-apple-darwin: staged .* is not the pinned bytes/);
  });

  it("fails closed on a pinned sidecar that was not staged", () => {
    const { dir, m, pins } = staged(WIN);
    fs.rmSync(path.join(dir, `node-agent-${WIN}.exe`));
    expect(stagedDigestErrors(m, pins, dir, WIN).errors.join("\n")).toMatch(/'node-agent' x86_64-pc-windows-msvc: .* was not staged/);
  });

  it("refuses an unpinned (pending) sidecar unless the run allows unpinned builds, and then lists it", () => {
    const { dir, m, pins } = staged(WIN);
    m.components.push({ id: "hermes-sidecar", external_bin: "binaries/hermes", artifacts: {}, pending: { [WIN]: "OWED" } });
    fs.writeFileSync(path.join(dir, `hermes-${WIN}.exe`), "built from source");
    expect(stagedDigestErrors(m, pins, dir, WIN).errors.join("\n")).toMatch(/'hermes-sidecar' x86_64-pc-windows-msvc: no pinned bytes/);
    const r = stagedDigestErrors(m, pins, dir, WIN, { allowUnpinned: true });
    expect(r.errors).toEqual([]);
    expect(r.unpinned).toEqual(["hermes-sidecar"]);
  });

  // ACP-061: goose-acp, codex-cli and agent-node do not ship on Windows (skip_targets).
  it("skips a component that does not ship on the target (skip_targets), and only that one", () => {
    const { dir, m, pins } = staged(WIN);
    m.components.push({ id: "goose-acp", external_bin: "binaries/goose-acp", artifacts: {}, skip_targets: { [WIN]: "L2-WP09" } });
    const r = stagedDigestErrors(m, pins, dir, WIN);
    expect(r.errors).toEqual([]);
    expect(r.ok.sort()).toEqual(["cluster-daemon", "node-agent"]);
    m.components.push({ id: "codex-cli", external_bin: "binaries/codex", artifacts: {}, skip_targets: { [MAC]: "elsewhere" } });
    expect(stagedDigestErrors(m, pins, dir, WIN).errors.join("\n")).toMatch(/'codex-cli' x86_64-pc-windows-msvc: no pinned bytes/);
  });

  it("the bundled agents ship on macOS and Linux and skip Windows with a reason", () => {
    const m = JSON.parse(read(repo, "release/components.json"));
    for (const id of ["goose-acp", "codex-cli", "agent-node"]) {
      const c = comp(m, id);
      expect(c.build.kind).toBe("download");
      for (const t of [MAC, "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]) expect(c.artifacts[t].sha256).toMatch(/^[0-9a-f]{64}$/);
      expect(c.artifacts[WIN]).toBeUndefined();
      expect(c.skip_targets[WIN]).toMatch(/L2-WP09/);
    }
  });

  it("refuses skip_targets with no reason, on a release target, also pinned, or listed by that OS's overlay", () => {
    const r = fixture();
    let m = manifest(r);
    comp(m, "goose-acp").skip_targets[WIN] = " ";
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'goose-acp' x86_64-pc-windows-msvc: skip_targets needs a reason/);
    m = manifest(r);
    comp(m, "goose-acp").skip_targets = { [MAC]: "no" };
    setManifest(r, m);
    expect(errorsOf(r)).toMatch(/'goose-acp' aarch64-apple-darwin: pinned and skipped at once/);
    expect(errorsOf(r)).toMatch(/'goose-acp' aarch64-apple-darwin: a release target ships every component/);
    m = manifest(r);
    comp(m, "goose-acp").skip_targets = { [WIN]: "L2-WP09" };
    setManifest(r, m);
    edit(r, "src-tauri/tauri.bundle-windows.conf.json", '"binaries/hermes"', '"binaries/hermes",\n      "binaries/goose-acp"');
    expect(errorsOf(r)).toMatch(/'goose-acp' x86_64-pc-windows-msvc: skipped, but tauri.bundle-windows.conf.json lists binaries\/goose-acp/);
  });

  it("refuses release.yml whose job does not verify the staged digests", () => {
    const r = fixture();
    edit(r, ".github/workflows/release.yml", `component-pins.mjs verify-staged-digests src-tauri/binaries ${MAC}`, "true");
    expect(errorsOf(r)).toMatch(/release.yml does not run `component-pins.mjs verify-staged-digests src-tauri\/binaries aarch64-apple-darwin`/);
  });

  it("refuses a release.yml whose dry_run_stage default is not pinned", () => {
    const r = fixture();
    const wf = read(r, ".github/workflows/release.yml");
    const i = wf.indexOf("      dry_run_stage:");
    const j = wf.indexOf("default: pinned", i);
    expect(i).toBeGreaterThan(-1);
    expect(j).toBeGreaterThan(i);
    write(r, ".github/workflows/release.yml", wf.slice(0, j) + "default: build" + wf.slice(j + "default: pinned".length));
    expect(errorsOf(r)).toMatch(/release.yml: dry_run_stage must default to pinned/);
  });

  it("refuses a release.yml job that ignores dry_run_stage (no STAGE_PINNED in its env)", () => {
    const r = fixture();
    const wf = read(r, ".github/workflows/release.yml");
    const line = wf.split("\n").find((l) => l.includes("STAGE_PINNED: ${{"));
    expect(line).toBeDefined();
    write(r, ".github/workflows/release.yml", wf.replace(line + "\n", ""));
    expect(errorsOf(r)).toMatch(/release.yml: every job that sets DRY_RUN must set STAGE_PINNED/);
  });

  it("refuses a release-windows.yml that does not stage pinned bytes by default or skips the digest check", () => {
    let r = fixture();
    const wf = read(r, ".github/workflows/release-windows.yml");
    const i = wf.indexOf("      dry_run_stage:");
    const j = wf.indexOf("default: pinned", i);
    expect(i).toBeGreaterThan(-1);
    expect(j).toBeGreaterThan(i);
    write(r, ".github/workflows/release-windows.yml", wf.slice(0, j) + "default: build" + wf.slice(j + "default: pinned".length));
    expect(errorsOf(r)).toMatch(/release-windows.yml: dry_run_stage must default to pinned/);
    r = fixture();
    edit(r, ".github/workflows/release-windows.yml", "component-pins.mjs verify-staged-digests", "true # verify-staged-digests removed");
    expect(errorsOf(r)).toMatch(/release-windows.yml does not run `component-pins.mjs verify-staged-digests src-tauri\/binaries/);
  });
});

// OWNER P0 (2026-11-30, reproducible builds; REPRO_BUILDS_0.6.0.md, LQ #1333): every cargo
// component builds with the reproducible recipe (SOURCE_DATE_EPOCH = the pinned commit time, TZ=UTC,
// LC_ALL=C, --remap-path-prefix of the build tree and CARGO_HOME), which removes the vendored
// OpenSSL build date in the node and the build-root path in hermes. The pin runners install every
// system library a component graph links (comms-member-daemon needs libdbus-1-dev on Linux).
describe("the release recipe is reproducible", () => {
  const m = JSON.parse(fs.readFileSync(path.join(repo, "release", "components.json"), "utf8"));
  it("every cargo component sets build.reproducible: true", () => {
    const cargo = m.components.filter((c) => c.build && c.build.kind === "cargo");
    expect(cargo.map((c) => c.id)).toEqual(["citrate-node", "node-agent", "mem-mcp", "comms-member-daemon", "cluster-daemon", "hermes-sidecar"]);
    for (const c of cargo) expect(c.build.reproducible, c.id).toBe(true);
  });
  it("sidecar-pins.yml installs libdbus-1-dev on its Linux legs", () => {
    const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "sidecar-pins.yml"), "utf8");
    const step = wf.slice(wf.indexOf("- name: Linux build packages"), wf.indexOf("- uses: dtolnay/rust-toolchain"));
    expect(step).toMatch(/apt-get install -y [^\n]*\blibdbus-1-dev\b/);
  });
});

describe("LQ-WP06: the node's consensus source (release/chain-touch.json class A)", () => {
  it("nodeConsensusPaths() equals chain-touch class A, globs cut to their prefix", () => {
    const a = JSON.parse(fs.readFileSync(path.join(repo, "release/chain-touch.json"), "utf8")).classes.A.paths;
    const promoted = fs.readdirSync(path.join(repo, "release/evidence/chain")).sort()
      .map((d) => path.join(repo, "release/evidence/chain", d, "source-fingerprint.json")).filter((f) => fs.existsSync(f))
      .flatMap((f) => JSON.parse(fs.readFileSync(f, "utf8")).promoted || []);
    expect(nodeConsensusPaths()).toEqual([...new Set([...a.map((p) => p.replace(/^(\*\*\/)+/, "").split(/[*?]/)[0]), ...promoted])]);
    expect(nodeConsensusPaths()).not.toContain("");
    for (const p of [".cargo/config", ".cargo/config.toml"]) expect(nodeConsensusPaths()).toContain(p);
    for (const p of ["node/src/mergeset.rs", "node/src/canonical_apply.rs", "node/src/finality_", "node/src/producer.rs", "wallet-core/"]) expect(nodeConsensusPaths()).toContain(p);
  });

  // A sibling chain checkout with a base and targets: rules_fp is computed from git objects.
  const env = { ...process.env, GIT_CONFIG_GLOBAL: os.devnull, GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const LOCK = 'version = 4\n[[package]]\nname = "citrate-node"\nversion = "0.4.0"\n';
  function chainFixture() {
    const root = fixture();
    const dir = path.join(root, "..", "chainfx");
    fs.mkdirSync(dir);
    const git = (...a) => execFileSync("git", ["-C", dir, ...a], { env, encoding: "utf8" }).trim();
    const commit = (files, msg) => {
      for (const [p, body] of Object.entries(files)) {
        fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
        fs.writeFileSync(path.join(dir, p), body);
      }
      git("add", "-A");
      git("commit", "-q", "-m", msg);
      return git("rev-parse", "HEAD");
    };
    git("init", "-q");
    const base = commit({ "Cargo.lock": LOCK, "node/Cargo.toml": '[package]\nname = "citrate-node"\n', "rust-toolchain.toml": '[toolchain]\nchannel = "1.96.0"\n', "core/consensus/src/lib.rs": "a\n", "core/storage/src/fd_limit.rs": "a\n" }, "base");
    const bOnly = commit({ "core/storage/src/fd_limit.rs": "cfg(unix)\n" }, "class B");
    const aMove = commit({ "node/src/mergeset.rs": "changed\n" }, "class A");
    return { root, base, bOnly, aMove, c: { id: "citrate-node", source: { rev: base, checkout: "chainfx" }, artifacts: {} } };
  }
  const T = "x86_64-pc-windows-msvc";

  it("accepts a target rev whose rules_fp equals the base's (a class B change only)", () => {
    const f = chainFixture();
    // ...with its committed record, as the tool writes it.
    const out = execFileSync("python3", ["-I", path.join(repo, "scripts/ci/lq/consensus-source-fingerprint.py"), "--chain", path.join(f.root, "..", "chainfx"), "--rev", f.bOnly, "--base", f.base, "--json"], { encoding: "utf8" });
    fs.mkdirSync(path.join(f.root, "release/evidence/chain", f.bOnly.slice(0, 12)), { recursive: true });
    fs.writeFileSync(path.join(f.root, "release/evidence/chain", f.bOnly.slice(0, 12), "source-fingerprint.json"), out);
    expect(nodeTargetRevErrors(f.c, T, { rev: f.bOnly, why: "x", base: f.base }, f.root)).toEqual([]);
  });

  it("refuses a target rev whose rules_fp differs from the base, naming the class A file", () => {
    const f = chainFixture();
    const e = nodeTargetRevErrors(f.c, T, { rev: f.aMove, why: "x", base: f.base }, f.root).join("\n");
    expect(e).toMatch(/changes the consensus source relative to the base .*class A: node\/src\/mergeset.rs/);
  });

  it("refuses a recorded rulesSourceFingerprint that is malformed or not the target rev's", () => {
    const f = chainFixture();
    expect(nodeTargetRevErrors(f.c, T, { rev: f.bOnly, why: "x", base: f.base, rulesSourceFingerprint: "0xabc" }, f.root).join("\n")).toMatch(/rulesSourceFingerprint must be 0x \+ 64 hex/);
    expect(nodeTargetRevErrors(f.c, T, { rev: f.bOnly, why: "x", base: f.base, rulesSourceFingerprint: "0x" + "0".repeat(64) }, f.root).join("\n")).toMatch(/is not the target rev's \(0x[0-9a-f]{64}\)/);
  });
});

// Independent review of #1005 (P1, P2): CI has no chain checkout, so a per-target node rev must
// carry committed proof: release/evidence/chain/<rev12>/source-fingerprint.json comparing it with the
// pinned base, rules equal. And the sidecar guard's prefixes include the crates the fingerprint
// promotes to class A (linked by the node, in neither class), from every committed record.
describe("LQ-WP06: per-target node revs carry committed source-fingerprint evidence", () => {
  const T = "x86_64-pc-windows-msvc";
  const BASE = "68434069de707e8454a1313a1f2e20ba449300f5";
  const REV = "98c513ec47d8055a4a36ae48a507f62f9b736af0";
  const c = { id: "citrate-node", source: { rev: BASE, artifacts: {} }, artifacts: {} };
  function evRoot(record) {
    const root = fixture();
    fs.rmSync(path.join(root, "release/evidence/chain", REV.slice(0, 12), "source-fingerprint.json"), { force: true });
    if (record !== null) {
      fs.mkdirSync(path.join(root, "release/evidence/chain", REV.slice(0, 12)), { recursive: true });
      fs.writeFileSync(path.join(root, "release/evidence/chain", REV.slice(0, 12), "source-fingerprint.json"), JSON.stringify(record));
    }
    return root;
  }
  const good = () => JSON.parse(fs.readFileSync(path.join(repo, "release/evidence/chain", REV.slice(0, 12), "source-fingerprint.json"), "utf8"));

  it("the committed Windows rev's record is accepted", () => {
    expect(nodeTargetRevErrors(c, T, { rev: REV, why: "x", base: BASE }, evRoot(good()))).toEqual([]);
  });
  it.each([
    ["no record", null, /no committed source fingerprint/],
    ["a record for another rev", { ...good(), rev: BASE }, /is not for/],
    ["a record against another base", { ...good(), base: { ...good().base, rev: REV } }, /against the base/],
    ["a record whose rules differ", { ...good(), base: { ...good().base, rules_equal: false } }, /rules differ/],
    ["a record whose rules_fp is not the base's", { ...good(), rules_fp: "0x" + "1".repeat(64) }, /rules differ/],
  ])("%s is refused", (_what, rec, want) => {
    expect(nodeTargetRevErrors(c, T, { rev: REV, why: "x", base: BASE }, evRoot(rec)).join("\n")).toMatch(want);
  });
  it("a rulesSourceFingerprint that is not the record's is refused", () => {
    expect(nodeTargetRevErrors(c, T, { rev: REV, why: "x", base: BASE, rulesSourceFingerprint: "0x" + "2".repeat(64) }, evRoot(good())).join("\n")).toMatch(/is not the committed record's/);
  });
  it("nodeConsensusPaths() includes every committed record's promoted crates", () => {
    for (const d of fs.readdirSync(path.join(repo, "release/evidence/chain"))) {
      const f = path.join(repo, "release/evidence/chain", d, "source-fingerprint.json");
      if (!fs.existsSync(f)) continue;
      for (const p of JSON.parse(fs.readFileSync(f, "utf8")).promoted || []) expect(nodeConsensusPaths(), `${d}: ${p}`).toContain(p);
    }
    expect(nodeConsensusPaths()).toContain("crates/citrate-commd-verify/");
  });
});

// Review of #1005 round 2 (P3): a malformed promoted list is refused with the file named, and only the
// command that needs the list reads the evidence.
describe("node-consensus-paths reads the evidence only when asked", () => {
  it("refuses a promoted value that is not a list of directory paths, naming the file", () => {
    const root = fixture();
    const f = path.join(root, "release/evidence/chain/98c513ec47d8/source-fingerprint.json");
    fs.writeFileSync(f, JSON.stringify({ ...JSON.parse(fs.readFileSync(f, "utf8")), promoted: "core/x/" }));
    expect(() => nodeConsensusPaths(path.join(repo, "release/chain-touch.json"), path.join(root, "release/evidence/chain"))).toThrow(/98c513ec47d8\/source-fingerprint\.json: promoted must be a list/);
  });
  it("the module computes the list only when asked (no import-time read of the evidence)", async () => {
    const mod = await import("./component-pins.mjs");
    expect(mod.NODE_CONSENSUS_PATHS).toBeUndefined();
    expect(fs.readFileSync(path.join(repo, "scripts/component-pins.mjs"), "utf8")).toMatch(/process\.stdout\.write\(nodeConsensusPaths\(\)\.join/);
  });
});

// B16 (owner 2026-12-09, round 7 item 7): src-tauri/tauri.conf.json `version` is the ONE place the
// app version is set. release/components.json `release` (what macOS packaged acceptance expects of
// the bundle, scripts/ci/macos-acceptance.mjs releaseBundleSpec) is generated from it by
// `component-pins.mjs sync-release`, and `check` (the CI node job) fails on any copy that differs:
// components.json, package.json, package-lock.json (root and packages[""]), src-tauri/Cargo.toml
// and the citrate-core entry of Cargo.lock. A platform overlay may not set its own version.
describe("version authority: src-tauri/tauri.conf.json (B16)", () => {
  const authority = (root) => JSON.parse(read(root, "src-tauri/tauri.conf.json")).version;
  const setAuthority = (root, v) => {
    const c = JSON.parse(read(root, "src-tauri/tauri.conf.json"));
    edit(root, "src-tauri/tauri.conf.json", `"version": "${c.version}"`, `"version": "${v}"`);
  };

  it("names tauri.conf.json as the authority", () => {
    expect(VERSION_AUTHORITY).toBe("src-tauri/tauri.conf.json");
  });

  it("this repository is converged: components.json release equals the tauri.conf.json version", () => {
    expect(versionAuthorityErrors(repo)).toEqual([]);
    expect(manifest(repo).release).toBe(authority(repo));
  });

  it("fails when release/components.json release differs from the authority", () => {
    const r = fixture();
    const m = manifest(r);
    m.release = "0.5.2";
    setManifest(r, m);
    expect(errorsOf(r)).toContain(`release/components.json release '0.5.2' is not the ${VERSION_AUTHORITY} version '${authority(r)}'`);
  });

  it("fails when the authority moves and the generated release does not", () => {
    const r = fixture();
    setAuthority(r, "9.8.7");
    const e = errorsOf(r);
    expect(e).toContain(`release/components.json release '${manifest(r).release}' is not the ${VERSION_AUTHORITY} version '9.8.7'`);
    // every hand-kept copy is named, so a partial bump cannot pass
    for (const f of ["package.json", "package-lock.json", "package-lock.json packages[\"\"]", "src-tauri/Cargo.toml", "Cargo.lock citrate-core"]) {
      expect(e).toContain(`${f} version '${authority(repo)}' is not the ${VERSION_AUTHORITY} version '9.8.7'`);
    }
  });

  it("fails on each hand-kept copy alone", () => {
    const v = authority(repo);
    const cases = [
      ["package.json", (r) => edit(r, "package.json", `"version": "${v}"`, `"version": "0.0.1"`), "package.json"],
      ["src-tauri/Cargo.toml", (r) => edit(r, "src-tauri/Cargo.toml", `version = "${v}"`, `version = "0.0.1"`), "src-tauri/Cargo.toml"],
      ["Cargo.lock", (r) => edit(r, "Cargo.lock", `name = "citrate-core"\nversion = "${v}"`, `name = "citrate-core"\nversion = "0.0.1"`), "Cargo.lock citrate-core"],
      ["package-lock.json root", (r) => {
        const j = JSON.parse(read(r, "package-lock.json"));
        j.version = "0.0.1";
        write(r, "package-lock.json", JSON.stringify(j, null, 2) + "\n");
      }, "package-lock.json"],
      ["package-lock.json packages[\"\"]", (r) => {
        const j = JSON.parse(read(r, "package-lock.json"));
        j.packages[""].version = "0.0.1";
        write(r, "package-lock.json", JSON.stringify(j, null, 2) + "\n");
      }, 'package-lock.json packages[""]'],
    ];
    for (const [, mutate, label] of cases) {
      const r = fixture();
      mutate(r);
      const e = versionAuthorityErrors(r);
      expect(e).toEqual([`${label} version '0.0.1' is not the ${VERSION_AUTHORITY} version '${v}'`]);
    }
  });

  it("a platform overlay may not set its own version", () => {
    const r = fixture();
    const f = "src-tauri/tauri.bundle-linux.conf.json";
    const j = JSON.parse(read(r, f));
    j.version = authority(r);
    write(r, f, JSON.stringify(j, null, 2) + "\n");
    expect(versionAuthorityErrors(r)).toEqual([`${f} sets "version"; only ${VERSION_AUTHORITY} may`]);
  });

  it("refuses an authority that is not x.y.z[-pre]", () => {
    const r = fixture();
    setAuthority(r, "0.6");
    expect(versionAuthorityErrors(r)).toContain(`${VERSION_AUTHORITY} version '0.6' is not x.y.z[-pre]`);
  });

  it("sync-release generates release from the authority, changing only that line", () => {
    const r = fixture();
    const v = authority(r);
    const m = manifest(r);
    m.release = "0.5.2";
    setManifest(r, m);
    const before = read(r, "release/components.json");
    expect(syncRelease(r)).toEqual({ from: "0.5.2", to: v, changed: true });
    const after = read(r, "release/components.json");
    expect(after.split("\n").filter((l, i) => l !== before.split("\n")[i])).toEqual([`  "release": "${v}",`]);
    expect(versionAuthorityErrors(r)).toEqual([]);
    expect(syncRelease(r)).toEqual({ from: v, to: v, changed: false });
  });

  it("the CLI: check fails on a mismatch; sync-release converges it", () => {
    const r = fixture();
    const m = manifest(r);
    m.release = "0.5.2";
    setManifest(r, m);
    const cli = path.join(repo, "scripts", "component-pins.mjs");
    let failed = false;
    try {
      execFileSync(process.execPath, [cli, "check", "--root", r], { stdio: "pipe" });
    } catch (e) {
      failed = true;
      expect(String(e.stderr)).toContain("release/components.json release '0.5.2'");
    }
    expect(failed).toBe(true);
    const out = execFileSync(process.execPath, [cli, "sync-release", "--root", r], { encoding: "utf8" });
    expect(out).toContain(`release/components.json release 0.5.2 -> ${authority(r)}`);
    expect(versionAuthorityErrors(r)).toEqual([]);
  });
});

// A component may build with its own toolchain (build.toolchain; scripts/build-component.sh reads it).
// The runners that build pins must install that toolchain, with the target, before they build:
// hermes-sidecar at agent-runtime 4e0f6f91 needs rustc >= 1.97 (wasmtime 50, the RUSTSEC fix).
describe("a component's own toolchain is installed where pins are built", () => {
  const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  it("limits the proposed compiler to the exact node dispatch and checks both native build roots", () => {
    const text = fs.readFileSync(path.join(repo, ".github/workflows/sidecar-pins.yml"), "utf8");
    const selector = text.match(/^  NODE_PROPOSAL: (.*)$/m)?.[1];
    expect(selector).toContain("github.event_name == 'workflow_dispatch' && inputs.component == 'citrate-node' && inputs.rev == '9a95422aded99bf86ad360a1f0a791e029313130'");
    const choose = text.indexOf("- name: Select the proposed node compiler");
    const install = text.indexOf("- name: The component's own toolchain");
    expect(choose).toBeGreaterThan(0);
    expect(install).toBeGreaterThan(choose);
    expect(text.slice(choose, install)).toContain("if: env.NODE_PROPOSAL == 'true'");
    expect(text.slice(choose, install)).toContain("build.toolchain = '1.101.0'");
    const build = text.slice(text.indexOf("- name: Build twice"));
    expect(build).toContain("build_cmd=(scripts/build-sidecar.sh");
    expect(build).toContain('CITRATE_COMPONENT_BUILD_ROOT="$RUNNER_TEMP/second-clean-node-root"');
    expect(build).toContain('grep -Fx "build tree: $CITRATE_COMPONENT_BUILD_ROOT/');
    expect(build).toContain("grep -F ' native-cc=1 '");
    expect(build).toMatch(/cmp out\/\.first-build "\$built"[\s\S]+mv out\/\.first-build/);
  });
  for (const wf of [".github/workflows/sidecar-pins.yml", ".github/workflows/release-windows.yml"]) {
    it(`${wf} installs build.toolchain before the build`, () => {
      const text = fs.readFileSync(path.join(repo, wf), "utf8");
      const install = text.indexOf("build.toolchain");
      expect(install, "reads the component's build.toolchain").toBeGreaterThan(-1);
      expect(text.slice(install, install + 1200)).toMatch(/rustup toolchain install "\$tc" --profile minimal --target "\$\{?(TARGET|TRIPLE)\}?"/);
      const step = text.indexOf("- name: The component's own toolchain");
      const build = text.indexOf("- name: Build", step);
      expect(step, "an install step").toBeGreaterThan(-1);
      expect(build, "the install step comes before the build step").toBeGreaterThan(step);
      // REVIEWER-2 on #1602 (run 47829692632 recorded a workflow default, not what built the bytes):
      // the build step reads the toolchain the build script used from its log, asks that rustc for
      // its version, fails on any mismatch with the declared one, and the provenance takes the
      // version rustc reported, never a workflow variable.
      const after = text.slice(build);
      expect(after).toMatch(/sed -n 's\/\^toolchain : \/\/p' "\$log"/);
      expect(after).toMatch(/RUSTUP_TOOLCHAIN="\$used" rustc -V/);
      expect(after).toMatch(/::error::.*built with toolchain/);
      expect(after).toMatch(/::error::.*declares toolchain/);
      const prov = after.slice(after.indexOf("toolchain=%s"));
      expect(prov.slice(0, 400)).toMatch(/"\$BUILT_RUSTC"/);
      expect(prov.slice(0, 400)).not.toMatch(/"\$RUST_TOOLCHAIN"/);
      expect(text.slice(step, build)).not.toMatch(/RUST_TOOLCHAIN=\$tc/);
      // The build's last log line is its result line (read with tail -1): nothing is appended to
      // the log before that read (run 47841590629 failed on exactly that).
      const read = after.indexOf('tail -1 "$log"');
      const append = after.indexOf('tee -a "$log"');
      expect(read).toBeGreaterThan(-1);
      expect(append === -1 || append > read).toBe(true);
    });
  }

  it("hermes-sidecar names a toolchain new enough for wasmtime 50", () => {
    const m = JSON.parse(fs.readFileSync(path.join(repo, "release/components.json"), "utf8"));
    const h = m.components.find((c) => c.id === "hermes-sidecar");
    const [maj, min] = String(h.build.toolchain).split(".").map(Number);
    expect(maj === 1 && min >= 97).toBe(true);
  });
});
