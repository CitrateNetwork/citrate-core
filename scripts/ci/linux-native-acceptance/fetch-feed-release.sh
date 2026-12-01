#!/usr/bin/env bash
# created: 2026-11-30 | branch: feat/v60-l0-wp21d-acceptance-feed-update | author: Larry Klosowski (Claude Opus 5.5, RUNTIME-PROOF lane for LQ-WP15)
# status: active
#
# fetch-feed-release.sh — LQ-WP15 2/2: download the Linux packages members run TODAY (the release the
# live updater feed serves, 0.5.9 at the time of writing) as the "from" side of the branch-build
# update scenario. Those packages are on the CDN, not on a GitHub release; this follows the live
# feed (pins.txt pins the same release as "to", with committed signatures), and each one must carry
# the release updater key's signature:
#
#   1. read the feed at its plain URL (no cache-buster; the CDN caches it, which is fine for a read)
#   2. for linux-<arch>-deb and linux-<arch>: the URL must be the feed's own
#      https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/v<version>/Citrate-Core-linux-<arch>.<kind>
#   3. download it, then `minisign -V` it against the updater public key pinned in
#      src-tauri/tauri.conf.json (plugins.updater.pubkey) with the feed's signature; the signed
#      trusted comment must name the same file. Any mismatch deletes the file and fails.
#
# Usage: scripts/ci/linux-native-acceptance/fetch-feed-release.sh <aarch64|x86_64> OUT_DIR
# Output: OUT_DIR/from.deb, OUT_DIR/from.AppImage, OUT_DIR/from-version (the feed's version).
# Env: K1L_FEED_URL (default the production feed; a test may point it at a local file:// feed).
set -euo pipefail

ARCH="${1:-}" OUT="${2:-}"
case "$ARCH" in aarch64|x86_64) ;; *) echo "usage: $0 <aarch64|x86_64> OUT_DIR" >&2; exit 2 ;; esac
[ -n "$OUT" ] || { echo "usage: $0 <aarch64|x86_64> OUT_DIR" >&2; exit 2; }
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
FEED="${K1L_FEED_URL:-https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/latest.json}"
CDN="https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater"
command -v minisign >/dev/null || { echo "minisign is required (apt-get install minisign)" >&2; exit 2; }
mkdir -p "$OUT"

curl -fsSL --retry 3 -o "$OUT/latest.json" "$FEED"
VERSION="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$OUT/latest.json")"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "feed version '$VERSION' is not x.y.z" >&2; exit 1; }
# The updater's public key, as the app pins it (base64 of the minisign public key file).
python3 -I -c 'import base64,json,sys; sys.stdout.write(base64.b64decode(json.load(open(sys.argv[1]))["plugins"]["updater"]["pubkey"]).decode())' \
  "$ROOT/src-tauri/tauri.conf.json" >"$OUT/updater.pub"

for kind in deb AppImage; do
  plat="linux-$ARCH"; [ "$kind" = deb ] && plat="linux-$ARCH-deb"
  name="Citrate-Core-linux-$ARCH.$kind"
  url="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["platforms"][sys.argv[2]]["url"])' "$OUT/latest.json" "$plat")"
  [ "$url" = "$CDN/v$VERSION/$name" ] || { echo "feed entry $plat is $url, not $CDN/v$VERSION/$name" >&2; exit 1; }
  python3 -I -c 'import base64,json,sys; sys.stdout.write(base64.b64decode(json.load(open(sys.argv[1]))["platforms"][sys.argv[2]]["signature"]).decode())' \
    "$OUT/latest.json" "$plat" >"$OUT/from.$kind.minisig"
  echo "fetch $VERSION $plat"
  curl -fsSL --retry 3 -o "$OUT/from.$kind.part" "$url"
  if ! minisign -Vq -p "$OUT/updater.pub" -m "$OUT/from.$kind.part" -x "$OUT/from.$kind.minisig"; then
    rm -f -- "$OUT/from.$kind.part"; echo "$name: the feed's signature does not verify against the pinned updater key" >&2; exit 1
  fi
  grep -q "^trusted comment: .*file:$name\$" "$OUT/from.$kind.minisig" ||
    { rm -f -- "$OUT/from.$kind.part"; echo "$name: the signed trusted comment names another file" >&2; exit 1; }
  mv -- "$OUT/from.$kind.part" "$OUT/from.$kind"
  echo "  $name $VERSION: signature verifies (pinned updater key), sha256 $(sha256sum <"$OUT/from.$kind" | cut -c1-16)"
done
echo "$VERSION" >"$OUT/from-version"
