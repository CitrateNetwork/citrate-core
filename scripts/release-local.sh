#!/usr/bin/env bash
# created: 2026-11-11 | branch: feat/053-release-local
# author: Larry Klosowski (MAC lane, CORE-053; Claude Opus 5.5)
# status: active (owner decision 2026-11-11: 0.5.3 is built, signed and notarized on the release Mac)
#
# The local release of Citrate Core on the release Mac, end to end:
#
#   build -> codesign (Developer ID) -> notarize -> staple -> update files -> tauri signer sign
#   -> latest.json (darwin-aarch64 and linux-<arch>(+deb) for each --linux-arches) -> SHA256SUMS
#   -> gh release create
#
# Owner decision 2026-11-11: the update files are hosted on the GitHub release itself, and
# latest.json points at those assets (no CDN ACL change). 0.5.2 reads the CDN feed first, gets 403,
# and falls back to `releases/latest/download/latest.json` (tauri-plugin-updater 2.10.1 skips a
# non-2xx endpoint), so the release must be the repository's latest, non-prerelease release.
#
# macOS only: it runs on the release Mac (codesign, notarytool, the Keychain, BSD `date -r`) under
# /bin/bash 3.2, so it must stay bash-3.2 safe under `set -u` (no bare "${empty[@]}" expansions;
# every array it expands is either never empty or guarded as ${a[@]+"${a[@]}"}).
#
# Never launches the built app (not even --version: it starts the full app against the owner's own
# data) and runs no install test.
#
# Usage:
#   scripts/release-local.sh --version <x.y.z> --linux-dir <dir> --out <dir> [--windows-dir <dir>] [--publish]
#       --windows-dir (L0-WP23): a directory with Citrate-Core-windows-x86_64-setup.exe (the NSIS
#       installer of release-windows.yml, renamed); it is signed with the updater key like the Linux
#       files and the feed gains windows-x86_64. Without it the feed has no Windows entry.
#       The real release. <x.y.z> must equal src-tauri/tauri.conf.json's version; the tag is v<x.y.z>.
#       Without --publish it stops after the dist folder is built and verified. With --publish it
#       creates the GitHub release v<x.y.z> as a draft, verifies every asset by sha256, only then
#       publishes it as latest, and checks every feed URL anonymously.
#   scripts/release-local.sh --rehearsal --version <x.y.z> --app <path.app> --linux-dir <dir>
#       --out <dir> [--publish] [--cleanup]
#       A rehearsal of every step after the build with an app you give it (it is codesigned here):
#       notarized and stapled for real, signed with the real updater key, published only as a DRAFT
#       PRERELEASE under the tag rehearsal-<x.y.z>, which can never be "latest". --cleanup deletes
#       that draft afterwards.
#   --target <commit>   the commit the release points at (default HEAD); GitHub must have it.
#   --linux-arches <list>   the Linux arches shipped, comma separated (default x86_64,aarch64). An arch
#                       left out is not in latest.json, so its installs are offered no update.
#   --policy-min <x.y.z>   0.5.4 forced update (owner 2026-11-14, docs/release/054-FORCED-UPDATE.md):
#                       write the signed update policy "this version or later" (issuedAt = this
#                       release's time), sign it with the updater key exactly as the update files
#                       are signed, verify it against the pinned key, and embed it in latest.json
#                       as citrate.updatePolicy. Needs RELEASE_NOTES with the [critical] marker
#                       (0.5.3 and older read only that). The minimum may not exceed --version.
#   scripts/release-local.sh --check-args ...   validate the arguments and stop (tests).
#   scripts/release-local.sh --feed-check <latest.json> <origin url> <cdn url> <cdn origin host> <key>
#                       the feed's CDN step alone (tests; L0-WP22): flush the feed key through doctl
#                       and check the CDN copy, or, when doctl is not authorized, check the origin
#                       copy and print the plain-URL re-check (never a query string).
#
# The Linux update files (Citrate-Core-linux-{x86_64,aarch64}.{AppImage,deb}) are built on their own
# hosts (docs/RELEASE_LINUX.md) and copied into --linux-dir; they are signed here, so the updater key
# never leaves the release Mac.
set -euo pipefail

REPO_SLUG="CitrateNetwork/citrate-core"
IDENTITY="${APPLE_SIGNING_IDENTITY:-Developer ID Application: Larry Klosowski (DDHUG44QC7)}"
NOTARY_PROFILE="${NOTARY_PROFILE:-citrate}"
KEY_FILE="${UPDATER_KEY_FILE:-$HOME/.citrate-updater/citrate-core-v2.key}"
KEY_ITEM="citrate-core-updater-v2"
APP_NAME="Citrate Core.app"
# The updater public key every 0.5.2 install pins (src-tauri/tauri.conf.json at tag v0.5.2). A release
# signed with any other key is one no installed app can accept, so the tree must still carry it.
V052_UPDATER_PUBKEY="dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDhFQzM4MkREMTA3RjA4QzUKUldURkNIOFEzWUxEanZsN096Vk1WWm9WMllUUE5GNXVUYVFYeGRQNFluRnVlVG5vWVZnV0F6eXAK"
# --publish-target spaces (owner 2026-11-12, 0.5.3 is private): the bucket the 0.5.2 updater's first
# endpoint reads, https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/latest.json.
CDN_BUCKET="citrate-cdn"
CDN_REGION="nyc3"
S3_ENDPOINT="https://$CDN_REGION.digitaloceanspaces.com"
CDN_ORIGIN="https://$CDN_BUCKET.$CDN_REGION.digitaloceanspaces.com"
CDN_PUBLIC="https://$CDN_BUCKET.$CDN_REGION.cdn.digitaloceanspaces.com"
# A Spaces key limited to citrate-cdn: the keychain item's account is the access key id, its password
# the secret. Neither is printed or put on argv; both live only in the environment of one aws call.
SPACES_KEY_ITEM="${SPACES_KEY_ITEM:-citrate-cdn-release}"
PUBLISH_TARGET="github"
# LINUX_FILES and PLATFORMS are set from --linux-arches (default: both) after the arguments.
LINUX_ARCHES="x86_64,aarch64"
# Free space a real release needs on the release Mac (the build, the bundle and ~4 GB of update files).
REAL_FLOOR_GIB=25
REHEARSAL_FLOOR_GIB=3

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
die() { echo "release-local: REFUSED: $*" >&2; exit 1; }
say() { echo "release-local: $*"; }

# The feed's CDN step (L0-WP22). Under set -e + pipefail an unauthorized doctl used to stop the
# script at the endpoint lookup, after latest.json was already live. Now: an authorized doctl flushes
# exactly the feed key on the bucket's endpoint and the CDN copy must be this latest.json; otherwise
# the ORIGIN copy must be, and the plain-URL re-check is printed (the CDN may serve the old copy for
# up to its TTL). The check never adds a query string: the CDN caches per URL, so a cache-buster
# would check a different object than the one installs read.
cdn_feed() { # <local latest.json> <origin url> <cdn url> <cdn origin host> <key>
  local want id="" why="doctl unauthorized"
  want="$(shasum -a 256 "$1" | awk '{print $1}')"
  if doctl account get >/dev/null 2>&1; then
    why="no CDN endpoint for $4"
    id="$(doctl compute cdn list --format ID,Origin --no-header 2>/dev/null | awk -v o="$4" '$2 == o {print $1}')" || id=""
  fi
  if [ -z "$id" ]; then
    say "WARNING: CDN not flushed ($why)"
    [ "$(curl -sf "$2" | shasum -a 256 | awk '{print $1}')" = "$want" ] || die "the feed at $2 is not this latest.json"
    say "the origin serves this latest.json ($2). The CDN copy can be the old one for up to its TTL; re-run until it prints $want:"
    say "  curl -sf $3 | shasum -a 256"
    return 0
  fi
  doctl compute cdn flush "$id" --files "$5" >/dev/null || say "CDN flush failed; the check below reads through the CDN anyway"
  [ "$(curl -sf "$3" | shasum -a 256 | awk '{print $1}')" = "$want" ] || die "the feed at $3 is not this latest.json"
}
if [ "${1:-}" = "--feed-check" ]; then
  [ $# -eq 6 ] || die "--feed-check takes <latest.json> <origin url> <cdn url> <cdn origin host> <key>"
  cdn_feed "$2" "$3" "$4" "$5" "$6"
  exit 0
fi

VERSION="" LINUX_DIR="" WINDOWS_DIR="" OUT="" APP="" TARGET="" SELECT_DMG="" POLICY_MIN="" REHEARSAL=0 PUBLISH=0 CLEANUP=0 CHECK_ONLY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:-}"; shift 2 ;;
    --linux-dir) LINUX_DIR="${2:-}"; shift 2 ;;
    --windows-dir) WINDOWS_DIR="${2:-}"; shift 2 ;;
    --linux-arches) LINUX_ARCHES="${2-}"; shift 2 ;;
    --out) OUT="${2:-}"; shift 2 ;;
    --app) APP="${2:-}"; shift 2 ;;
    --target) TARGET="${2:-}"; shift 2 ;;
    --rehearsal) REHEARSAL=1; shift ;;
    --publish) PUBLISH=1; shift ;;
    --publish-target) PUBLISH_TARGET="${2-}"; shift 2 ;;
    --cleanup) CLEANUP=1; shift ;;
    --check-args) CHECK_ONLY=1; shift ;;
    --select-dmg) SELECT_DMG="${2:-}"; shift 2 ;;
    --policy-min) POLICY_MIN="${2-}"; shift 2 ;;
    -h|--help) sed -n '2,42p' "$0"; exit 0 ;;
    *) die "unknown argument $1" ;;
  esac
done

# ---- arguments ------------------------------------------------------------------------------
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--version must be x.y.z (got '$VERSION')"
CONF_VERSION="$(python3 -c "import json;print(json.load(open('$ROOT/src-tauri/tauri.conf.json'))['version'])")"
PRODUCT="$(python3 -c "import json;print(json.load(open('$ROOT/src-tauri/tauri.conf.json'))['productName'])")"

# The DMG the build made for this version, by its exact name. tauri does not clear bundle/dmg/, so an
# older release's DMG can still be there (and would sort first); any other DMG is refused.
select_dmg() {
  local dir="$1/dmg" want="${PRODUCT}_${VERSION}_aarch64.dmg" others=()
  [ -f "$dir/$want" ] || die "no $dir/$want (the build for $VERSION made no DMG)"
  shopt -s nullglob
  for f in "$dir"/*.dmg; do [ "$(basename "$f")" = "$want" ] || others+=("$(basename "$f")"); done
  shopt -u nullglob
  [ "${#others[@]}" -eq 0 ] || die "other DMG(s) in $dir: ${others[*]} (remove them so only $want can ship)"
  echo "$dir/$want"
}
if [ -n "$SELECT_DMG" ]; then select_dmg "$SELECT_DMG"; exit 0; fi
if [ "$REHEARSAL" -eq 1 ]; then
  [ -n "$APP" ] || die "a rehearsal signs and notarizes an app you give it: --app <path.app>"
  [ "$VERSION" != "$CONF_VERSION" ] || die "a rehearsal uses a throwaway version, not the app's own ($CONF_VERSION)"
  TAG="rehearsal-$VERSION"
  FLOOR=$REHEARSAL_FLOOR_GIB
else
  [ -z "$APP" ] || die "--app is for a rehearsal; a real release builds the app"
  [ "$CLEANUP" -eq 0 ] || die "--cleanup deletes a rehearsal draft only"
  [ "$VERSION" = "$CONF_VERSION" ] || die "--version $VERSION is not tauri.conf.json's $CONF_VERSION (bump the version first)"
  TAG="v$VERSION"
  FLOOR=$REAL_FLOOR_GIB
fi
case "$PUBLISH_TARGET" in
  github) ;;
  spaces)
    if [ "$REHEARSAL" -eq 1 ]; then
      UPD_PREFIX="downloads/rehearsal-$VERSION/updater" INST_PREFIX="downloads/rehearsal-$VERSION"
    else
      UPD_PREFIX="downloads/updater" INST_PREFIX="downloads"
    fi ;;
  *) die "--publish-target must be github or spaces (got '$PUBLISH_TARGET')" ;;
esac
# The Linux arches this release ships. An arch left out is not in latest.json at all: an install on
# it finds no platform entry and is offered no update (tauri-plugin-updater 2.10.1 get_urls ->
# TargetsNotFound), which is honest; a placeholder entry would offer an update it cannot install.
LINUX_FILES=() PLATFORMS=(darwin-aarch64)
[ -n "$LINUX_ARCHES" ] || die "--linux-arches needs at least one of x86_64,aarch64"
IFS=, read -r -a ARCH_LIST <<<"$LINUX_ARCHES"
SHIPPED=""
for a in x86_64 aarch64; do
  for g in "${ARCH_LIST[@]}"; do
    case "$g" in x86_64|aarch64) ;; *) die "--linux-arches: unknown arch '$g' (x86_64, aarch64)" ;; esac
    if [ "$g" = "$a" ]; then
      LINUX_FILES+=("Citrate-Core-linux-$a.AppImage" "Citrate-Core-linux-$a.deb")
      PLATFORMS+=("linux-$a" "linux-$a-deb")
      SHIPPED="$SHIPPED $a"
      break
    fi
  done
done
SHIPPED="${SHIPPED# }"
[ -n "$LINUX_DIR" ] && [ -d "$LINUX_DIR" ] || die "--linux-dir <dir> with the Linux update files (${LINUX_FILES[*]})"
for f in "${LINUX_FILES[@]}"; do
  [ -f "$LINUX_DIR/$f" ] || die "no $LINUX_DIR/$f"
done
# L0-WP23: Windows joins the feed only when the release names it. Without --windows-dir the feed has
# no windows-x86_64 entry, so a Windows install is offered no update (honest, as an omitted Linux arch).
WIN_FILES=()
if [ -n "$WINDOWS_DIR" ]; then
  [ -d "$WINDOWS_DIR" ] || die "--windows-dir $WINDOWS_DIR is not a directory"
  WIN_FILES=(Citrate-Core-windows-x86_64-setup.exe)
  [ -f "$WINDOWS_DIR/${WIN_FILES[0]}" ] || die "no $WINDOWS_DIR/${WIN_FILES[0]}"
  PLATFORMS+=(windows-x86_64)
fi
# Every update file signed and shipped beside the macOS tarball (bash-3.2 safe for an empty WIN_FILES).
SIGNED_FILES=("${LINUX_FILES[@]}" ${WIN_FILES[@]+"${WIN_FILES[@]}"})
[ -n "$OUT" ] || die "--out <dir>"
# 0.5.4: the forced update. The minimum is a version this very release offers (or older), so no
# install is gated with nothing to update to, and the notes carry [critical] for 0.5.3 and older.
if [ -n "$POLICY_MIN" ]; then
  [[ "$POLICY_MIN" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--policy-min must be x.y.z (got '$POLICY_MIN')"
  python3 -c "import sys;a,b=(tuple(map(int,v.split('.'))) for v in sys.argv[1:]);sys.exit(0 if a<=b else 1)" "$POLICY_MIN" "$VERSION" ||
    die "--policy-min $POLICY_MIN is above --version $VERSION: every app would be gated with nothing to update to"
  case "${RELEASE_NOTES:-}" in
    *"[critical]"*) ;;
    *) die "--policy-min needs RELEASE_NOTES with the [critical] marker (the only push 0.5.3 and older read)" ;;
  esac
fi
if [ "$CHECK_ONLY" -eq 1 ]; then
  if [ -n "$POLICY_MIN" ]; then say "update policy: minimum $POLICY_MIN, signed with the updater key at release time, embedded in latest.json"; fi
  say "arguments OK (tag $TAG, $([ "$REHEARSAL" -eq 1 ] && echo 'draft prerelease' || echo 'latest release'))"
  if [ "$PUBLISH_TARGET" = "spaces" ]; then
    say "publish target spaces: updater files public-read under s3://$CDN_BUCKET/$UPD_PREFIX/, installers and SHA256SUMS private under s3://$CDN_BUCKET/$INST_PREFIX/; no GitHub release"
  else
    say "publish target github"
  fi
  if [ -n "$WINDOWS_DIR" ]; then say "Windows x86_64 in the feed (windows-x86_64)"; else say "Windows: not in the feed"; fi
  if [ "$SHIPPED" = "x86_64 aarch64" ]; then say "Linux $SHIPPED"
  else
    OMITTED=""; for a in x86_64 aarch64; do case " $SHIPPED " in *" $a "*) ;; *) OMITTED="$OMITTED linux-$a or linux-$a-deb" ;; esac; done
    say "Linux $SHIPPED only; the feed does not list${OMITTED}"
  fi
  exit 0
fi

# ---- preflight ------------------------------------------------------------------------------
[ "$(uname -s)" = "Darwin" ] || die "run this on the release Mac"
FREE_GIB=$(df -g "$HOME" | tail -1 | awk '{print $4}')
[ "$FREE_GIB" -ge "$FLOOR" ] || die "${FREE_GIB} GiB free; this needs at least ${FLOOR} GiB"
security find-identity -v -p codesigning | grep -qF "\"$IDENTITY\"" || die "signing identity not in the keychain: $IDENTITY"
xcrun notarytool history --keychain-profile "$NOTARY_PROFILE" >/dev/null 2>&1 || die "notarytool profile '$NOTARY_PROFILE' does not work"
CONF_PUBKEY="$(python3 -c "import json;print(json.load(open('$ROOT/src-tauri/tauri.conf.json'))['plugins']['updater']['pubkey'])")"
[ "$CONF_PUBKEY" = "$V052_UPDATER_PUBKEY" ] || die "tauri.conf.json's updater pubkey is not the one 0.5.2 installs trust; refusing to sign a release they cannot accept"
[ -f "$KEY_FILE" ] || die "no updater key at $KEY_FILE"
security find-generic-password -s "$KEY_ITEM" -a citrate-updater >/dev/null 2>&1 || die "no updater key passphrase in the keychain ($KEY_ITEM)"
command -v minisign >/dev/null || die "minisign is needed to verify each signature against the pinned key (brew install minisign)"
gh auth status >/dev/null 2>&1 || die "gh is not signed in"
# One aws call with the Spaces key in its environment only.
s3() {
  (
    AWS_ACCESS_KEY_ID="$(security find-generic-password -s "$SPACES_KEY_ITEM" 2>/dev/null | sed -n 's/^ *"acct"<blob>="\(.*\)"$/\1/p')"
    AWS_SECRET_ACCESS_KEY="$(security find-generic-password -s "$SPACES_KEY_ITEM" -w)"
    export AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY
    aws --endpoint-url "$S3_ENDPOINT" --region us-east-1 --no-cli-pager "$@"
  )
}
if [ "$PUBLISH_TARGET" = "spaces" ]; then
  command -v aws >/dev/null || die "the aws CLI is needed for Spaces (brew install awscli)"
  security find-generic-password -s "$SPACES_KEY_ITEM" >/dev/null 2>&1 ||
    die "no Spaces key in the keychain ($SPACES_KEY_ITEM: account = access key id, password = secret)"
  s3 s3api head-bucket --bucket "$CDN_BUCKET" >/dev/null 2>&1 || die "the Spaces key cannot reach s3://$CDN_BUCKET"
  doctl account get >/dev/null 2>&1 ||
    say "NOTICE: doctl is not authorized: the CDN copy of latest.json will not be flushed; the feed step then checks the origin and prints the re-check"
  n="$(s3 s3api list-objects-v2 --bucket "$CDN_BUCKET" --prefix "$UPD_PREFIX/v$VERSION/" --query 'length(Contents || `[]`)' --output text)"
  [ "$n" = "0" ] || die "s3://$CDN_BUCKET/$UPD_PREFIX/v$VERSION/ already holds objects"
elif gh release view "$TAG" --repo "$REPO_SLUG" >/dev/null 2>&1; then die "a release $TAG already exists"; fi
# The release points at a commit GitHub has (the pushed release commit); checked before any signing.
TARGET_SHA="$(git -C "$ROOT" rev-parse "${TARGET:-HEAD}")"
gh api "repos/$REPO_SLUG/commits/$TARGET_SHA" >/dev/null 2>&1 ||
  die "GitHub has no commit $TARGET_SHA; push the release commit first (or pass --target <a pushed commit>)"
mkdir -p "$OUT"
[ -z "$(ls -A "$OUT")" ] || die "--out $OUT is not empty"
OUT="$(cd "$OUT" && pwd)"
WORK="$OUT/.work"
mkdir -p "$WORK"

tauri() { (cd "$ROOT" && npx --no-install tauri "$@"); }
tauri --version >/dev/null 2>&1 || die "the Tauri CLI is not installed here (npm ci in $ROOT)"

# The version an app bundle carries (reads its Info.plist; the app is never run).
check_app_version() {
  local v
  v="$(plutil -extract CFBundleShortVersionString raw "$1/Contents/Info.plist" 2>/dev/null)" || die "no CFBundleShortVersionString in $1"
  [ "$v" = "$APP_VERSION" ] || die "$1 is version $v, not $APP_VERSION"
}
# The version of the app inside a DMG (attached read-only, never browsed or run).
check_dmg_version() {
  local mnt
  mnt="$(mktemp -d "$WORK/mnt.XXXX")"
  hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$mnt" "$1" >/dev/null || die "cannot attach $1 read-only"
  local rc=0
  ( check_app_version "$mnt/$APP_NAME" ) || rc=1
  hdiutil detach -quiet "$mnt" || hdiutil detach -quiet -force "$mnt" || true
  [ "$rc" -eq 0 ] || die "the app inside $1 is not version $APP_VERSION"
}

# ---- 1. build (real) or the given app (rehearsal) -----------------------------------------------
if [ "$REHEARSAL" -eq 0 ]; then
  # The app must be the release version.
  APP_VERSION="$VERSION"
  say "1/7 staging the reviewed third-party skills from the pinned runtime-deps asset"
  # 0.5.4 (release gate): skills-bundle/ is gitignored and only release.yml staged it, so a Mac build
  # could ship no third-party skills, or a stale set. Staged here as release.yml and RELEASE_LINUX.md
  # do: download, check the digest against runtime-deps.sha256, then from-tarball (which refuses
  # anything that is not this repo's skills.lock file for file). A re-pinned tarball needs only its
  # new pin and skills.lock; nothing here counts skills.
  # The tarball is the one skills-bundle-<sha12>.tar.gz pinned in runtime-deps.sha256 (#737 renamed it
  # from skills-bundle.tar.gz, whose ea95d49d bytes the 0.5.4 skills.lock refuses), as release.yml stages.
  SKILLS_ASSET="$(sed -n 's/^[0-9a-f]\{64\}  \(skills-bundle-[0-9a-f]\{12\}\.tar\.gz\)$/\1/p' "$ROOT/src-tauri/runtime-deps.sha256")"
  case "$SKILLS_ASSET" in
    skills-bundle-????????????.tar.gz) ;;
    *) die "src-tauri/runtime-deps.sha256 must pin exactly one skills-bundle-<sha12>.tar.gz (found: ${SKILLS_ASSET:-none})" ;;
  esac
  rm -rf "$WORK/runtime-deps" && mkdir -p "$WORK/runtime-deps"
  gh release download runtime-deps -p "$SKILLS_ASSET" -D "$WORK/runtime-deps" --repo "$REPO_SLUG" --clobber ||
    die "cannot download $SKILLS_ASSET from the runtime-deps release"
  (cd "$ROOT" && scripts/ci/verify-runtime-deps.sh src-tauri/runtime-deps.sha256 "$WORK/runtime-deps" "$SKILLS_ASSET") ||
    die "$SKILLS_ASSET does not match its pin in src-tauri/runtime-deps.sha256"
  (cd "$ROOT" && node scripts/stage-skills-bundle.mjs from-tarball "$WORK/runtime-deps/$SKILLS_ASSET" --out src-tauri/skills-bundle) ||
    die "$SKILLS_ASSET does not match skills.lock"
  say "1/7 verifying the staged inputs"
  (cd "$ROOT" && node scripts/component-pins.mjs verify-staged src-tauri/binaries aarch64-apple-darwin)
  (cd "$ROOT" && node scripts/check-staged-corpus.mjs --pins src-tauri/runtime-deps.sha256)
  # Every externalBin and resources glob of bundle-lite is staged (non-README, pinned digests where
  # pins exist, skills-bundle against skills.lock). Fails closed before anything is built.
  (cd "$ROOT" && node scripts/check-bundle.mjs staged --overlay src-tauri/tauri.bundle-lite.conf.json --target aarch64-apple-darwin) ||
    die "the staged inputs are incomplete (see check-bundle above)"
  say "1/7 building and codesigning (tauri build, bundle-lite)"
  # No updater artifacts from the build: the update tarball is made from the stapled app in step 3
  # and signed in step 4, so the updater key is not in the build's environment at all.
  (cd "$ROOT" && env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
    APPLE_SIGNING_IDENTITY="$IDENTITY" npx --no-install tauri build \
    --target aarch64-apple-darwin --config src-tauri/tauri.bundle-lite.conf.json \
    --config '{"bundle":{"createUpdaterArtifacts":false}}')
  BUNDLE="$ROOT/target/aarch64-apple-darwin/release/bundle"
  APP="$BUNDLE/macos/$APP_NAME"
  [ -d "$APP" ] || die "the build left no $APP_NAME under $BUNDLE"
  DMG_SRC="$(select_dmg "$BUNDLE")"
  cp "$DMG_SRC" "$WORK/app.dmg"
else
  say "1/7 rehearsal: codesigning the given app and making its DMG"
  [ -d "$APP" ] || die "no app at $APP"
  # A rehearsal is tagged with a throwaway version, so the app (often built from this tree) carries
  # its own; the signed copy and the app inside the DMG must both be that version.
  APP_VERSION="$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")" ||
    die "no CFBundleShortVersionString in $APP"
  say "1/7 the rehearsal app is version $APP_VERSION (tagged $TAG)"
  cp -R "$APP" "$WORK/$APP_NAME"
  APP="$WORK/$APP_NAME"
  codesign --force --deep --options runtime --timestamp --sign "$IDENTITY" "$APP"
  hdiutil create -quiet -volname "Citrate Core" -srcfolder "$APP" -ov -format UDZO "$WORK/app.dmg"
  codesign --force --timestamp --sign "$IDENTITY" "$WORK/app.dmg"
fi
# The built (or given) app carries every sidecar and every staged resource, read from its
# Contents/MacOS and Contents/Resources only: the app and its binaries are never run.
(cd "$ROOT" && node scripts/check-bundle.mjs app --app "$APP" --overlay src-tauri/tauri.bundle-lite.conf.json --target aarch64-apple-darwin) ||
  die "$APP_NAME is missing a sidecar or a resource, or carries a stale one (see check-bundle above)"
codesign --verify --deep --strict "$APP" || die "the app's signature does not verify"
check_app_version "$APP"
check_dmg_version "$WORK/app.dmg"

# ---- 2. notarize and staple ------------------------------------------------------------------
say "2/7 notarizing the DMG (this waits for Apple)"
xcrun notarytool submit "$WORK/app.dmg" --keychain-profile "$NOTARY_PROFILE" --wait --output-format json \
  > "$WORK/notary.json"
STATUS="$(python3 -c "import json;print(json.load(open('$WORK/notary.json')).get('status',''))")"
[ "$STATUS" = "Accepted" ] || die "notarization status '$STATUS' (see $WORK/notary.json; xcrun notarytool log <id>)"
xcrun stapler staple "$WORK/app.dmg" >/dev/null
xcrun stapler staple "$APP" >/dev/null
xcrun stapler validate "$WORK/app.dmg" >/dev/null || die "the DMG ticket does not validate"
xcrun stapler validate "$APP" >/dev/null || die "the app ticket does not validate"
spctl -a -t exec -vv "$APP" 2>&1 | grep -q "source=Notarized Developer ID" || die "Gatekeeper does not accept the app as Notarized Developer ID"

# ---- 3. update files -------------------------------------------------------------------------
say "3/7 update files"
cp "$WORK/app.dmg" "$OUT/Citrate-Core_${VERSION}_aarch64.dmg"
# The update tarball is made from the STAPLED app (tauri build's own tarball predates the staple).
COPYFILE_DISABLE=1 tar -C "$(dirname "$APP")" -czf "$OUT/Citrate-Core.app.tar.gz" "$APP_NAME"
for f in "${LINUX_FILES[@]}"; do cp "$LINUX_DIR/$f" "$OUT/$f"; done
for f in ${WIN_FILES[@]+"${WIN_FILES[@]}"}; do cp "$WINDOWS_DIR/$f" "$OUT/$f"; done

# ---- 4. sign the update files with the v2 updater key, and verify against the pinned key --------
say "4/7 signing the update files (tauri signer sign) and verifying each against the pinned key"
# One release time: the feed's pub_date and the update policy's issuedAt.
RELEASE_TS="$(date -u +%s)"
PUBKEY="$(python3 -c "import base64,sys;print(base64.b64decode(sys.argv[1]).decode().strip().splitlines()[-1])" "$V052_UPDATER_PUBKEY")"
# 0.5.4: the policy file is written BEFORE the key subshell (#698 review), with the key variables
# removed from node's environment even if the caller's shell had them, so node never sees the key.
if [ -n "$POLICY_MIN" ]; then
  rm -f "$OUT/update-policy.json" "$OUT/update-policy.json.sig"
  (cd "$ROOT" && env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
    node scripts/updater-feed.mjs policy --min "$POLICY_MIN" --issued-at "$RELEASE_TS" \
    --reason "Citrate Core $POLICY_MIN or later is required" --out "$OUT/update-policy.json") >/dev/null
  [ -f "$OUT/update-policy.json" ] || die "updater-feed.mjs wrote no update-policy.json"
fi
(
  # The updater key, for this subshell only (never on argv, never in the build's environment).
  TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY_FILE")"
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(security find-generic-password -s "$KEY_ITEM" -a citrate-updater -w)"
  export TAURI_SIGNING_PRIVATE_KEY
  export TAURI_SIGNING_PRIVATE_KEY_PASSWORD
  for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do
    rm -f "$OUT/$f.sig"
    tauri signer sign "$OUT/$f" >/dev/null
  done
  # 0.5.4: the update policy (written above, outside this subshell), signed the same way with the
  # same key (owner 2026-11-14). Only `tauri signer sign` sees the key.
  if [ -n "$POLICY_MIN" ]; then
    tauri signer sign "$OUT/update-policy.json" >/dev/null
  fi
)
if [ -n "$POLICY_MIN" ]; then
  [ -f "$OUT/update-policy.json.sig" ] || die "tauri signer wrote no update-policy.json.sig"
  base64 -d < "$OUT/update-policy.json.sig" > "$WORK/update-policy.minisig"
  minisign -V -q -P "$PUBKEY" -m "$OUT/update-policy.json" -x "$WORK/update-policy.minisig" ||
    die "update-policy.json.sig does not verify against the pinned updater key"
fi
for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do
  [ -f "$OUT/$f.sig" ] || die "tauri signer wrote no $f.sig"
  base64 -d < "$OUT/$f.sig" > "$WORK/$f.minisig"
  minisign -V -q -P "$PUBKEY" -m "$OUT/$f" -x "$WORK/$f.minisig" || die "$f.sig does not verify against the pinned updater key"
done

# ---- 5. latest.json, pointing at this release's assets -----------------------------------------
say "5/7 latest.json"
if [ "$PUBLISH_TARGET" = "spaces" ]; then
  BASE_URL="$CDN_PUBLIC/$UPD_PREFIX/v$VERSION"
else
  BASE_URL="https://github.com/$REPO_SLUG/releases/download/$TAG"
fi
(cd "$ROOT" && node scripts/updater-feed.mjs fragment --version "$VERSION" --base-url "$BASE_URL" --dir "$OUT" \
  "${PLATFORMS[@]}") > "$WORK/fragment.json"
NOTES="${RELEASE_NOTES:-Citrate Core $VERSION}"
PUB_DATE="$(date -u -r "$RELEASE_TS" +%Y-%m-%dT%H:%M:%SZ)"
POLICY_ARGS=()
[ -z "$POLICY_MIN" ] || POLICY_ARGS=(--policy "$OUT/update-policy.json")
# ${a[@]+"${a[@]}"}: an empty array under `set -u` aborts macOS /bin/bash 3.2 (#698 review P1).
(cd "$ROOT" && node scripts/updater-feed.mjs merge --notes "$NOTES" --pub-date "$PUB_DATE" ${POLICY_ARGS[@]+"${POLICY_ARGS[@]}"} "$WORK/fragment.json") \
  > "$OUT/latest.json"
python3 - "$OUT/latest.json" "$VERSION" "$BASE_URL" "${PLATFORMS[@]}" <<'PY'
import json, sys
feed, version, base = json.load(open(sys.argv[1])), sys.argv[2], sys.argv[3]
assert feed["version"] == version, feed["version"]
want = set(sys.argv[4:])
assert set(feed["platforms"]) == want, sorted(feed["platforms"])
for p, e in feed["platforms"].items():
    assert e["url"].startswith(base + "/"), (p, e["url"])
print("release-local: latest.json names", len(feed["platforms"]), "platforms under", base)
PY
if [ -n "$POLICY_MIN" ]; then
  python3 - "$OUT/latest.json" "$OUT/update-policy.json" "$OUT/update-policy.json.sig" "$POLICY_MIN" "$RELEASE_TS" <<'PY'
import base64, json, sys
feed, pol_path, sig_path, want_min, ts = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5])
up = json.load(open(feed))["citrate"]["updatePolicy"]
raw = open(pol_path, "rb").read()
assert base64.b64decode(up["policy"]) == raw, "the feed's policy is not the signed file"
assert up["signature"] == open(sig_path).read().strip(), "the feed's signature is not the signed file's"
doc = json.loads(raw)
assert doc["domain"] == "citrate-core-update-policy/v1" and doc["minimumVersion"] == want_min and doc["issuedAt"] == ts, doc
assert "[critical]" in json.load(open(feed))["notes"], "notes without [critical]"
print("release-local: latest.json carries the signed update policy: minimum", want_min, "issuedAt", ts)
PY
fi

# ---- 6. checksums ----------------------------------------------------------------------------
say "6/7 SHA256SUMS"
(cd "$OUT" && shasum -a 256 Citrate-Core_"${VERSION}"_aarch64.dmg Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}" latest.json > SHA256SUMS)
if [ "$PUBLISH_TARGET" = "spaces" ]; then
  # The invite gate serves the DMG as Citrate-Core-macos-arm64.dmg; SHA256SUMS names it that way too.
  awk -v v="$VERSION" '$2 == "Citrate-Core_" v "_aarch64.dmg" {print $1 "  Citrate-Core-macos-arm64.dmg"}' "$OUT/SHA256SUMS" >> "$OUT/SHA256SUMS"
fi
ASSETS=("$OUT"/Citrate-Core_"${VERSION}"_aarch64.dmg "$OUT/Citrate-Core.app.tar.gz" "$OUT/Citrate-Core.app.tar.gz.sig")
for f in "${SIGNED_FILES[@]}"; do ASSETS+=("$OUT/$f" "$OUT/$f.sig"); done
ASSETS+=("$OUT/latest.json" "$OUT/SHA256SUMS")
say "dist ready in $OUT (${#ASSETS[@]} assets)"

if [ "$PUBLISH" -eq 0 ]; then
  say "stopped before publishing (pass --publish to create the release)"
  exit 0
fi

# ---- 7a. publish to Spaces (private release) --------------------------------------------------
if [ "$PUBLISH_TARGET" = "spaces" ]; then
  sha_of() { shasum -a 256 "$1" | awk '{print $1}'; }
  put_object() { # key file acl
    local ct="application/octet-stream"
    case "$1" in *.json) ct="application/json" ;; *SHA256SUMS|*.sig) ct="text/plain" ;; esac
    s3 s3api put-object --bucket "$CDN_BUCKET" --key "$1" --body "$2" --acl "$3" --content-type "$ct" \
      --metadata "sha256=$(sha_of "$2")" >/dev/null || die "upload of s3://$CDN_BUCKET/$1 failed"
  }
  gate_name() { # the installer's object name (citrate-landing src/lib/download.ts)
    case "$1" in
      Citrate-Core_"$VERSION"_aarch64.dmg) echo "Citrate-Core-macos-arm64.dmg" ;;
      *) echo "$1" ;;
    esac
  }
  anon_code() { curl -s -o /dev/null -w '%{http_code}' -r 0-0 "$1"; }
  anon_sha() { curl -sf "$1" | shasum -a 256 | awk '{print $1}'; }
  is_public() { # key: the object grants READ to AllUsers and nothing else to anyone but the owner
    s3 s3api get-object-acl --bucket "$CDN_BUCKET" --key "$1" --output json | python3 -c '
import json, sys
g = json.load(sys.stdin)["Grants"]
pub = [x for x in g if x["Grantee"].get("URI", "").endswith("/AllUsers")]
sys.exit(0 if len(pub) == 1 and pub[0]["Permission"] == "READ" else 1)'
  }
  UPDATER_FILES=(Citrate-Core.app.tar.gz Citrate-Core.app.tar.gz.sig)
  for f in "${SIGNED_FILES[@]}"; do UPDATER_FILES+=("$f" "$f.sig"); done
  INSTALLERS=("Citrate-Core_${VERSION}_aarch64.dmg" "${SIGNED_FILES[@]}")

  say "7/7 uploading the updater files public-read to s3://$CDN_BUCKET/$UPD_PREFIX/v$VERSION/"
  for n in "${UPDATER_FILES[@]}"; do f="$OUT/$n"; put_object "$UPD_PREFIX/v$VERSION/$n" "$f" public-read; done
  say "7/7 uploading the installers and SHA256SUMS PRIVATE to s3://$CDN_BUCKET/$INST_PREFIX/"
  for n in "${INSTALLERS[@]}"; do f="$OUT/$n"; put_object "$INST_PREFIX/$(gate_name "$n")" "$f" private; done
  put_object "$INST_PREFIX/SHA256SUMS" "$OUT/SHA256SUMS" private

  # Verify before the feed exists: each updater object is public-read and answers anonymously at the
  # origin; each installer and SHA256SUMS is private (refused anonymously) and holds our bytes.
  for n in "${UPDATER_FILES[@]}"; do
    is_public "$UPD_PREFIX/v$VERSION/$n" || die "$UPD_PREFIX/v$VERSION/$n is not public-read only"
    c="$(anon_code "$CDN_ORIGIN/$UPD_PREFIX/v$VERSION/$n")"
    case "$c" in 200|206) ;; *) die "$CDN_ORIGIN/$UPD_PREFIX/v$VERSION/$n answers $c" ;; esac
  done
  for n in "${INSTALLERS[@]}" SHA256SUMS; do
    if [ "$n" = SHA256SUMS ]; then f="$OUT/SHA256SUMS"; else f="$OUT/$n"; fi
    key="$INST_PREFIX/$(gate_name "$n")"
    ! is_public "$key" || die "$key is public; installers must be private"
    c="$(anon_code "$CDN_ORIGIN/$INST_PREFIX/$(gate_name "$n")")"
    [ "$c" = "403" ] || die "$key answers $c anonymously; installers must be private"
    meta="$(s3 s3api head-object --bucket "$CDN_BUCKET" --key "$key" --query '[ContentLength, Metadata.sha256]' --output text)"
    [ "$meta" = "$(stat -f %z "$f")	$(sha_of "$f")" ] || die "$key does not hold our bytes ($meta)"
  done
  say "every updater object is public-read and every installer is private"

  # Now, and only now, the feed a 0.5.2 install reads.
  put_object "$UPD_PREFIX/latest.json" "$OUT/latest.json" public-read
  is_public "$UPD_PREFIX/latest.json" || die "$UPD_PREFIX/latest.json is not public-read only"
  cdn_feed "$OUT/latest.json" "$CDN_ORIGIN/$UPD_PREFIX/latest.json" "$CDN_PUBLIC/$UPD_PREFIX/latest.json" \
    "$CDN_BUCKET.$CDN_REGION.digitaloceanspaces.com" "$UPD_PREFIX/latest.json"
  python3 -c "import json;[print(e['url']) for e in json.load(open('$OUT/latest.json'))['platforms'].values()]" | sort -u |
    while read -r u; do
      n="$(basename "$u")"
      c="$(anon_code "$u")"; case "$c" in 200|206) ;; *) die "$u answers $c" ;; esac
      [ "$(anon_sha "$u")" = "$(sha_of "$OUT/$n")" ] || die "$u is not our $n"
      [ "$(anon_sha "$u.sig")" = "$(sha_of "$OUT/$n.sig")" ] || die "$u.sig is not our $n.sig"
    done
  say "the feed and every URL in it answer 200 anonymously at their sha256 ($CDN_PUBLIC/$UPD_PREFIX/latest.json)"
  if [ "$REHEARSAL" -eq 1 ] && [ "$CLEANUP" -eq 1 ]; then
    s3 s3 rm "s3://$CDN_BUCKET/downloads/rehearsal-$VERSION/" --recursive >/dev/null
    n="$(s3 s3api list-objects-v2 --bucket "$CDN_BUCKET" --prefix "downloads/rehearsal-$VERSION/" --query 'length(Contents || `[]`)' --output text)"
    [ "$n" = "0" ] || die "s3://$CDN_BUCKET/downloads/rehearsal-$VERSION/ still holds $n objects"
    say "rehearsal objects under downloads/rehearsal-$VERSION/ deleted"
  fi
  exit 0
fi

# ---- 7b. publish to GitHub -------------------------------------------------------------------
if [ "$REHEARSAL" -eq 1 ]; then
  say "7/7 creating the DRAFT PRERELEASE $TAG (never latest)"
  gh release create "$TAG" "${ASSETS[@]}" --repo "$REPO_SLUG" --draft --prerelease --latest=false \
    --target "$TARGET_SHA" --title "REHEARSAL $VERSION (not a release)" \
    --notes "Rehearsal of scripts/release-local.sh. Not a Citrate Core release; deleted after the check."
else
  # A draft first: nothing is visible to installs until every asset has been verified below.
  say "7/7 creating the release $TAG as a DRAFT, to verify before it becomes latest"
  gh release create "$TAG" "${ASSETS[@]}" --repo "$REPO_SLUG" --draft --latest=false \
    --target "$TARGET_SHA" --title "Citrate Core $VERSION" --notes "$NOTES"
fi

# Verify what GitHub holds: every asset, by the sha256 digest GitHub computed, against SHA256SUMS
# (and SHA256SUMS itself against the file we wrote).
gh release view "$TAG" --repo "$REPO_SLUG" --json assets -q '.assets[] | "\(.name) \(.digest)"' > "$WORK/remote-assets.txt"
OWN_SUMS="$(shasum -a 256 "$OUT/SHA256SUMS" | awk '{print $1}')"
for f in "${ASSETS[@]}"; do
  n="$(basename "$f")"
  if [ "$n" = "SHA256SUMS" ]; then
    want="$OWN_SUMS"
  elif [ "${n%.sig}" != "$n" ]; then
    want="$(shasum -a 256 "$f" | awk '{print $1}')"
  else
    want="$(awk -v n="$n" '$2 == n {print $1}' "$OUT/SHA256SUMS")"
    [ -n "$want" ] || die "SHA256SUMS has no line for $n"
    [ "$want" = "$(shasum -a 256 "$f" | awk '{print $1}')" ] || die "$n no longer matches SHA256SUMS locally"
  fi
  grep -qx "$n sha256:$want" "$WORK/remote-assets.txt" || die "the release's $n is not sha256:$want"
done
mkdir -p "$WORK/back"
gh release download "$TAG" --repo "$REPO_SLUG" -p latest.json -p SHA256SUMS -D "$WORK/back"
cmp -s "$WORK/back/latest.json" "$OUT/latest.json" || die "latest.json on the release differs"
cmp -s "$WORK/back/SHA256SUMS" "$OUT/SHA256SUMS" || die "SHA256SUMS on the release differs"
say "the release holds every asset at its sha256; latest.json and SHA256SUMS read back identical"

if [ "$REHEARSAL" -eq 0 ]; then
  # Verified: now, and only now, it becomes the release 0.5.2 installs read.
  gh release edit "$TAG" --repo "$REPO_SLUG" --draft=false --latest
  say "$TAG is published as latest"
  # What a 0.5.2 install sees: the fallback feed, anonymously, then every update file it names.
  code="$(curl -s -o "$WORK/feed.json" -w '%{http_code}' -L "https://github.com/$REPO_SLUG/releases/latest/download/latest.json")"
  [ "$code" = "200" ] || die "the fallback feed answers $code"
  cmp -s "$WORK/feed.json" "$OUT/latest.json" || die "the fallback feed is not this release's latest.json"
  python3 -c "import json;[print(e['url']) for e in json.load(open('$OUT/latest.json'))['platforms'].values()]" |
    while read -r u; do
      c="$(curl -s -o /dev/null -w '%{http_code}' -L -r 0-0 "$u")"
      case "$c" in 200|206) ;; *) die "$u answers $c" ;; esac
    done
  say "the fallback feed and every update file answer anonymously"
elif [ "$CLEANUP" -eq 1 ]; then
  # A draft has no git tag, so there is no tag to clean up (--cleanup-tag fails on a draft).
  gh release delete "$TAG" --repo "$REPO_SLUG" --yes
  if gh release view "$TAG" --repo "$REPO_SLUG" >/dev/null 2>&1; then die "the rehearsal draft $TAG is still there"; fi
  say "rehearsal draft $TAG deleted"
fi
