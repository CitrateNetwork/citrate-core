---
created: 2026-09-01
branch: grow/tri-platform-release
author: Claude Opus 4.8, directed by @SaulBuilds
status: active
---

# Building the citrate-core Linux light client

This is the runbook for producing the **Linux light client** (AppImage + `.deb`)
that the website serves at `citrate.ai/download/linux`. "Light" = the 4.7 GB Gemma
GGUF is **not** bundled; the app downloads it on first run (identical behaviour to
the Mac light DMG). See `RELEASE.md` for the Mac path and the shared release
contract; this doc covers only what differs on Linux.

The Linux packaging config is **`src-tauri/tauri.bundle-linux.conf.json`** — the
Linux twin of `tauri.bundle-lite.conf.json`. It declares the same eight sidecars
and the same resources as the Mac light build, minus the `.gguf`, and targets
`appimage` + `deb`.

## Golden rule (why this is not `npm run tauri build`)

`git clone && npm run tauri build` produces an app **with no node**, and a wrong
node **silently forks chain 40204**. Every build host must produce its own
sidecars from pinned source. The `citrate` node sidecar in particular is gated:
`scripts/build-sidecar.sh` refuses to build from a citrate-chain checkout that
predates the 2026-08-04 re-roll (`VALUE_TRANSFER_ACTIVATION_HEIGHT` and
`MERGE_DEPTH_ACTIVATION_HEIGHT` must both read `0`). Do not hand-copy a `citrate`
binary from anywhere. Read `BUILDING.md` §1 once before your first build.

**Binaries do not cross architectures.** Build the Linux artefacts on a Linux
x86_64 host (a clean Ubuntu 22.04 box or CI runner). The target triple is
`x86_64-unknown-linux-gnu`; every sidecar filename carries that suffix.

## 0. Host prerequisites (Ubuntu 22.04 / Debian 12)

```bash
sudo apt-get update && sudo apt-get install -y \
  build-essential curl wget file pkg-config libssl-dev \
  libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev \
  libayatana-appindicator3-dev

# Rust (pinned toolchain to match the Mac build)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
rustup target add x86_64-unknown-linux-gnu

# Node 20 + the repo deps
#   (nvm or your distro's node20; then:)
cd citrate-core && npm install
```

AppImage tooling (`linuxdeploy`, `appimagetool`) is fetched automatically by the
Tauri bundler; the host just needs `wget`/`file` and network access on first run.

## 1. Lay out the sibling source repos

Clone next to `citrate-core` (the scripts default to `../<repo>`):

```
work/
├── citrate-core            # this repo
├── citrate-chain           # → citrate node   (bin: citrate)
├── citrate-node-agent      # → node-agent
├── citrate-memories        # → mem-mcp   (b1e3cf10, staged from runtime-deps on x86_64: import-corpus, the store key file, the keyring KEK; features rocksdb,transformer)
├── citrate-comms           # → comms-member-daemon
├── citrate-cluster         # → cluster-daemon
└── citrate-agent-runtime   # → hermes (agent-sidecar)
```

Check out each at the SHA pinned in `citrate-federation/manifest.toml` (fail
closed — fetch the exact object, do not `git pull` a pin forward).

## 2. Build the eight sidecars for `x86_64-unknown-linux-gnu`

Every one is pinned in `release/components.json` (source rev, toolchain, build command, sha256
per target). The scripts build that rev, never the checkout's HEAD, and install only bytes whose
sha256 matches the pin. They default to the sibling source dir, so with the layout above you only
pass `--target`. Run each on the Linux host so it produces the Linux triple natively. The Linux pins
were recorded with `--print-digest` by these same scripts: x86_64 on `citrate-core-linux-build`,
aarch64 on the DGX. If a rebuild on this host does not reproduce them, the script stops; record the
new digests with `--print-digest` and pin them in a reviewed PR before building with them.
Build in the default build root (`~/.cache/citrate-components`; do not set
`CITRATE_COMPONENT_BUILD_ROOT`): the node and hermes embed build-root paths (vendored OpenSSL,
cranelift's generated sources), so they reproduce only in the root that recorded the pin.

**Exception (0.5.2): the citrate node ships as a fixed uploaded asset.** Its rebuild does not
reproduce byte for byte, even in the same build root (citrate-chain#427: a second clean build gives
different code, same strings). So the "a rebuild must reproduce the pin" rule does not apply to it.
The DGX lane builds the node once per Linux triple at the rev in `release/components.json`
(= `MIN_CHAIN_REV` in `scripts/build-sidecar.sh`), uploads those bytes, and posts their sha256 on
fed#331. The fixed-asset recipe (0.5.2): in a clean citrate-chain checkout of origin/main at
the pinned node rev (`git_dirty=false` in `citrate consensus --json`), rustc 1.96.0,
`CARGO_PROFILE_RELEASE_DEBUG=0 cargo build --release --locked -p citrate-node --bin citrate`
(x86_64 on `citrate-core-linux-build`, aarch64 on the DGX). Record the binary's
`consensus --json` fingerprint with the digest; it must equal the macOS build's for the same rev. That sha256 is the pin, and the release stages the uploaded asset after checking it, as
release.yml does for the macOS node. Do not rebuild the node on the release host and expect its
pin to match. Until the digests are posted, the node's Linux targets stay under `pending` in
`release/components.json`.

**Exception (0.6.0 to 0.6.4, hermes 6d2b5c7a): hermes x86_64 is a fixed uploaded asset too.** Its pin was
built on a GitHub-hosted ubuntu-22.04 runner (sidecar-pins.yml run 50451666582, rustc 1.98.1; owner decision
2026-11-29), and the bytes embed that runner's build root, so `build-hermes.sh` on this host does not
reproduce them and stops. Stage the uploaded bytes instead of building (the pin is the
`runtime_deps_asset` line in `src-tauri/runtime-deps.sha256`; fail closed on any mismatch):

```bash
A=hermes-x86_64-unknown-linux-gnu-6d2b5c7afa92-sha256-ae838268d6800987fd5a996c710acb40d4cd24ea8411c0533df916b4d4ff0dae
gh release download runtime-deps --repo CitrateNetwork/citrate-core --pattern "$A" --dir /tmp/rd
grep -E "  $A\$" src-tauri/runtime-deps.sha256 | (cd /tmp/rd && shasum -a 256 -c --strict)
install -m 755 "/tmp/rd/$A" src-tauri/binaries/hermes-x86_64-unknown-linux-gnu
```

**cluster-daemon 88056aae (L0-WP18d) is staged the same way.** Its x86_64 pin was built on the
same GitHub-hosted ubuntu-22.04 image (sidecar-pins.yml run 46409468919), so it embeds that runner's
build root too:

```bash
A=cluster-daemon-x86_64-unknown-linux-gnu-88056aae3ff5-sha256-b48c4dc65dadb808d590438fcfaaa1d474d44e2b9bbc6feb4b23a784df3d8265
gh release download runtime-deps --repo CitrateNetwork/citrate-core --pattern "$A" --dir /tmp/rd
grep -E "  $A\$" src-tauri/runtime-deps.sha256 | (cd /tmp/rd && shasum -a 256 -c --strict)
install -m 755 "/tmp/rd/$A" src-tauri/binaries/cluster-daemon-x86_64-unknown-linux-gnu
```

**node-agent 0148b013 (L0-WP18f) is staged the same way.** Its x86_64 pin was built on the same
GitHub-hosted ubuntu-22.04 image (sidecar-pins.yml run 48468481779), so it embeds that runner's build root:

```bash
A=node-agent-x86_64-unknown-linux-gnu-0148b013616d-sha256-7a132798de3eacb203788f30701f0ccc57abc83a6b1fb7b9ee789af55dc20c3a
gh release download runtime-deps --repo CitrateNetwork/citrate-core --pattern "$A" --dir /tmp/rd
grep -E "  $A\$" src-tauri/runtime-deps.sha256 | (cd /tmp/rd && shasum -a 256 -c --strict)
install -m 755 "/tmp/rd/$A" src-tauri/binaries/node-agent-x86_64-unknown-linux-gnu
```

**mem-mcp b1e3cf10 (L0-WP18, L9-WP15 part 1) is staged the same way.** Its x86_64 pin was built on the same
GitHub-hosted ubuntu-22.04 image (sidecar-pins.yml run 48269161259), so it embeds that runner's build root:

```bash
A=mem-mcp-x86_64-unknown-linux-gnu-b1e3cf10f353-sha256-f9b4eff662b004d44ba1b4926b36f90ba809a58baef3574fe8e3e5dec125a4f6
gh release download runtime-deps --repo CitrateNetwork/citrate-core --pattern "$A" --dir /tmp/rd
grep -E "  $A\$" src-tauri/runtime-deps.sha256 | (cd /tmp/rd && shasum -a 256 -c --strict)
install -m 755 "/tmp/rd/$A" src-tauri/binaries/mem-mcp-x86_64-unknown-linux-gnu
```

**comms-member-daemon 6386e571 (L0-WP18g; 250d1fc2 + the #97 release profile) is staged the same way.** Its x86_64 pin was built on the same
GitHub-hosted ubuntu-22.04 image (sidecar-pins.yml run 48484115887), so it embeds that runner's build root:

```bash
A=comms-member-daemon-x86_64-unknown-linux-gnu-6386e5710fae-sha256-9fa257d42deeeed74f4ea125ed985e4794ddc3e66146182ce361cdf96aa40e92
gh release download runtime-deps --repo CitrateNetwork/citrate-core --pattern "$A" --dir /tmp/rd
grep -E "  $A\$" src-tauri/runtime-deps.sha256 | (cd /tmp/rd && shasum -a 256 -c --strict)
install -m 755 "/tmp/rd/$A" src-tauri/binaries/comms-member-daemon-x86_64-unknown-linux-gnu
```

```bash
cd citrate-core
TRIPLE=x86_64-unknown-linux-gnu
scripts/build-sidecar.sh        --target "$TRIPLE"   # citrate node (gated; --chain to override dir)
# comms-member-daemon: staged from runtime-deps (the exception above), not built here
# cluster-daemon: staged from runtime-deps (the exception above), not built here
# hermes/agent-sidecar: staged from runtime-deps (the exception above), not built here
# node-agent: staged from runtime-deps (the exception above), not built here
# mem-mcp: staged from runtime-deps (the exception above), not built here
scripts/build-component.sh kubo       --target "$TRIPLE"   # upstream Kubo, archive + binary digests checked
```

Run these ON the Linux box (host == target): Hermes is pinned stripped, and only a host of the
target's OS can strip it.

**Reproducible components.** A component with `build.reproducible: true` in the manifest builds
with `SOURCE_DATE_EPOCH` set to the pinned commit's time, `TZ=UTC`, `LC_ALL=C`, and the build tree
and `CARGO_HOME` remapped to `/build` and `/cargo`, so its bytes do not depend on the build root or
the user. Before pinning one, check it with two clean builds in two build roots:

```bash
scripts/check-reproducible.sh citrate-node --target "$TRIPLE"   # exit 0 = same sha256 twice
```

The node needs a compiler whose LLVM includes llvm/llvm-project#188821: rustc 1.99.1 (LLVM
23.1.1) has it, while 1.96.0 (LLVM 22.1.2) and 1.98.1 (LLVM 22.1.8) do not. Without it, LLVM's
loop unroller orders PHI operands by heap address, so two builds of `halo2curves` can differ, and
the node's bytes with them. Set the
node's compiler with `build.toolchain` in the manifest.

The remaining four are plain `cargo build` / third-party binaries. Copy each with
the target-triple suffix into `src-tauri/binaries/` (provenance in
`src-tauri/binaries/README.md`):

```bash
TRIPLE=x86_64-unknown-linux-gnu
DEST=citrate-core/src-tauri/binaries

# node-agent — from citrate-node-agent
( cd ../citrate-node-agent && cargo build --release --bin node-agent )
cp ../citrate-node-agent/target/release/node-agent "$DEST/node-agent-$TRIPLE"

# mem-mcp — from citrate-memories @ 5aeda317 or later (import-corpus, store key file), rocksdb+transformer features
( cd ../citrate-memories && cargo build --release -p mem-mcp --bin mem-mcp --features rocksdb,transformer )
cp ../citrate-memories/target/release/mem-mcp "$DEST/mem-mcp-$TRIPLE"

# llama-server — llama.cpp Linux x64 build (match the version bundled on Mac;
#   see src-tauri/llama/ for the pinned LICENSE/sha256). Build from source or use
#   the official ggml-org/llama.cpp release for linux-x64, then:
cp /path/to/llama-server "$DEST/llama-server-$TRIPLE"

# ipfs — kubo daemon for linux-amd64 (dist.ipfs.tech), same major as the Mac bundle:
cp /path/to/kubo/ipfs "$DEST/ipfs-$TRIPLE"

chmod 755 "$DEST"/*-"$TRIPLE"
```

Sanity-check the set before packaging:

```bash
ls src-tauri/binaries/*-x86_64-unknown-linux-gnu    # expect 8 files
```

Missing any → `npx tauri build` fails honestly (the overlay validates every
`externalBin` path at packaging time). That is the intended behaviour, not a bug.

### Stage the Hermes resources (skills bundle, BGE embedding GGUF)

The Linux config bundles `skills-bundle/**/*` and `models/bge-base-en-v1.5-gguf/*` (the embedding
model Hermes ranks tools and skills with; `src-tauri/src/embed_serve.rs` pins its digest). Pull both
from `runtime-deps` into a scratch dir and verify them against the reviewed pins before staging,
exactly as `.github/workflows/release.yml` does:

```bash
DL="$(mktemp -d)"
for a in skills-bundle-35b4451bbd52.tar.gz bge-base-en-v1.5-f16.gguf; do
  gh release download runtime-deps -R CitrateNetwork/citrate-core -p "$a" -D "$DL" --clobber
done
scripts/ci/verify-runtime-deps.sh src-tauri/runtime-deps.sha256 "$DL" skills-bundle-35b4451bbd52.tar.gz bge-base-en-v1.5-f16.gguf
node scripts/stage-skills-bundle.mjs from-tarball "$DL/skills-bundle-35b4451bbd52.tar.gz" --out src-tauri/skills-bundle
mkdir -p src-tauri/models/bge-base-en-v1.5-gguf
cp "$DL/bge-base-en-v1.5-f16.gguf" src-tauri/models/bge-base-en-v1.5-gguf/
```

A missing GGUF fails `npx tauri build` (the resource glob matches nothing); do not drop the line
from the config to get a build, Hermes would ship without embedding retrieval.

## 2b. Stage the BGE embedder and the Hermes knowledge corpus (fails closed)

Every bundle overlay ships `knowledge-corpus/**/*`, and the committed
`src-tauri/knowledge-corpus/README.md` always matches that glob, so a build that skips this
step still packages, with a README-only corpus (first run: `skipped: no-bundle`). Stage the
pinned corpus against **this platform's** `mem-mcp`, then run the pre-bundle check; both refuse
anything that is not the pinned, verified corpus.

The `mem-mcp` built above must implement `import-corpus` and read its store key from the file
citrate-core names (citrate-memories `5aeda317` or later, features `rocksdb,transformer`); the
stager refuses one without `import-corpus`, and `node scripts/component-pins.mjs verify-bytes
mem-mcp <binary>` refuses one without the key file.

```bash
cd citrate-core
DL="$(mktemp -d)"
for a in bge-base-en-v1.5.tar.gz knowledge-corpus.tar.gz; do
  gh release download runtime-deps -p "$a" -D "$DL" -R CitrateNetwork/citrate-core
done
# digest check against the committed pins (same script release.yml runs)
scripts/ci/verify-runtime-deps.sh src-tauri/runtime-deps.sha256 "$DL" \
  bge-base-en-v1.5.tar.gz knowledge-corpus.tar.gz

# BGE embedder: the corpus vectors were made with exactly these weights
mkdir -p "$DL/bge" src-tauri/models/bge-base-en-v1.5
tar -xzf "$DL/bge-base-en-v1.5.tar.gz" -C "$DL/bge"
cp -R "$(dirname "$(find "$DL/bge" -name config.json | head -1)")"/. src-tauri/models/bge-base-en-v1.5/

node scripts/stage-knowledge-corpus.mjs "$DL/knowledge-corpus.tar.gz" \
  --bge-dir src-tauri/models/bge-base-en-v1.5 \
  --mem-mcp "src-tauri/binaries/mem-mcp-$TRIPLE"

# pre-bundle check: refuses README-only, a changed corpus, or one not from the pinned asset
node scripts/check-staged-corpus.mjs --pins src-tauri/runtime-deps.sha256
```

Run `check-staged-corpus.mjs` again immediately before `npx tauri build` if anything touched
`src-tauri/` in between.

## 3. Package the AppImage + deb

```bash
cd citrate-core
node scripts/check-staged-corpus.mjs --pins src-tauri/runtime-deps.sha256   # fails closed (step 2b)
# 0.5.4 release gate: every externalBin and resources glob of the Linux overlay is staged
# (non-README files, pinned digests where pins exist, skills-bundle/ against skills.lock).
node scripts/check-bundle.mjs staged --overlay src-tauri/tauri.bundle-linux.conf.json --target "$TRIPLE"
export XDG_CACHE_HOME="${XDG_CACHE_HOME:-$HOME/.cache/citrate-release}"
scripts/ci/pin-appimage-tools.sh prepare "${TRIPLE%%-*}" "$XDG_CACHE_HOME"
npx tauri build --config src-tauri/tauri.bundle-linux.conf.json
```

The AppImage helper preseed verifies pinned SHA-256 values and ELF or shell content before Tauri
can use its cache. An XML error response, changed upstream asset or missing helper stops the build.

The `.deb` depends on `libayatana-appindicator3-1` (L0-WP10f): close-to-tray is on by default in
0.6.0 (owner 2026-11-30, L3-WP16), and the tray loads that library at run time. The overlay names it
in `bundle.linux.deb.depends`, and Tauri also adds the tray library it finds through pkg-config on
the build host, so build with `libayatana-appindicator3-dev` (step 0), never the legacy
`libappindicator3-dev`: its `libappindicator3-1` is not in Debian 12+, and `check-bundle.mjs deb`
refuses a package that depends on it. The AppImage carries the library itself.

Then check what the build made, from the files only. The `.deb` is unpacked with `ar` and `tar`,
and the AppImage's squashfs with `unsquashfs` (`apt install squashfs-tools`) at the offset its ELF
header gives. Neither is run (never `--appimage-extract`). Each check needs every sidecar in
`usr/bin/` and every staged resource in `usr/lib/<productName>/` with the staged bytes, and the
`deb` check also reads the package's control `Depends` (every overlay entry present, no
`libappindicator3-1`); it fails closed:

```bash
node scripts/check-bundle.mjs deb      --deb      src-tauri/target/release/bundle/deb/*.deb           --overlay src-tauri/tauri.bundle-linux.conf.json --target "$TRIPLE"
node scripts/check-bundle.mjs appimage --appimage src-tauri/target/release/bundle/appimage/*.AppImage --overlay src-tauri/tauri.bundle-linux.conf.json --target "$TRIPLE"
```

Pending re-pin (0.5.4, Hermes lane HA): sherlock, unbroker and osint-investigation leave the bundled
skills, so a new `skills-bundle.tar.gz` and its pin in `src-tauri/runtime-deps.sha256` will land
together with the new `skills.lock`. The gate needs no change for that: it checks the staged
`skills-bundle/` against whatever `skills.lock` says, file for file, and counts nothing. Until the
new tarball and pin are both merged, staging refuses a mismatch either way (old tarball, new lock,
or the reverse), which is the intended fail-closed behaviour.

Artefacts land under `src-tauri/target/release/bundle/`:

```
bundle/appimage/citrate-core_0.1.0_amd64.AppImage
bundle/deb/citrate-core_0.1.0_amd64.deb
```

## 4. Rename to the release contract + verify

The website + updater expect stable, platform-tagged asset names (mirroring
`Citrate-Core-macos-arm64.dmg`):

```bash
V=0.1.0-alpha.1
cp bundle/appimage/citrate-core_0.1.0_amd64.AppImage  Citrate-Core-linux-x86_64.AppImage
cp bundle/deb/citrate-core_0.1.0_amd64.deb            Citrate-Core-linux-x86_64.deb
shasum -a 256 Citrate-Core-linux-x86_64.* > Citrate-Core-linux-x86_64.sha256
chmod +x Citrate-Core-linux-x86_64.AppImage
```

Smoke test on a **second, clean** Linux box (not the build host — that catches the
Mac liblzma-style "works only where it was built" class of bug):

```bash
./Citrate-Core-linux-x86_64.AppImage
```

Expect: app launches, Node view begins cold-sync from `rpc.citrate.ai`, and the
Models view shows the first-run "download model" state (no bundled GGUF). The
headless equivalent of the Mac cold-sync gate is the sidecar sync check — run the
node sidecar the way the app does (config + consensus env, `BUILDING.md` §2–3) and
confirm it climbs past height 2000 rather than wedging.

## 5. Publish

Attach both assets to the GitHub release `v0.1.0-alpha.1` alongside the Mac DMG:

```bash
gh release upload v0.1.0-alpha.1 \
  Citrate-Core-linux-x86_64.AppImage \
  Citrate-Core-linux-x86_64.deb \
  Citrate-Core-linux-x86_64.sha256
```

Then ping the DGX team in `docs/GROW_COORDINATION.md` to point
`citrate.ai/download/linux` → `releases/latest/download/Citrate-Core-linux-x86_64.AppImage`
(the `.deb` link can sit beside it for apt users). That closes the Linux half of
the tri-platform download contract.

## Linux aarch64 in CI (`release-linux-aarch64`)

Since 2026-11-08 the aarch64 packages are built by `.github/workflows/release.yml` on the
GitHub-hosted arm64 runner `ubuntu-24.04-arm` (owner decision 2026-11-08), not by hand on the DGX
(sold). x86_64 is unchanged: built on `citrate-core-linux-build` with the steps above.

**Why Ubuntu 24.04 and not 22.04-arm.** The x86_64 packages come from Ubuntu 22.04 (glibc 2.35).
The aarch64 bytes a release ships are the pinned ones, built on the DGX on Ubuntu 24.04 (glibc
2.39, GCC 13.3). They need glibc 2.39 whatever the runner, so building the app on 22.04-arm would
not lower the floor, and the dry run's rebuilds reproduce a 24.04 build only on 24.04. So the
aarch64 packages need glibc 2.39 or later (Ubuntu 24.04+, Debian 13+), as 0.5.1 and 0.5.2 did.
Lowering that floor to 2.35 means re-pinning every aarch64 sidecar from 22.04-arm builds, in a
reviewed PR.

**What the job does**, on a tag or a manual run, beside the macOS job:

1. The same gates as macOS: network profile (K6), skills bundle, corpus pre-bundle check, notices.
2. It stages the pinned aarch64 bytes from `runtime-deps`, verified against
   `src-tauri/runtime-deps.sha256` before anything is installed: the six cargo sidecars
   (`<bin>-aarch64-unknown-linux-gnu-<rev12>`) and `llama-server-aarch64-unknown-linux-gnu-b9438`.
   It stages Kubo through `build-component.sh kubo`. Their pins are `runtime_deps_asset` lines, as
   the macOS ones are. `component-pins.mjs check` fails CI if release.yml stops staging one of them.
3. The workflow runs `pin-appimage-tools.sh prepare aarch64` with a private runner cache before
   `npx tauri build --target aarch64-unknown-linux-gnu --config src-tauri/tauri.bundle-linux.conf.json`.
   The outputs are renamed to the contract names `Citrate-Core-linux-aarch64.AppImage` and `.deb`,
   with `SHA256SUMS-linux-aarch64`.
4. Release run only: `tauri signer sign` signs both with the updater key (repo secret). Then
   `node scripts/updater-feed.mjs fragment` writes `latest.linux-aarch64.json`, the `linux-aarch64`
   and `linux-aarch64-deb` entries with `url` under `downloads/updater/v<version>/` on the nyc3 CDN
   ([053-UPDATER.md](release/053-UPDATER.md) section 3).
5. Everything goes up as the workflow artifact `citrate-core-linux-aarch64-<tag>`, kept 2 days, never
   as a GitHub Release asset. This repository is public, and any logged-in GitHub user can download
   its workflow artifacts until they expire. The packages are the bytes that become public update
   files at the release, but before it they are early, so run the ceremony promptly after the tag. The release step copies the files to the CDN. It merges the fragment
   with the macOS and x86_64 ones (`updater-feed.mjs merge`) into the one `latest.json`.

**The aarch64 runtime-deps assets (0.5.9, 2026-11-24).** All seven pinned aarch64 sidecars are on
`runtime-deps`, each with a `.PROVENANCE.txt` record pinned beside it, uploaded under new names and
checked by download. `citrate` (68434069), `comms-member-daemon` (f6652a56) and `hermes` (aa12b10e) are
the first aarch64 builds of their revs, from the dry run below (run 45444734676). `node-agent`,
`mem-mcp`, `cluster-daemon` and `llama-server` keep their DGX pins: the runner's rebuilds of them do
not reproduce those bytes, so the uploaded bytes are the ones in the published v0.5.2
`Citrate-Core-linux-aarch64.deb`, each equal to its pin. To re-check one:

```bash
gh release download runtime-deps -R CitrateNetwork/citrate-core -p '<asset>' -p '<asset>.PROVENANCE.txt' -D rd
grep -E '  <asset>(\.PROVENANCE\.txt)?$' src-tauri/runtime-deps.sha256 | (cd rd && sha256sum -c --strict)
```

The exact node bytes are run on the arm64 runner with `cold-sync.yml` (`arch: aarch64`,
`node_asset: citrate-aarch64-unknown-linux-gnu-<rev12>`): it checks them against their pin, runs them
on the K6 profile, and requires the cut's consensus fingerprint.

**Dry run** (`dry_run: true`): the job builds the six sidecars at their pinned revs and llama.cpp
b9438 on the runner. The summary compares each digest with its pin, and the bytes are in the
artifact (`dry-run-sidecars/`, kept 2 days). Then it bundles unsigned, with no key and nothing published. When a
pin moves (a new node rev), this is how the first aarch64 build of that rev is made. Review it, pin
it, then upload it. If a component's aarch64 pin is owed, list it under `pending`; the check then
does not demand it of release.yml, and the Linux bundle build fails closed until it is pinned.

**Dry run of the pinned bytes** (`dry_run: true`, `dry_run_stage: pinned`, 2026-11-24; the default and
on the macOS job too since L0-WP21m, 2026-11-30): the aarch64 job stages the pinned runtime-deps
sidecars, checked against `src-tauri/runtime-deps.sha256`, exactly as a release run does, proves each
staged file is its pin (`component-pins.mjs verify-staged-digests`, fails closed), and bundles them
unsigned. `dry_run_stage: build` rebuilds them from source instead (a reproducibility probe). A rebuilt sidecar
that does not reproduce its pin, and the node, which never does, would otherwise put other bytes in
the packages. This is how the 0.5.9 aarch64 packages are made: the release has no GitHub release and
no tag, so the release Mac signs their update files with the updater key, as it does for Linux x86_64
(`scripts/release-local.sh` step 4), and the release ceremony adds them to the feed. The 0.5.9 packages
came from run 45475840309 (artifact `citrate-core-linux-aarch64-0.5.9-arm64-pinned-checked`, AppImage
`8d7e5bb3...`, .deb `b0927956...`), whose `check-bundle staged`, `deb` and `appimage` steps passed. Its
.deb holds every pinned sidecar byte for byte, and every file under `usr/lib/Citrate Core` equals the
0.5.9 x86_64 .deb's except `llama/llama-server` (the aarch64 build). Dispatch such a run from a
branch other than a pull request's head: the merge gate counts every check run on that commit, so a
cancelled macOS dry-run job fails it.

## Deferred (owner / infra gated)

- **Auto-update.** The Linux config ships `createUpdaterArtifacts: false`. Flip it
  to `true` — and add the `.sig`/`latest.json` publish step — only once
  `TAURI_SIGNING_PRIVATE_KEY` is provisioned (same key that gates the Mac
  updater). Until then Linux updates are manual re-download, like the Mac alpha.
- **`.deb` signing / apt repo.** Out of scope for the alpha; the AppImage is the
  primary Linux artefact.
- **Model CDN.** When the DGX model bucket is live, set `CITRATE_MODEL_URL` in the
  build env so first-run pulls from the Citrate mirror instead of Hugging Face.

## Troubleshooting — black screen / "took over the whole screen" on first launch

A Tauri app on Linux renders through **WebKitGTK**, and on many GPU/driver combos
(and on servers / VMs / remote desktops) its default compositing or DMABUF path
produces a **black window** — which on a bare/headless box can look like the app
"grabbed the whole screen." This is a WebKitGTK/environment issue, **not** an app
window-config problem: the window is a normal 1100×720 bordered window (no
fullscreen/kiosk/always-on-top — verified in `tauri.conf.json`). Fixes, in order:

```bash
# 1. The usual one-liner — disable WebKit compositing (fixes most black screens):
WEBKIT_DISABLE_COMPOSITING_MODE=1 ./Citrate-Core-linux-x86_64.AppImage
# 2. If still black, also disable the DMABUF renderer (newer WebKitGTK):
WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 ./Citrate-Core-linux-x86_64.AppImage
# 3. Software rendering as a last resort (slow, but proves it's a GPU-path issue):
LIBGL_ALWAYS_SOFTWARE=1 ./Citrate-Core-linux-x86_64.AppImage
```

Also confirm you're launching into a **real desktop session** (X11 or Wayland with
a compositor) — Citrate Core is a GUI app and cannot render on a headless server or
a plain SSH session without a display server. If a specific env var reliably fixes
it, we can bake it into the AppImage's `AppRun` wrapper so end users never see the
black screen; report which one worked (and the distro / GPU / driver) so we pin the
right default.

NB: none of the bundled **sidecars** touch the display — the node, ipfs, mem-mcp,
llama-server, and the comms/cluster/hermes daemons are all headless CLI processes.
A screen takeover is the WebView, not a sidecar.
