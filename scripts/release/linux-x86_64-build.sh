#!/usr/bin/env bash
# Citrate Core Linux x86_64 release build (L0-WP24c): AppImage + .deb from the commit checked out
# here, with only pinned sidecar bytes, on citrate-core-linux-build (Ubuntu 22.04, glibc 2.35: the
# floor every shipped Linux x86_64 build has had). Replaces the host-only recipes
# (/root/rel059/linux-build-059.sh, /root/swarm/release-qa/linux-x86_64-qa.sh) with a reviewed file.
#
# Not signed and not published: release-local.sh on the release Mac signs the update files. Never
# launches the built app (check-bundle reads the files only). Needs no GitHub credentials: the
# operator downloads the runtime-deps assets on the Mac with the GitHub CLI, copies them to --rdeps,
# and puts the builder-recorded inline-pinned sidecars in --inputs. `--plan` prints that list.
#
# Usage (from a clean checkout of the release commit):
#   scripts/release/linux-x86_64-build.sh --plan
#   scripts/release/linux-x86_64-build.sh --rdeps DIR --inputs DIR --out DIR \
#       [--profile NAME] [--expect-version V] [--stage-only] [--work DIR]
#
#   --profile         must equal the active network profile (refused otherwise); default: the active one
#   --expect-version  must equal src-tauri/tauri.conf.json (refused otherwise)
#   --stage-only      stop after every staging gate (no tauri build): a quick dry run of the inputs
#   --work            scratch dir for the cargo target and extracted models (default: <out>/../work)
#
# Version, profile, sidecars and toolchain all come from the repo (tauri.conf.json, profiles.json,
# release/components.json); nothing release-specific is typed here.
set -euo pipefail

die() { echo "linux-x86_64-build: $*" >&2; exit 1; }
here="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$here/../.." && pwd)"
cd "$ROOT"
PLAN=(node scripts/release/linux-x86_64-plan.mjs)
TRIPLE=x86_64-unknown-linux-gnu

RDEPS="" INPUTS="" OUT="" WANT_PROFILE="" WANT_VERSION="" STAGE_ONLY=0 WORK="" PLAN_ONLY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --plan) PLAN_ONLY=1; shift ;;
    --rdeps) RDEPS="$(cd "$2" && pwd)"; shift 2 ;;
    --inputs) INPUTS="$(cd "$2" && pwd)"; shift 2 ;;
    --out) mkdir -p "$2"; OUT="$(cd "$2" && pwd)"; shift 2 ;;
    --profile) WANT_PROFILE="$2"; shift 2 ;;
    --expect-version) WANT_VERSION="$2"; shift 2 ;;
    --stage-only) STAGE_ONLY=1; shift ;;
    --work) mkdir -p "$2"; WORK="$(cd "$2" && pwd)"; shift 2 ;;
    *) die "unknown argument $1 (see the header for usage)" ;;
  esac
done

command -v node >/dev/null || die "node is required (22 or newer)"
NODE_MAJOR="$(node -p 'process.versions.node.split(".")[0]')"
[ "$NODE_MAJOR" -ge 22 ] || die "node $NODE_MAJOR found; 22 or newer is required (prepend its bin dir to PATH)"

if [ "$PLAN_ONLY" = 1 ]; then
  echo "version $("${PLAN[@]}" version)"
  echo "profile $("${PLAN[@]}" profile)"
  "${PLAN[@]}" staging
  exit 0
fi
[ -n "$RDEPS" ] && [ -n "$INPUTS" ] && [ -n "$OUT" ] || die "--rdeps, --inputs and --out are required"

# The host floor: a newer glibc would raise the minimum every Linux x86_64 install needs.
GLIBC="$(ldd --version 2>/dev/null | head -1 | grep -oE '[0-9]+\.[0-9]+$' || true)"
[ "$GLIBC" = "2.35" ] || die "glibc '$GLIBC' on this host; the Linux x86_64 release is built on glibc 2.35 (citrate-core-linux-build)"

[ -z "$(git status --porcelain --untracked-files=no)" ] || die "the checkout has local changes; build only a clean commit"
REV="$(git rev-parse HEAD)"
V="$("${PLAN[@]}" version)"
[ -z "$WANT_VERSION" ] || [ "$WANT_VERSION" = "$V" ] || die "--expect-version $WANT_VERSION is not the tauri.conf.json version $V"
PROFILE="$("${PLAN[@]}" profile ${WANT_PROFILE:+--want "$WANT_PROFILE"})"
RUST="$(node scripts/component-pins.mjs field - toolchain.rust)"
command -v rustup >/dev/null || { [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"; }
rustup run "$RUST" rustc --version >/dev/null 2>&1 || die "rust $RUST (release/components.json toolchain.rust) is not installed: rustup toolchain install $RUST"
export RUSTUP_TOOLCHAIN="$RUST"
echo "linux-x86_64-build: $REV version $V profile $PROFILE rust $RUST glibc $GLIBC"

# 1. Inputs first, before anything is installed or built (fails closed, names every gap).
"${PLAN[@]}" check --rdeps "$RDEPS" --inputs "$INPUTS"

npm ci --no-audit --no-fund >/dev/null
scripts/check-network-profile.sh --release --require-active "$PROFILE"

# 2. Data assets: skills bundle, BGE models, knowledge corpus (digests verified again here).
mapfile -t DATA < <("${PLAN[@]}" staging | awk '$1 == "data" { print $2 }')
scripts/ci/verify-runtime-deps.sh src-tauri/runtime-deps.sha256 "$RDEPS" "${DATA[@]}"
SKILLS="$(printf '%s\n' "${DATA[@]}" | grep '^skills-bundle-')"
node scripts/stage-skills-bundle.mjs from-tarball "$RDEPS/$SKILLS" --out src-tauri/skills-bundle

# 3. Sidecars: every one from its pin (runtime-deps asset, builder-recorded input, or the engine).
mkdir -p src-tauri/binaries src-tauri/llama src-tauri/models
rm -f src-tauri/binaries/*-"$TRIPLE" src-tauri/binaries/*-"$TRIPLE".provenance
while read -r kind id bin ref; do
  case "$kind" in
    asset|input) install -m 755 "$("${PLAN[@]}" resolve "$id" --rdeps "$RDEPS" --inputs "$INPUTS")" "src-tauri/binaries/$bin-$TRIPLE" ;;
    engine) scripts/build-component.sh "$id" --target "$TRIPLE" ;;
    data) ;;
    *) die "unknown staging row: $kind $id" ;;
  esac
done < <("${PLAN[@]}" staging)
install -m 755 "src-tauri/binaries/llama-server-$TRIPLE" src-tauri/llama/llama-server
# ACP-061: codex-acp's entry (a bundle resource), from its pinned npm tarball; the preload is checked.
node scripts/stage-agent-resources.mjs
install -m 644 src-tauri/licenses/llama.cpp-vendored.LICENSE src-tauri/llama/LICENSE

# Absolute paths only: tauri resolves CARGO_TARGET_DIR from src-tauri/, this script from the repo root.
[ -n "$WORK" ] || { mkdir -p "$(dirname "$OUT")/work"; WORK="$(cd "$(dirname "$OUT")/work" && pwd)"; }
rm -rf "$WORK/bge-extract" && mkdir -p "$WORK/bge-extract" src-tauri/models/bge-base-en-v1.5
tar -xzf "$RDEPS/bge-base-en-v1.5.tar.gz" -C "$WORK/bge-extract"
BGE_CFG="$(find "$WORK/bge-extract" -name config.json | head -1)"
[ -n "$BGE_CFG" ] || die "bge-base-en-v1.5.tar.gz has no config.json"
cp -R "$(dirname "$BGE_CFG")"/. src-tauri/models/bge-base-en-v1.5/
for f in config.json tokenizer.json model.safetensors; do test -s "src-tauri/models/bge-base-en-v1.5/$f" || die "BGE model lacks $f"; done
mkdir -p src-tauri/models/bge-base-en-v1.5-gguf
cp "$RDEPS/bge-base-en-v1.5-f16.gguf" src-tauri/models/bge-base-en-v1.5-gguf/

# 4. Staging gates (the same ones release.yml runs for macOS and Linux aarch64).
node scripts/component-pins.mjs verify-staged src-tauri/binaries "$TRIPLE"
node scripts/component-pins.mjs verify-staged-digests src-tauri/binaries "$TRIPLE"
node scripts/stage-knowledge-corpus.mjs "$RDEPS/knowledge-corpus.tar.gz" \
  --bge-dir src-tauri/models/bge-base-en-v1.5 --mem-mcp "src-tauri/binaries/mem-mcp-$TRIPLE"
node scripts/check-staged-corpus.mjs --pins src-tauri/runtime-deps.sha256
node scripts/third-party-notices.mjs check
node scripts/licence-inventory.mjs --require-notices
node scripts/check-bundle.mjs staged --overlay src-tauri/tauri.bundle-linux.conf.json --target "$TRIPLE"
mkdir -p "$OUT"
(cd src-tauri/binaries && sha256sum ./*-"$TRIPLE" | sed 's#  \./#  #') > "$OUT/STAGED-SIDECARS-linux-x86_64.sha256"
if [ "$STAGE_ONLY" = 1 ]; then
  cat "$OUT/STAGED-SIDECARS-linux-x86_64.sha256"
  echo "STAGE-OK (--stage-only: no tauri build)"
  exit 0
fi

# 5. Build, check the packages, write the outputs.
export CARGO_TARGET_DIR="$WORK/target"
B="$CARGO_TARGET_DIR/$TRIPLE/release/bundle"
rm -rf "$B/appimage" "$B/deb"
APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 npx tauri build --target "$TRIPLE" --config src-tauri/tauri.bundle-linux.conf.json -- --locked
ai=( "$B"/appimage/*_"$V"_*.AppImage ); deb=( "$B"/deb/*_"$V"_*.deb )
[ "${#ai[@]}" = 1 ] && [ -f "${ai[0]}" ] && [ "${#deb[@]}" = 1 ] && [ -f "${deb[0]}" ] || die "expected one AppImage and one .deb for $V"
# The AppImage step sets RUNPATH on every ELF in usr/bin, which breaks a static-pie sidecar (0.6.1
# RC1: Codex). Put each static sidecar back as staged, then run its --version from the image.
node scripts/release/appimage-restore-static.mjs --appimage "${ai[0]}" --overlay src-tauri/tauri.bundle-linux.conf.json --target "$TRIPLE" --smoke
node scripts/check-bundle.mjs deb --deb "${deb[0]}" --overlay src-tauri/tauri.bundle-linux.conf.json --target "$TRIPLE"
node scripts/check-bundle.mjs appimage --appimage "${ai[0]}" --overlay src-tauri/tauri.bundle-linux.conf.json --target "$TRIPLE"
cp "${ai[0]}" "$OUT/Citrate-Core-linux-x86_64.AppImage"
cp "${deb[0]}" "$OUT/Citrate-Core-linux-x86_64.deb"
chmod +x "$OUT/Citrate-Core-linux-x86_64.AppImage"
(cd "$OUT" && sha256sum Citrate-Core-linux-x86_64.AppImage Citrate-Core-linux-x86_64.deb > SHA256SUMS-linux-x86_64)
{
  echo "citrate-core commit: $REV"
  echo "version: $V"
  echo "network profile: $PROFILE"
  echo "rust: $(rustc --version)"
  echo "node: $(node --version)"
  echo "host: $(. /etc/os-release && echo "$PRETTY_NAME"), glibc $GLIBC, $(uname -m)"
  echo "built: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "sidecars (pin kind, id, staged file):"
  "${PLAN[@]}" staging | awk '$1 != "data" { print "  " $1 " " $2 " " $4 }'
  echo "staged sidecar digests: STAGED-SIDECARS-linux-x86_64.sha256"
  echo "packages: SHA256SUMS-linux-x86_64"
} > "$OUT/PROVENANCE-linux-x86_64.txt"
cat "$OUT/SHA256SUMS-linux-x86_64"
echo "OUT=$OUT"
echo BUILD-OK
