#!/usr/bin/env bash
# Build the bundled whisper-server (planset v060 L5-WP11; lead decision Q3, 2026-11-30: it ships
# inside the app like llama-server, so voice input does not wait on the component key ceremony).
#
#   scripts/whisper-server-reference-build.sh --out DIR [--src DIR] [--print-digest]
#
# A REFERENCE recipe for L0, not yet a component build: release/components.json has no
# whisper-server row and scripts/build-component.sh has no cmake kind, so this is not named
# build-*.sh (component-pins requires those to delegate to build-component.sh). L0 folds it into
# build-component.sh (a cmake kind) or records it as a `manual` build like llama.cpp.
#
# Source: ggml-org/whisper.cpp at the pinned tag and commit below (MIT). The script clones it (or
# uses --src, which must be a clean checkout of exactly that commit), builds only the
# `whisper-server` target, statically (no ggml dylib tree to carry), and writes to DIR:
#   whisper-server[.exe]         the stripped binary
#   LICENSE-whisper.cpp.txt      upstream's licence
#   whisper-server.sha256        the binary's sha256
#
# Reproducible recipe (REPRO_BUILDS_0.6.0.md, the C/C++ half of the cargo recipe):
# SOURCE_DATE_EPOCH = the pinned commit's time, TZ=UTC, LC_ALL=C, the source and build trees
# remapped out of the binary (-ffile-prefix-map), GGML_NATIVE=OFF (the build host's CPU never
# picks the instruction set), no OpenMP, curl, SDL or ffmpeg, and a fixed CPU tier per target:
#   x86_64 Linux / Windows : AVX2 + FMA + F16C (x86-64-v3)
#   aarch64 Linux          : armv8.2-a + dotprod
#   aarch64 macOS          : Metal with the shader library embedded, deployment target 13.3
# Build Linux x86_64 on the glibc 2.35 floor (Ubuntu 22.04, as the other Linux pins); libstdc++
# and libgcc are linked statically, so the binary needs only glibc.
set -euo pipefail

TAG="v1.9.6"
REV="96ec4d9823e9d0211944172da35f9f29134af990"
REPO="https://github.com/ggml-org/whisper.cpp.git"

out="" src="" print_digest=0
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    --src) src="$2"; shift 2 ;;
    --print-digest) print_digest=1; shift ;;
    *) echo "usage: $0 --out DIR [--src DIR] [--print-digest]" >&2; exit 2 ;;
  esac
done
[ -n "$out" ] || { echo "error: --out DIR is required" >&2; exit 2; }

work="$(mktemp -d "${TMPDIR:-/tmp}/whisper-build.XXXXXX")"
trap 'rm -rf "$work"' EXIT
if [ -z "$src" ]; then
  src="$work/whisper.cpp"
  git clone --quiet --no-checkout "$REPO" "$src"
  git -C "$src" checkout --quiet "$REV"
fi
src="$(cd "$src" && pwd)"
head="$(git -C "$src" rev-parse HEAD)"
[ "$head" = "$REV" ] || { echo "error: $src is at $head, the pin is $REV ($TAG)" >&2; exit 1; }
[ -z "$(git -C "$src" status --porcelain --untracked-files=no)" ] || {
  echo "error: $src has local changes" >&2; exit 1; }

export SOURCE_DATE_EPOCH="$(git -C "$src" log -1 --format=%ct "$REV")"
export TZ=UTC LC_ALL=C
build="$work/build"
map="-ffile-prefix-map=$src=/whisper.cpp -ffile-prefix-map=$build=/build"

os="$(uname -s)" arch="$(uname -m)"
flags=(
  -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF
  -DWHISPER_BUILD_EXAMPLES=ON -DWHISPER_BUILD_SERVER=ON -DWHISPER_BUILD_TESTS=OFF
  -DWHISPER_CURL=OFF -DWHISPER_SDL2=OFF -DWHISPER_FFMPEG=OFF
  -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF -DGGML_CCACHE=OFF
)
ldflags=""
case "$os/$arch" in
  Linux/x86_64)
    flags+=(-DGGML_AVX=ON -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON)
    ldflags="-static-libstdc++ -static-libgcc" ;;
  Linux/aarch64)
    flags+=(-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod)
    ldflags="-static-libstdc++ -static-libgcc" ;;
  Darwin/arm64)
    flags+=(-DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON -DCMAKE_OSX_DEPLOYMENT_TARGET=13.3) ;;
  MINGW*/x86_64|MSYS*/x86_64)
    flags+=(-DGGML_AVX=ON -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON) ;;
  *) echo "error: no whisper-server recipe for $os/$arch" >&2; exit 1 ;;
esac

cmake -S "$src" -B "$build" "${flags[@]}" \
  -DCMAKE_C_FLAGS="$map" -DCMAKE_CXX_FLAGS="$map" \
  -DCMAKE_EXE_LINKER_FLAGS="$ldflags" >"$work/configure.log"
jobs="$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)"
cmake --build "$build" --config Release --target whisper-server -j "$jobs" >"$work/build.log"

exe=""
case "$os" in MINGW*|MSYS*) exe=".exe" ;; esac
bin="$(find "$build" -type f -name "whisper-server$exe" -perm -u+x | head -1)"
[ -n "$bin" ] || { echo "error: no whisper-server in $build" >&2; tail -20 "$work/build.log" >&2; exit 1; }

mkdir -p "$out"
cp "$bin" "$out/whisper-server$exe"
case "$os" in
  Darwin) strip -x "$out/whisper-server$exe" ;;
  *) strip --strip-unneeded "$out/whisper-server$exe" ;;
esac
cp "$src/LICENSE" "$out/LICENSE-whisper.cpp.txt"
if command -v sha256sum >/dev/null; then sum=(sha256sum); else sum=(shasum -a 256); fi
digest="$("${sum[@]}" "$out/whisper-server$exe" | cut -d' ' -f1)"
echo "$digest  whisper-server$exe" >"$out/whisper-server.sha256"
if [ "$print_digest" = 1 ]; then echo "$digest"; fi
