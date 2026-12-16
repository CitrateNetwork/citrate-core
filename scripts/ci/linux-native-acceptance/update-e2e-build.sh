#!/usr/bin/env bash
# update-e2e-build.sh — RC52 G8: build the two test AppImages the K1-L `update-e2e` scenario needs.
#
#   N    (--from-version, default 0.5.1): pins a THROWAWAY updater key and a loopback feed
#        (http://127.0.0.1:<port>/latest.json); built with the `updater-e2e` cargo feature, so it
#        checks, installs and restarts by itself at start-up when CITRATE_UPDATER_E2E is set.
#   N+1  (--to-version, default 0.5.2): the same build at the next version; its AppImage is signed
#        with the throwaway key (`tauri signer sign`, as the release signs its Linux artifacts)
#        and, for the negative case, with a second throwaway key.
# The app refuses to start without its bundled sidecars, so both builds bundle the sidecars of a
# published release package (--sidecars-from: the pinned, sha256-checked .deb K1-L fetches),
# copied into src-tauri/binaries/ (git-ignored) under this host's target triple. A sidecar the
# tree bundles but the pinned release does not carry (the agents #1713 added: goose-acp, codex,
# agent-node) comes from the tree's own pinned download instead (scripts/build-component.sh, whose
# bytes must match release/components.json), and only if its component is a `download` kind: a
# missing cargo-built or manual sidecar is refused, never built here.
#
# Both keys are generated here, into the output dir, and the private halves are deleted before the
# script exits. The release updater keys are never read: TAURI_SIGNING_* is cleared, and the
# shipping tauri.conf.json is not modified (the key and feed come from a --config overlay).
# Output (--out DIR): from.AppImage, to.AppImage, to.AppImage.sig, to.AppImage.other.sig,
# overlay-from.json, overlay-to.json, keys/{a,b}.key.pub, versions.
#
# Usage: scripts/ci/linux-native-acceptance/update-e2e-build.sh --out DIR --sidecars-from DEB
#          [--from-version V] [--to-version V] [--port P] [--overlay-only]
#        scripts/ci/linux-native-acceptance/update-e2e-build.sh --plan-sidecars DIR
#   --overlay-only   write the keys' public halves and the two overlays, build nothing (any OS)
#   --plan-sidecars  DIR is an extracted release package (usr/bin/...): print where each sidecar
#                    comes from ("release <name>" or "tree <name> <component id>") and stop;
#                    exit 1 if one has no source (any OS)
# Docs: docs/UPDATER_E2E.md. Runs in CI (.github/workflows/linux-native-acceptance.yml).
set -euo pipefail
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
OUT="" FROM_V=0.5.1 TO_V=0.5.2 PORT=18477 OVERLAY_ONLY=0 SIDECARS_DEB="" PLAN_DIR=""
# The sidecars the Linux release bundles (src-tauri/tauri.bundle-linux.conf.json externalBin).
SIDECARS="$(python3 -I -c 'import json,sys; print(" ".join(p.split("/")[-1] for p in json.load(open(sys.argv[1]))["bundle"]["externalBin"]))' \
  "$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)/src-tauri/tauri.bundle-linux.conf.json")"
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    --from-version) FROM_V="$2"; shift 2 ;;
    --to-version) TO_V="$2"; shift 2 ;;
    --port) PORT="$2"; shift 2 ;;
    --overlay-only) OVERLAY_ONLY=1; shift ;;
    --sidecars-from) SIDECARS_DEB="$2"; shift 2 ;;
    --plan-sidecars) PLAN_DIR="$2"; shift 2 ;;
    -h|--help) sed -n '2,34p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

# Where each sidecar comes from, given an extracted release package: "release <name>" when the
# package carries usr/bin/<name>; otherwise "tree <name> <id>" when release/components.json has a
# `download`-kind component whose external_bin is binaries/<name>. Anything else is an error.
plan_sidecars() { # extracted-dir
  python3 -I - "$1" "$ROOT/release/components.json" $SIDECARS <<'PY2'
import json, os, sys
root, comps, names = sys.argv[1], sys.argv[2], sys.argv[3:]
by_bin = {c.get("external_bin"): c for c in json.load(open(comps)).get("components", [])}
bad = 0
for n in names:
    if os.path.isfile(os.path.join(root, "usr", "bin", n)):
        print(f"release {n}")
        continue
    c = by_bin.get(f"binaries/{n}")
    if c and (c.get("build") or {}).get("kind") == "download":
        print(f"tree {n} {c['id']}")
        continue
    kind = (c.get("build") or {}).get("kind") if c else "no component"
    print(f"the pinned release has no usr/bin/{n}, and it is not a download component ({kind}); "
          "refusing to build it here", file=sys.stderr)
    bad = 1
sys.exit(bad)
PY2
}
if [ -n "$PLAN_DIR" ]; then plan_sidecars "$PLAN_DIR"; exit $?; fi

[ -n "$OUT" ] || { echo "--out DIR is required" >&2; exit 2; }
mkdir -p "$OUT/keys" && chmod 0700 "$OUT/keys"
OUT="$(cd "$OUT" && pwd)"
TAURI="$ROOT/node_modules/.bin/tauri"
[ -x "$TAURI" ] || { echo "missing $TAURI (run npm ci)" >&2; exit 2; }

# Throwaway keys. The password only exists in this process.
PW="$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')"
trap 'rm -f -- "$OUT/keys/a.key" "$OUT/keys/b.key"' EXIT
for k in a b; do
  "$TAURI" signer generate --ci -f -p "$PW" -w "$OUT/keys/$k.key" >/dev/null
done
PUB_A="$(tr -d '\n' <"$OUT/keys/a.key.pub")"
SHIPPING_PUB="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["plugins"]["updater"]["pubkey"])' \
  "$ROOT/src-tauri/tauri.conf.json")"
[ "$PUB_A" != "$SHIPPING_PUB" ] || { echo "generated key equals the release key; refusing" >&2; exit 2; }

overlay() { # version out
  python3 -I - "$1" "$PUB_A" "$PORT" "$SIDECARS" >"$2" <<'PY'
import json, sys
version, pub, port, sidecars = sys.argv[1:5]
print(json.dumps({
    "version": version,
    "plugins": {"updater": {
        "pubkey": pub,
        "endpoints": [f"http://127.0.0.1:{port}/latest.json"],
        # Plain http, only to the loopback feed inside the namespace. The shipping config never
        # carries this flag (tripwire: upgrade_updater_feed_tests).
        "dangerousInsecureTransportProtocol": True,
    }},
    "bundle": {"targets": ["appimage"], "createUpdaterArtifacts": False,
               "externalBin": [f"binaries/{n}" for n in sidecars.split()]},
}, indent=2))
PY
}
overlay "$FROM_V" "$OUT/overlay-from.json"
overlay "$TO_V" "$OUT/overlay-to.json"
printf 'from=%s\nto=%s\nport=%s\n' "$FROM_V" "$TO_V" "$PORT" >"$OUT/versions"
echo "overlays: $OUT/overlay-from.json $OUT/overlay-to.json (throwaway key $(base64 -d <<<"$PUB_A" | head -1 | awk '{print $NF}'))"
[ "$OVERLAY_ONLY" -eq 1 ] && exit 0

[ "$(uname -s)" = Linux ] || { echo "AppImages build on Linux only (use --overlay-only here)" >&2; exit 2; }
[ -f "$SIDECARS_DEB" ] || { echo "--sidecars-from DEB is required to build (the pinned release .deb)" >&2; exit 2; }
TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
SC_TMP="$(mktemp -d "$OUT/sidecars.XXXXXX")"
dpkg-deb -x "$SIDECARS_DEB" "$SC_TMP"
PLAN="$(plan_sidecars "$SC_TMP")" || { echo "$SIDECARS_DEB: no source for every sidecar (above)" >&2; exit 1; }
FROM_RELEASE="" FROM_TREE=""
while read -r src n id; do
  case "$src" in
    release) install -m 0755 "$SC_TMP/usr/bin/$n" "$ROOT/src-tauri/binaries/$n-$TRIPLE"
             FROM_RELEASE="$FROM_RELEASE $n" ;;
    tree)    "$ROOT/scripts/build-component.sh" "$id" --target "$TRIPLE" --out-dir "$ROOT/src-tauri/binaries"
             FROM_TREE="$FROM_TREE $n" ;;
  esac
done <<<"$PLAN"
rm -rf -- "${SC_TMP:?}"
echo "sidecars from $(dpkg-deb -f "$SIDECARS_DEB" Package Version | tr '\n' ' '):$FROM_RELEASE"
[ -z "$FROM_TREE" ] || echo "sidecars from the tree's pinned downloads (not in that release):$FROM_TREE"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export XDG_CACHE_HOME="${XDG_CACHE_HOME:-$OUT/tauri-cache}"
"$ROOT/scripts/ci/pin-appimage-tools.sh" prepare "${TRIPLE%%-*}" "$XDG_CACHE_HOME"
build() { # version overlay out
  local v="$1" conf="$2" out="$3" ai
  rm -rf -- "${TARGET_DIR:?}/release/bundle/appimage"
  (cd "$ROOT" && APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 "$TAURI" build --bundles appimage \
    --config "$conf" --features updater-e2e)
  ai="$(find "$TARGET_DIR/release/bundle/appimage" -maxdepth 1 -name "*_${v}_*.AppImage" | head -1)"
  [ -n "$ai" ] || { echo "no AppImage for $v under $TARGET_DIR/release/bundle/appimage" >&2; exit 1; }
  cp -- "$ai" "$out"
  echo "built $out ($v, sha256 $(sha256sum <"$out" | cut -c1-16))"
}
build "$FROM_V" "$OUT/overlay-from.json" "$OUT/from.AppImage"
build "$TO_V" "$OUT/overlay-to.json" "$OUT/to.AppImage"

# `tauri signer sign` writes <file>.sig: sign with B first and move that aside, then with A.
sign() { "$TAURI" signer sign -f "$OUT/keys/$1.key" -p "$PW" "$OUT/to.AppImage" >/dev/null; }
rm -f -- "$OUT/to.AppImage.sig"
sign b && mv -- "$OUT/to.AppImage.sig" "$OUT/to.AppImage.other.sig"
sign a
echo "signed to.AppImage with throwaway key A (and B for the other-key case); private keys removed on exit"
