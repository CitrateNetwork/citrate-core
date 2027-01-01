#!/usr/bin/env bash
# build-component.sh — build (or fetch) one bundled component at its pin and install it only if
# the bytes match the pinned sha256.
#
# The pins live in release/components.json (see scripts/component-pins.mjs): source repo, exact
# rev, Rust toolchain, cargo package/bin/features/env, and the sha256 a release may ship for each
# target. This script is the only place a bundled component is built or downloaded; the
# per-component scripts (build-sidecar.sh, build-comms-daemon.sh, build-cluster-daemon.sh,
# build-hermes.sh) delegate here, and `node scripts/component-pins.mjs check` fails CI if one of
# them builds or downloads on its own.
#
# Usage:
#   scripts/build-component.sh <id> [--checkout <dir>] [--target <triple>] [--out-dir <dir>] [--print-digest]
#
#   <id>            a component id from release/components.json (citrate-node, node-agent, mem-mcp,
#                   comms-member-daemon, cluster-daemon, hermes-sidecar, kubo)
#   --checkout      the local git checkout to take the pinned commit from (default: the sibling
#                   ../<source.checkout>). Only its object store is used: the build runs in a fresh
#                   tree at the pinned rev, never in the checkout's own working tree.
#   --target        target triple (default: the host's)
#   --out-dir       install directory (default: src-tauri/binaries); the file is <name>-<triple>
#   --print-digest  build, print "<id> <triple> <sha256> <path>" and install nothing. Use it to
#                   propose a new pin (a reviewed PR to release/components.json or
#                   src-tauri/runtime-deps.sha256).
#
# Fails closed: a component with no pin for the target, a rev the checkout does not have, a
# modified build tree, a non-portable macOS binary, a download whose archive digest differs, or
# built bytes whose sha256 differs from the pin all exit 1 and install nothing.
#
# Reproducibility: a cargo build runs in $CITRATE_COMPONENT_BUILD_ROOT/<id>-<rev12>/{src,target}
# (default ~/.cache/citrate-components) with the pinned toolchain and --locked. On macOS a
# build path can change the Mach-O UUID. The native Rust 1.101.0 ARM node removes this prefix
# during linking. macOS pins still come from the release Mac's builds. Builders
# for other targets (the DGX for Linux) record their own pins with --print-digest.
#
# A component with `build.reproducible: true` builds with SOURCE_DATE_EPOCH set to the pinned
# commit's time, TZ=UTC, LC_ALL=C, and RUSTFLAGS that remap the build tree to /build and
# CARGO_HOME to /cargo (any RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS from the caller are dropped), so
# its bytes do not depend on the build root, the user or the clock. `build.toolchain`, if set,
# overrides the manifest's toolchain for that component. scripts/check-reproducible.sh builds a
# component twice in two build roots and compares the digests.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PINS=(node "$REPO_ROOT/scripts/component-pins.mjs")

die() { echo "ERROR: $*" >&2; exit 1; }

ID="${1:-}"
[ -n "$ID" ] && [ "${ID#-}" = "$ID" ] || die "usage: build-component.sh <id> [--checkout <dir>] [--target <triple>] [--out-dir <dir>] [--print-digest]"
shift
CHECKOUT=""; TARGET=""; OUT_DIR=""; PRINT=0
while [ $# -gt 0 ]; do
  case "$1" in
    --checkout) CHECKOUT="$2"; shift 2 ;;
    --target) TARGET="$2"; shift 2 ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    --print-digest) PRINT=1; shift ;;
    -h|--help) sed -n '2,41p' "$0"; exit 0 ;;
    *) die "unknown arg: $1" ;;
  esac
done

field() { "${PINS[@]}" field "$ID" "$1"; }
field_or_empty() { "${PINS[@]}" field "$ID" "$1" 2>/dev/null || true; }

# L0-WP24j: extract one pinned member of a .zip download (Kubo on Windows), only ever called after
# the archive's sha256 matched its pin. unzip when the host has it; else Python's zipfile (python3,
# or python as on a Windows runner; a candidate counts only if it really imports zipfile, so the
# Windows Store python3 stub is skipped); else bsdtar. With none of them it fails closed. The
# GitHub windows-2022 image 20261207.648 has no unzip in Git Bash. The member's bytes are checked
# against their own pin afterwards whichever tool extracted them.
extract_zip() { # archive member dest
  local archive="$1" member="$2" dest="$3" py=""
  if command -v unzip >/dev/null 2>&1; then
    echo "zip: unzip"
    unzip -q "$archive" "$member" -d "$dest"
    return
  fi
  for cand in python3 python; do
    if command -v "$cand" >/dev/null 2>&1 && "$cand" -c "import zipfile" >/dev/null 2>&1; then py="$cand"; break; fi
  done
  if [ -n "$py" ]; then
    echo "zip: python ($py zipfile)"
    local a="$archive" d="$dest"
    if command -v cygpath >/dev/null 2>&1; then a="$(cygpath -m "$archive")"; d="$(cygpath -m "$dest")"; fi
    "$py" -c 'import sys, zipfile
a, m, d = sys.argv[1:4]
with zipfile.ZipFile(a) as z:
    z.extract(z.getinfo(m), d)
' "$a" "$member" "$d" || die "archive has no $member (or it could not be extracted)"
    return
  fi
  if command -v bsdtar >/dev/null 2>&1; then
    echo "zip: bsdtar"
    bsdtar -xf "$archive" -C "$dest" "$member"
    return
  fi
  die "no zip extractor (unzip, python3/python with zipfile, or bsdtar) on PATH for $archive; nothing installed"
}

command -v node >/dev/null || die "node not found (needed to read release/components.json)"
KIND="$(field build.kind)"
BIN_NAME="$(basename "$(field external_bin)")"
if [ -z "$TARGET" ]; then
  command -v rustc >/dev/null && TARGET="$(rustc -vV | awk '/^host:/{print $2}')"
fi
[ -n "$TARGET" ] || die "could not determine the target triple; pass --target"
EXT=""; case "$TARGET" in *-windows-*) EXT=".exe" ;; esac
[ -n "$OUT_DIR" ] || OUT_DIR="$REPO_ROOT/src-tauri/binaries"
OUT="$OUT_DIR/${BIN_NAME}-${TARGET}${EXT}"
BUILD_ROOT="${CITRATE_COMPONENT_BUILD_ROOT:-$HOME/.cache/citrate-components}"

# Resolve the pin BEFORE building, so a target with no pin fails in seconds, not after a build.
PIN=""
if [ "$PRINT" -eq 0 ]; then
  PIN="$("${PINS[@]}" digest "$ID" "$TARGET")" || die "no pin for $ID on $TARGET in release/components.json; build with --print-digest and pin the result in a reviewed PR"
fi

# shasum where it exists (macOS, most Linux); sha256sum otherwise (some minimal images). Same digest.
if command -v shasum >/dev/null 2>&1; then
  sha256_of() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
  sha256_of() { sha256sum "$1" | cut -d' ' -f1; }
fi

case "$KIND" in
  cargo)
    REPO="$(field source.repo)"
    # The rev for this target: source.target_revs[<target>] when the component names one, else source.rev.
    REV="$("${PINS[@]}" rev "$ID" "$TARGET")"
    [[ "$REV" =~ ^[0-9a-f]{40}$ ]] || die "$ID: pinned rev is not a full commit: $REV"
    TOOLCHAIN="$(field_or_empty build.toolchain)"
    [ -n "$TOOLCHAIN" ] && [ "$TOOLCHAIN" != "undefined" ] || TOOLCHAIN="$("${PINS[@]}" field - toolchain.rust)"
    REPRODUCIBLE="$(field_or_empty build.reproducible)"
    PKG="$(field build.package)"; CARGO_BIN="$(field build.bin)"
    FEATURES="$(field_or_empty build.features)"
    STRIP="$(field_or_empty build.strip)"
    [ -n "$CHECKOUT" ] || CHECKOUT="$(cd "$REPO_ROOT/.." && pwd)/$(field source.checkout)"
    command -v cargo >/dev/null || die "cargo not found"
    git -C "$CHECKOUT" rev-parse --git-dir >/dev/null 2>&1 || die "$CHECKOUT is not a git checkout of $REPO (use --checkout <dir>)"
    if ! git -C "$CHECKOUT" cat-file -e "${REV}^{commit}" 2>/dev/null; then
      git -C "$CHECKOUT" fetch --quiet origin 2>/dev/null || true
      git -C "$CHECKOUT" cat-file -e "${REV}^{commit}" 2>/dev/null \
        || die "$CHECKOUT does not have the pinned commit $REV of $REPO (git -C \"$CHECKOUT\" fetch origin)"
    fi
    # The pinned rev must contain every rev the app requires of this source (`requires`).
    "${PINS[@]}" requires "$ID" --checkout "$CHECKOUT" || die "$ID: the pinned rev lacks code this app requires; nothing built"
    W="$BUILD_ROOT/${ID}-${REV:0:12}"
    SRC="$W/src"
    if [ -d "$SRC" ]; then
      [ "$(git -C "$SRC" rev-parse HEAD 2>/dev/null)" = "$REV" ] || die "build tree $SRC is not at $REV; remove $W and re-run"
      [ -z "$(git -C "$SRC" status --porcelain 2>/dev/null)" ] || die "build tree $SRC has local changes; remove $W and re-run"
    else
      mkdir -p "$W"
      git clone --quiet --shared --no-checkout "$CHECKOUT" "$SRC"
      git -C "$SRC" checkout --quiet --detach "$REV"
    fi
    echo "component : $ID ($REPO@$REV)"
    echo "toolchain : $TOOLCHAIN"
    echo "target    : $TARGET"
    echo "build tree: $W"
    # With --target, cargo applies RUSTFLAGS to the target only, never to build scripts and proc
    # macros (host artifacts), so a reproducible build's --remap-path-prefix would miss them and
    # their build-root paths leak into the binary (the node's halo2curves proc-macro deps). For the
    # host's own triple a reproducible build therefore runs without --target (same triple, output
    # in target/release); a cross build keeps --target. CITRATE_BUILD_HOST_TRIPLE overrides the
    # host triple the pinned toolchain's rustc reports (tests).
    # (Decided after the reproducible environment below: only when no target-specific rustflags
    # from build.env are kept, since without --target they would reach the host artifacts too,
    # e.g. the Windows +crt-static on proc macros.)
    HOST_TRIPLE="${CITRATE_BUILD_HOST_TRIPLE:-$(RUSTUP_TOOLCHAIN="$TOOLCHAIN" rustc -vV 2>/dev/null | awk '/^host:/{print $2}')}"
    TDIR="$TARGET"
    ARGS=(build --release --locked -p "$PKG" --bin "$CARGO_BIN" --target "$TARGET")
    [ -n "$FEATURES" ] && ARGS+=(--features "${FEATURES// /,}")
    ENV_ARGS=()
    while IFS= read -r kv; do [ -n "$kv" ] && ENV_ARGS+=("$kv"); done < <(field_or_empty build.env)
    echo "▶ cargo ${ARGS[*]}${ENV_ARGS[*]:+  (env ${ENV_ARGS[*]})}"
    REPRO_ENV=()
    if [ "$REPRODUCIBLE" = "true" ]; then
      # RUSTFLAGS outranks cargo's target.<triple>.rustflags, so the target's own flags from
      # build.env (CARGO_TARGET_<TRIPLE>_RUSTFLAGS, e.g. the Windows node's +crt-static) or a
      # build.env RUSTFLAGS would be dropped silently. Carry them into the RUSTFLAGS set here.
      TVAR="CARGO_TARGET_$(printf '%s' "$TARGET" | tr 'a-z.-' 'A-Z__')_RUSTFLAGS"
      KEEP=""
      for kv in ${ENV_ARGS[@]+"${ENV_ARGS[@]}"}; do
        case "${kv%%=*}" in
          RUSTFLAGS|"$TVAR") KEEP="${KEEP:+$KEEP }${kv#*=}" ;;
        esac
      done
      # Paths as rustc sees them: cargo passes the target dir as given and source paths from the
      # (physical) working directory, so remap both spellings of the build tree when they differ.
      CH="${CARGO_HOME:-$HOME/.cargo}"
      [ -d "$CH" ] && CH="$(cd "$CH" && pwd -P)"
      RF="${KEEP:+$KEEP }--remap-path-prefix=$W=/build"
      WP="$(cd "$W" && pwd -P)"
      [ "$WP" != "$W" ] && RF="$RF --remap-path-prefix=$WP=/build"
      RF="$RF --remap-path-prefix=$CH=/cargo"
      # C and C++ (OpenSSL from openssl-src, zlib, blst, RocksDB: the cc crate reads CFLAGS and
      # CXXFLAGS) get the same two maps, appended to the caller's flags, so their objects do not
      # embed the build root either (LQ-WP08j; gcc >= 8 and clang both take -ffile-prefix-map).
      CM="-ffile-prefix-map=$W=/build"
      [ "$WP" != "$W" ] && CM="$CM -ffile-prefix-map=$WP=/build"
      CM="$CM -ffile-prefix-map=$CH=/cargo"
      SDE="$(git -C "$SRC" log -1 --format=%ct "$REV")"
      # The node links a vendored version record that serializes CFLAGS.
      # Keep inherited CFLAGS intact. Only the native compiler sees our maps.
      USE_NATIVE_CC=0
      MSVC_NODE=0
      case "$ID:$TARGET" in
        citrate-node:x86_64-pc-windows-msvc)
          if [ "$HOST_TRIPLE" = "$TARGET" ] && [ "$TOOLCHAIN" = 1.101.0 ]; then
            # Request deterministic PE metadata at link time. Keep / and drive
            # path syntax away from MSYS argument translation in linker flags.
            MSVC_NODE=1
            RF="$RF -Clink-arg=-Brepro -Clink-arg=-PDBALTPATH:%_PDB%"
            if command -v cygpath >/dev/null; then
              RF="$RF --remap-path-prefix=$(cygpath -w "$W")=/build --remap-path-prefix=$(cygpath -w "$CH")=/cargo"
            fi
          fi ;;
        citrate-node:aarch64-unknown-linux-gnu|citrate-node:x86_64-unknown-linux-gnu|\
        citrate-node:aarch64-apple-darwin|citrate-node:x86_64-apple-darwin)
          # Retain the released build recipe until the node compiler pin changes.
          if [ "$HOST_TRIPLE" = "$TARGET" ] && [ "$TOOLCHAIN" = 1.101.0 ]; then USE_NATIVE_CC=1; fi ;;
      esac
      # macOS computes the UUID before Rust removes the object debug map.
      # Pass only a stable flag to Cargo. The final linker sees the physical prefix.
      if [ "$USE_NATIVE_CC" = 1 ] && [ "$TARGET" = aarch64-apple-darwin ]; then
        [ -z "$KEEP" ] && [ -z "${CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER+x}" ] ||
          die "native Mac ARM node: conflicting flags or linker override"
        for kv in ${ENV_ARGS[@]+"${ENV_ARGS[@]}"}; do
          case "${kv%%=*}" in
            CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER|CITRATE_LINK_CC)
              die "native Mac ARM node: build.env overrides linker selection" ;;
          esac
        done
        RF="$RF -Clink-arg=-Wl,-reproducible"
      fi
      REPRO_ENV=(TZ=UTC LC_ALL=C SOURCE_DATE_EPOCH="$SDE" RUSTFLAGS="$RF")
      # cl.exe cannot use the GCC path switches. Vendored OpenSSL can record
      # those literal flags (including temporary roots) in the final binary.
      if [ "$MSVC_NODE" = 0 ]; then
        REPRO_ENV+=("CXXFLAGS=${CXXFLAGS:+$CXXFLAGS }$CM")
      else
        CM="none (native MSVC)"
      fi
      if [ "$USE_NATIVE_CC" = 1 ]; then
        CC_DIR="$REPO_ROOT/scripts/native-cc"
        [ -x "$CC_DIR/citrate-cc" ] || die "missing native C remap launcher"
        for key in "CC_$TARGET" "CC_${TARGET//-/_}" HOST_CC; do
          if printenv "$key" >/dev/null; then
            die "native node: $key overrides the reproducible C launcher. Select one compiler with CC"
          fi
        done
        for kv in ${ENV_ARGS[@]+"${ENV_ARGS[@]}"}; do
          case "${kv%%=*}" in
            CC|CC_*|HOST_CC|PATH|CITRATE_NATIVE_CC|CITRATE_MAP_*)
              die "native node: build.env overrides compiler selection" ;;
          esac
        done
        # Resolve the executable before changing PATH. CC is never shell input.
        REAL_CC="$(type -P -- "${CC:-cc}")" || die "native node: CC must name one executable"
        [[ "$REAL_CC" = /* && -f "$REAL_CC" && -x "$REAL_CC" &&
           ! "$REAL_CC" -ef "$CC_DIR/citrate-cc" ]] || die "invalid or recursive native compiler"
        if [ "$TARGET" = aarch64-apple-darwin ]; then
          # Rust uses the cc driver for linking even when cc-rs has a custom CC.
          LINK_CC="$(type -P cc)" || die "native Mac ARM node: cc not found"
          [[ -x "$CC_DIR/citrate-link" && "$LINK_CC" = /* && -f "$LINK_CC" && -x "$LINK_CC" &&
             ! "$LINK_CC" -ef "$CC_DIR/citrate-link" && ! "$LINK_CC" -ef "$CC_DIR/citrate-cc" &&
             ! "$REAL_CC" -ef "$CC_DIR/citrate-link" ]] || die "invalid or recursive Mac ARM linker"
          REPRO_ENV+=(CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=citrate-link "CITRATE_LINK_CC=$LINK_CC")
        fi
        REPRO_ENV+=("PATH=$CC_DIR:$PATH" CC=citrate-cc "CITRATE_NATIVE_CC=$REAL_CC"
          "CITRATE_MAP_W=$W" "CITRATE_MAP_WP=$WP" "CITRATE_MAP_CH=$CH")
      elif [ "$MSVC_NODE" = 0 ]; then
        REPRO_ENV+=("CFLAGS=${CFLAGS:+$CFLAGS }$CM")
      fi
      echo "reproducible: SOURCE_DATE_EPOCH=$SDE TZ=UTC LC_ALL=C RUSTFLAGS=$RF native-cc=$USE_NATIVE_CC C/C++ maps=$CM"
      if [ -z "$KEEP" ] && [ -n "$HOST_TRIPLE" ] && [ "$HOST_TRIPLE" = "$TARGET" ]; then
        NOT=()
        skip=0
        for a in "${ARGS[@]}"; do
          if [ "$skip" = 1 ]; then skip=0; continue; fi
          if [ "$a" = "--target" ]; then skip=1; continue; fi
          NOT+=("$a")
        done
        ARGS=("${NOT[@]}")
        TDIR=""
        echo "reproducible: host triple $TARGET, built without --target so build scripts and proc macros get the remaps"
      fi
    fi
    ( cd "$SRC" && env ${REPRO_ENV[@]+-u CARGO_ENCODED_RUSTFLAGS} ${ENV_ARGS[@]+"${ENV_ARGS[@]}"} ${REPRO_ENV[@]+"${REPRO_ENV[@]}"} RUSTUP_TOOLCHAIN="$TOOLCHAIN" CARGO_TARGET_DIR="$W/target" CARGO_INCREMENTAL=0 cargo "${ARGS[@]}" )
    BUILT="$W/target${TDIR:+/$TDIR}/release/${CARGO_BIN}${EXT}"
    [ -f "$BUILT" ] || die "the build produced no binary at $BUILT"
    mkdir -p "$W/out"
    STAGE="$W/out/${BIN_NAME}-${TARGET}${EXT}"
    rm -f "$STAGE"; cp "$BUILT" "$STAGE"; chmod 755 "$STAGE"
    if [ "$STRIP" = "true" ]; then
      case "$TARGET" in *-apple-darwin) TOS=Darwin ;; *-linux-*) TOS=Linux ;; *-pc-windows-msvc) TOS=msvc ;; *) TOS=other ;; esac
      if [ "$TOS" = msvc ]; then
        # An MSVC PE file has no symbol table to strip: link.exe writes the symbols to a separate
        # .pdb next to it, which is never staged. The staged .exe is already what strip -x leaves.
        echo "✓ strip: nothing to do for $TARGET (symbols are in the .pdb, which is not staged)"
      else
        [ "$TOS" = "$(uname -s)" ] || die "$ID is pinned stripped, and $TARGET binaries can only be stripped on a $TOS host"
        command -v strip >/dev/null || die "strip not found"
        strip -x "$STAGE"
        echo "✓ strip -x"
      fi
    fi
    PROV_SRC="$REPO@$REV toolchain=$TOOLCHAIN${FEATURES:+ features=${FEATURES// /,}}"
    ;;
  download)
    VERSION="$(field source.version)"
    URL="$(field "artifacts.$TARGET.url")" || die "no download pinned for $ID on $TARGET"
    ARCHIVE_SHA="$(field "artifacts.$TARGET.archive_sha256")"
    MEMBER="$(field "artifacts.$TARGET.member")"
    W="$BUILD_ROOT/${ID}-${VERSION}-${TARGET}"
    rm -rf "$W"; mkdir -p "$W/x"
    echo "component : $ID $VERSION ($URL)"
    command -v curl >/dev/null || die "curl not found"
    curl -fsSL --retry 3 -o "$W/archive" "$URL" || die "download failed: $URL"
    got="$(sha256_of "$W/archive")"
    [ "$got" = "$ARCHIVE_SHA" ] || die "archive digest mismatch for $URL: got $got, pinned $ARCHIVE_SHA. Nothing installed."
    case "$URL" in
      *.zip) extract_zip "$W/archive" "$MEMBER" "$W/x" ;;
      *) tar -xzf "$W/archive" -C "$W/x" "$MEMBER" ;;
    esac
    STAGE="$W/x/$MEMBER"
    [ -f "$STAGE" ] || die "archive has no $MEMBER"
    chmod 755 "$STAGE"
    PROV_SRC="$(field source.repo)@$VERSION archive_sha256=$ARCHIVE_SHA"
    ;;
  manual)
    die "$ID is built by hand ($(field build.doc)); stage it from the pinned runtime-deps asset"
    ;;
  *) die "$ID: unknown build kind '$KIND'" ;;
esac

# Portability (macOS): a sidecar that links anything outside /System and /usr/lib runs only on the
# build host (the liblzma class: a Homebrew dylib, refused under hardened runtime).
if [ "$KIND" = "cargo" ]; then
  case "$TARGET" in *-apple-darwin)
    if command -v otool >/dev/null; then
      LEAKS="$(otool -L "$STAGE" | tail -n +2 | grep -vE '^\s+(/System/|/usr/lib/)' || true)"
      [ -z "$LEAKS" ] || die "$ID links dylibs that do not exist on a member's Mac:
$LEAKS"
    fi ;;
  esac
fi

# The bytes must carry every `requires` marker (fails closed on a build of an older source).
"${PINS[@]}" verify-bytes "$ID" "$STAGE" || die "$ID: the built bytes lack an interface this app requires. Nothing installed."

DIGEST="$(sha256_of "$STAGE")"
if [ "$PRINT" -eq 1 ]; then
  echo "$ID $TARGET $DIGEST $STAGE"
  exit 0
fi
if [ "$DIGEST" != "$PIN" ]; then
  die "digest mismatch for $ID on $TARGET: built $DIGEST, pinned $PIN. Nothing installed.
If the change is intended, re-pin it in a reviewed PR (--print-digest)."
fi

mkdir -p "$OUT_DIR"
tmp="$OUT.tmp.$$"
cp "$STAGE" "$tmp" && chmod 755 "$tmp" && mv -f "$tmp" "$OUT"
printf '%s  %s  %s  sha256=%s  verified=pin  %s\n' "$TARGET" "$ID" "$PROV_SRC" "$DIGEST" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$OUT.provenance"
echo "✓ installed $OUT"
echo "  sha256 $DIGEST (matches the pin)"
