#!/usr/bin/env bash
# created: 2026-11-30 | branch: feat/v60-l0-wp10e-mic-entitlement
# author: Larry Klosowski (L0 lane, L0-REQ-1 part 2; Claude Opus 5.5)
# status: active
#
# The sidecars of a signed Citrate Core.app hold no entitlement. Tauri 2.11 signs every externalBin
# with bundle.macOS.entitlements (tauri-bundler macos/app.rs + sign.rs: one file for every sign
# target), so after `tauri build` hermes, the node and llama-server would hold the app's microphone
# entitlement (src-tauri/entitlements.plist, L5-WP11). The release path runs this after the build and
# before notarizing:
#
#   macos-sidecar-entitlements.sh resign <App.app> <identity | -> <overlay.conf.json>
#       re-sign each externalBin of the overlay in Contents/MacOS with src-tauri/entitlements-sidecar.plist
#       (hardened runtime; agent-node with entitlements-node.plist, allow-jit only, ACP-061), then
#       re-seal the app (never --deep) with the overlay's entitlements file
#   macos-sidecar-entitlements.sh check <App.app> <overlay.conf.json>
#       deep strict verify; Contents/MacOS holds the main executable and exactly the overlay's
#       externalBins; the app's entitlement keys equal the overlay's file, each sidecar's equal
#       entitlements-sidecar.plist (none), every binary has the hardened runtime. Exit 1 on any miss.
#   macos-sidecar-entitlements.sh dmg-replace <dmg> <App.app> <identity | ->
#       put the re-signed (notarized, stapled) app into Tauri's DMG in place of the one it holds,
#       keeping the DMG's layout, and sign the DMG again (not for ad hoc, as Tauri)
#
# Identity "-" is an ad hoc signature (dry runs and the acceptance self-test), without --timestamp.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SIDECAR_ENT="$ROOT/src-tauri/entitlements-sidecar.plist"
# ACP-061: the one sidecar that needs an entitlement. agent-node is the pinned Node that runs the
# bundled codex-acp; V8 compiles at run time, and under the hardened runtime that needs allow-jit
# (MAP_JIT). --jitless is not an option: it also removes WebAssembly, which Node's fetch needs.
# Nothing else: no unsigned executable memory, no library-validation or dyld exceptions.
JIT_SIDECARS="agent-node"
JIT_ENT="$ROOT/src-tauri/entitlements-node.plist"
sidecar_ent() { if printf '%s\n' $JIT_SIDECARS | grep -xF "$1" >/dev/null; then echo "$JIT_ENT"; else echo "$SIDECAR_ENT"; fi; }
MIC="com.apple.security.device.audio-input"
die() { echo "macos-sidecar-entitlements: $*" >&2; exit 2; }
conf_field() { node -e '
  const c = require(require("path").resolve(process.argv[1])); const m = (c.bundle && c.bundle.macOS) || {};
  if (process.argv[2] === "entitlements") process.stdout.write(m.entitlements || "");
  else for (const b of (c.bundle && c.bundle.externalBin) || []) console.log(b.split("/").pop());' "$1" "$2"; }
app_ent() { local e; e="$(conf_field "$1" entitlements)"; [ -z "$e" ] || echo "$ROOT/src-tauri/$e"; }
main_exe() { /usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$1/Contents/Info.plist"; }
plist_keys() { { grep -o '<key>[^<]*</key>' "$1" || true; } | sed 's/<[^>]*>//g' | LC_ALL=C sort; }
signed_keys() { { codesign -d --entitlements - --xml "$1" 2>/dev/null || true; } | { grep -o '<key>[^<]*</key>' || true; } | sed 's/<[^>]*>//g' | LC_ALL=C sort; }
sign() { # <identity> <entitlements file or ""> <path>
  local args=(--force --options runtime)
  [ "$1" = - ] || args+=(--timestamp)
  [ -z "$2" ] || args+=(--entitlements "$2")
  codesign "${args[@]}" --sign "$1" "$3"
}
oneline() { tr '\n' ' ' | sed 's/ $//'; }

cmd="${1:-}"
case "$cmd" in
  resign)
    [ $# = 4 ] || die "usage: resign <App.app> <identity | -> <overlay.conf.json>"
    app="$2"; id="$3"; conf="$4"
    [ -d "$app/Contents/MacOS" ] || die "$app is not an app bundle"
    n=0
    for b in $(conf_field "$conf" bins); do
      [ -f "$app/Contents/MacOS/$b" ] || die "externalBin $b of $conf is not in $app/Contents/MacOS"
      sign "$id" "$(sidecar_ent "$b")" "$app/Contents/MacOS/$b"
      n=$((n + 1))
    done
    [ "$n" -gt 0 ] || die "$conf lists no externalBin"
    sign "$id" "$(app_ent "$conf")" "$app"
    codesign --verify --strict --deep "$app"
    echo "re-signed $n sidecars with entitlements-sidecar.plist (${JIT_SIDECARS} with entitlements-node.plist); sealed $(main_exe "$app") with $(basename "$(app_ent "$conf")" 2>/dev/null || echo none)"
    ;;
  check)
    [ $# = 3 ] || die "usage: check <App.app> <overlay.conf.json>"
    app="$2"; conf="$3"
    exe="$(main_exe "$app")"
    bins="$(conf_field "$conf" bins)"
    ent="$(app_ent "$conf")"
    want_app="$( [ -z "$ent" ] || plist_keys "$ent")"
    want_side="$(plist_keys "$SIDECAR_ENT")"
    fail=0
    no() { echo "FAIL $*"; fail=1; }
    codesign --verify --strict --deep "$app" || no "deep strict verify of $app"
    for b in $bins; do [ -f "$app/Contents/MacOS/$b" ] || no "$b: externalBin of $conf missing from Contents/MacOS"; done
    for f in "$app"/Contents/MacOS/*; do
      b="$(basename "$f")"
      if [ "$b" = "$exe" ]; then want="$want_app"
      elif printf '%s\n' "$bins" | grep -xF "$b" >/dev/null; then want="$(plist_keys "$(sidecar_ent "$b")")"
      else no "$b: not the main executable and not an externalBin of $conf"; continue
      fi
      got="$(signed_keys "$f")"
      before="$fail"; fail=0
      [ "$got" = "$want" ] || no "$b: entitlements [$(printf '%s' "$got" | oneline)], want [$(printf '%s' "$want" | oneline)]"
      [ "$b" = "$exe" ] || ! printf '%s\n' "$got" | grep -xF "$MIC" >/dev/null || no "$b: a sidecar holds $MIC"
      cd_line="$(codesign -d --verbose=2 "$f" 2>&1 | grep '^CodeDirectory ' || true)" # no grep -q: pipefail + SIGPIPE
      case "$cd_line" in *flags=*runtime*) ;; *) no "$b: no hardened runtime" ;; esac
      [ "$fail" = 1 ] || echo "ok   $b [$(printf '%s' "$got" | oneline)]"
      [ "$before" = 0 ] || fail=1
    done
    exit "$fail"
    ;;
  dmg-replace)
    [ $# = 4 ] || die "usage: dmg-replace <dmg> <App.app> <identity | ->"
    dmg="$2"; app="$3"; id="$4"; name="$(basename "$app")"
    w="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/dmg-replace.XXXXXX")"
    trap 'hdiutil detach -quiet -force "$w/m" 2>/dev/null || true; rm -rf "$w"' EXIT
    hdiutil convert -quiet "$dmg" -format UDSP -o "$w/rw"
    hdiutil attach -quiet -nobrowse -noverify -noautoopen -mountpoint "$w/m" "$w/rw.sparseimage"
    [ -d "$w/m/$name" ] || die "$dmg holds no $name"
    rm -rf "$w/m/$name"
    ditto "$app" "$w/m/$name"
    hdiutil detach -quiet "$w/m"
    rm -f "$dmg"
    hdiutil convert -quiet "$w/rw.sparseimage" -format UDZO -imagekey zlib-level=9 -o "$dmg"
    [ "$id" = - ] || codesign --force --timestamp --sign "$id" "$dmg"
    echo "replaced $name in $(basename "$dmg")"
    ;;
  *) die "usage: resign <App.app> <identity | -> <overlay> | check <App.app> <overlay> | dmg-replace <dmg> <App.app> <identity | ->" ;;
esac
