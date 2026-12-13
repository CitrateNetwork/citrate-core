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
#   scripts/release-local.sh --version <x.y.z> --target <full commit SHA> --linux-dir <dir>
#       --out <dir> [--windows-dir <dir> --windows-artifact-id <digits>]
#       [--publish --ack-public-windows-installer]
#       The real release. <x.y.z> must equal src-tauri/tauri.conf.json's version; the tag is v<x.y.z>.
#       Without --publish it stops after the dist folder is built and verified. With --publish it
#       creates the GitHub release v<x.y.z> as a draft, verifies every asset by sha256, only then
#       publishes it as latest, and checks every feed URL anonymously.
#   scripts/release-local.sh --rehearsal --version <x.y.z> --app <path.app>
#       --target <full commit SHA> --linux-dir <dir> --out <dir>
#       [--windows-dir <dir> --windows-artifact-id <digits>] [--publish] [--cleanup]
#       A rehearsal of every step after the build with an app you give it (it is codesigned here):
#       notarized and stapled for real, signed with the real updater key, published only as a DRAFT
#       PRERELEASE under the tag rehearsal-<x.y.z>, which can never be "latest". --cleanup deletes
#       that draft afterwards.
#   --target <full commit SHA>   the commit the release points at; GitHub must have it. The Windows
#                       provenance manifest must name this exact 40-character SHA.
#   --windows-dir <dir>   contains Citrate-Core-windows-x86_64-setup.exe and its adjacent
#                       .provenance.json from release-windows.yml. Both are validated before keys.
#   --windows-artifact-id <digits>   GitHub Actions artifact id for that handoff. An actual ceremony
#                       authenticates its successful release-windows run and downloads its bytes.
#   --ack-public-windows-installer   required with --publish when --windows-dir is supplied:
#                       acknowledges that Tauri's NSIS updater payload is the complete installer
#                       and every updater URL exposes those bytes.
#   --linux-arches <list>   the Linux arches shipped, comma separated (default x86_64,aarch64). An arch
#                       left out is not in latest.json, so its installs are offered no update.
#   --policy-min <x.y.z>   0.5.4 forced update (owner 2026-11-14, docs/release/054-FORCED-UPDATE.md):
#                       write the signed update policy "this version or later" (issuedAt = this
#                       release's time), sign it with the updater key exactly as the update files
#                       are signed, verify it against the pinned key, and embed it in latest.json
#                       as citrate.updatePolicy. Needs RELEASE_NOTES with the [critical] marker
#                       (0.5.3 and older read only that). The minimum may not exceed --version.
#   Two phases (G-SS1, 0.6.0+: the feed's post-quantum signatures cover the exact final bytes):
#     scripts/release-local.sh <the release or rehearsal arguments> --stage-only
#       steps 1-5 (build, notarize, update files, minisign, latest.json WITHOUT pq), then STAGE.json
#       (the arguments and the sha256 of every file in --out) and stop. Nothing is published.
#       Sign the update files in --out with the updater PQ keys (soak-sign sign.sh run B), which
#       gives one <platform>.pq.json per feed platform.
#     scripts/release-local.sh <the same arguments> --from-stage --pq-dir <dir> [--publish ...]
#       --out is the stage's folder. Nothing is rebuilt: STAGE.json must match these arguments and
#       every file its recorded sha256; each <platform>.pq.json is verified against the pinned
#       updater keys (src-tauri/src/lanes/l9/pq_release_keys.json, scripts/release/feed-pq.mjs)
#       and merged into latest.json BEFORE SHA256SUMS; then steps 6-7 as usual.
#     A real (non-rehearsal) release of 0.6.0 or later publishes ONLY this way: --publish without
#     --from-stage --pq-dir is refused, so no 0.6.0+ feed goes out without its pq objects.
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
umask 077
# A caller may have these exported. No build, validator or utility inherits updater secrets; the
# signer helper below repopulates them only inside one short-lived signer subprocess.
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD

REPO_SLUG="CitrateNetwork/citrate-core"
IDENTITY="${APPLE_SIGNING_IDENTITY:-Developer ID Application: Larry Klosowski (DDHUG44QC7)}"
NOTARY_PROFILE="${NOTARY_PROFILE:-citrate}"
KEY_FILE="${UPDATER_KEY_FILE:-$HOME/.citrate-updater/citrate-core-v2.key}"
KEY_ITEM="citrate-core-updater-v2"
APP_NAME="Citrate Core.app"
WINDOWS_FILE="Citrate-Core-windows-x86_64-setup.exe"
WINDOWS_MANIFEST="$WINDOWS_FILE.provenance.json"
WINDOWS_TARGET="x86_64-pc-windows-msvc"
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
show_help() {
  cat <<'EOF'
Usage:
  scripts/release-local.sh --version <x.y.z> --target <full commit SHA> --linux-dir <dir>
      --out <dir> [--windows-dir <dir> --windows-artifact-id <digits>]
      [--linux-arches <x86_64,aarch64>] [--policy-min <x.y.z>]
      [--publish --ack-public-windows-installer] [--publish-target <github|spaces>]
      [--stage-only | --from-stage --pq-dir <dir>]

  scripts/release-local.sh --rehearsal --version <x.y.z> --app <path.app>
      --target <full commit SHA> --linux-dir <dir> --out <dir>
      [--windows-dir <dir> --windows-artifact-id <digits>]
      [--linux-arches <x86_64,aarch64>]
      [--publish --ack-public-windows-installer] [--publish-target <github|spaces>] [--cleanup]
      A rehearsal signs and notarizes the supplied app and creates only a draft prerelease.

  scripts/release-local.sh --check-args <release or rehearsal arguments>
  scripts/release-local.sh --select-dmg <bundle-dir> --version <x.y.z>
  scripts/release-local.sh --feed-check <latest.json> <origin-url> <cdn-url> <cdn-origin-host> <key>
  scripts/release-local.sh --help

Options:
  --version <x.y.z>                  Release or rehearsal tag version.
  --target <full commit SHA>         Exact release commit and Windows provenance commit.
  --linux-dir <dir>                  Staged Linux update files.
  --windows-dir <dir>                Optional canonical Windows EXE and provenance manifest.
  --windows-artifact-id <digits>     Required with --windows-dir; authenticated Actions artifact.
  --out <dir>                        Empty output directory.
  --linux-arches <list>              Comma-separated x86_64,aarch64 (default: both).
  --app <path.app>                   App supplied for a rehearsal.
  --rehearsal                        Run the post-build ceremony under rehearsal-<x.y.z>.
  --publish                          Publish after all local verification.
  --ack-public-windows-installer     Required with --publish when Windows is included.
  --publish-target <github|spaces>   Publication target (default: github).
  --cleanup                          Delete rehearsal publication after verification.
  --policy-min <x.y.z>               Embed and sign a critical minimum-version policy.
  --stage-only                       Steps 1-5 and STAGE.json; publish nothing (sign the files next).
  --from-stage                       Publish phase: --out is the stage folder; nothing is rebuilt.
  --pq-dir <dir>                     With --from-stage: one <platform>.pq.json per feed platform.
  --check-args                       Validate arguments and stop before ceremony operations.
  --select-dmg <bundle-dir>          Select the exact versioned DMG and stop.
  -h, --help                         Show this complete help.
EOF
}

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

VERSION="" LINUX_DIR="" WINDOWS_DIR="" WINDOWS_ARTIFACT_ID="" OUT="" APP="" TARGET="" SELECT_DMG="" POLICY_MIN="" REHEARSAL=0 PUBLISH=0 CLEANUP=0 CHECK_ONLY=0 ACK_PUBLIC_WINDOWS=0 STAGE_ONLY=0 FROM_STAGE=0 PQ_DIR=""
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:-}"; shift 2 ;;
    --linux-dir) LINUX_DIR="${2:-}"; shift 2 ;;
    --windows-dir) WINDOWS_DIR="${2:-}"; shift 2 ;;
    --windows-artifact-id) WINDOWS_ARTIFACT_ID="${2:-}"; shift 2 ;;
    --linux-arches) LINUX_ARCHES="${2-}"; shift 2 ;;
    --out) OUT="${2:-}"; shift 2 ;;
    --app) APP="${2:-}"; shift 2 ;;
    --target) TARGET="${2:-}"; shift 2 ;;
    --rehearsal) REHEARSAL=1; shift ;;
    --publish) PUBLISH=1; shift ;;
    --ack-public-windows-installer) ACK_PUBLIC_WINDOWS=1; shift ;;
    --publish-target) PUBLISH_TARGET="${2-}"; shift 2 ;;
    --cleanup) CLEANUP=1; shift ;;
    --check-args) CHECK_ONLY=1; shift ;;
    --select-dmg) SELECT_DMG="${2:-}"; shift 2 ;;
    --policy-min) POLICY_MIN="${2-}"; shift 2 ;;
    --stage-only) STAGE_ONLY=1; shift ;;
    --from-stage) FROM_STAGE=1; shift ;;
    --pq-dir) PQ_DIR="${2-}"; shift 2 ;;
    -h|--help) show_help; exit 0 ;;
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
[ -n "$OUT" ] || die "--out <dir>"
[ -n "$TARGET" ] || die "--target <full 40-character commit SHA>"
[[ "$TARGET" =~ ^[0-9a-f]{40}$ ]] || die "--target must be a full 40-character lowercase commit SHA (got '$TARGET')"
TARGET_SHA="$TARGET"
validate_windows_pair() {
  local dir="$1" expected_version="$2" label="$3" expected_run_id="${4:-}" expected_run_attempt="${5:-}" error
  [ ! -L "$dir/$WINDOWS_FILE" ] || die "$label $WINDOWS_FILE must not be a symlink"
  [ ! -L "$dir/$WINDOWS_MANIFEST" ] || die "$label $WINDOWS_MANIFEST must not be a symlink"
  [ -s "$dir/$WINDOWS_FILE" ] || die "no nonempty $dir/$WINDOWS_FILE"
  [ -f "$dir/$WINDOWS_MANIFEST" ] || die "no $dir/$WINDOWS_MANIFEST"
  error="$(python3 - "$dir/$WINDOWS_MANIFEST" "$dir/$WINDOWS_FILE" "$expected_version" "$TARGET_SHA" "$WINDOWS_TARGET" "$WINDOWS_FILE" "$expected_run_id" "$expected_run_attempt" <<'PY'
import hashlib, json, re, sys

manifest_path, installer_path, version, commit, target, filename, expected_run_id, expected_run_attempt = sys.argv[1:]
try:
    with open(manifest_path, encoding="utf-8") as f:
        doc = json.load(f)
except Exception as e:
    print(f"Windows provenance manifest is not valid JSON: {e}")
    raise SystemExit(1)
fields = ["version", "commit", "runId", "runAttempt", "target", "filename", "sha256", "stage", "sidecarsRun", "unpinned"]
if not isinstance(doc, dict) or set(doc) != set(fields):
    print("Windows provenance manifest fields must be exactly version, commit, runId, runAttempt, target, filename, sha256, stage, sidecarsRun, unpinned")
    raise SystemExit(1)
# REVIEWER-4 on #1605: a release-windows run is a release candidate only when it bundled the
# PINNED runtime-deps bytes of every sidecar it built nothing for: dry_run_stage pinned, no
# sidecars reused from another run, and no sidecar without a Windows pin. A dry_run_stage=build
# probe at TARGET is otherwise indistinguishable from the candidate in the runs API.
if doc["stage"] != "pinned":
    print(f"Windows provenance manifest stage {doc['stage']!r}, expected 'pinned' (a build-stage probe is never a release candidate)")
    raise SystemExit(1)
if doc["sidecarsRun"] != "":
    print("Windows provenance manifest sidecarsRun must be empty (sidecars reused from another run are not a release candidate)")
    raise SystemExit(1)
if not isinstance(doc["unpinned"], list):
    print("Windows provenance manifest unpinned must be an empty list")
    raise SystemExit(1)
if doc["unpinned"]:
    print("Windows provenance manifest lists unpinned sidecars: " + ", ".join(map(str, doc["unpinned"])) + " (every sidecar must be its pinned bytes)")
    raise SystemExit(1)
if not isinstance(doc["version"], str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", doc["version"]):
    print("Windows provenance manifest version must be x.y.z")
    raise SystemExit(1)
if version and doc["version"] != version:
    print(f"Windows provenance manifest version {doc['version']}, expected {version}")
    raise SystemExit(1)
if not isinstance(doc["commit"], str) or not re.fullmatch(r"[0-9a-f]{40}", doc["commit"]):
    print("Windows provenance manifest commit must be a full 40-character SHA")
    raise SystemExit(1)
if doc["commit"] != commit:
    print(f"Windows provenance manifest commit {doc['commit']}, expected {commit}")
    raise SystemExit(1)
if isinstance(doc["runId"], bool) or not isinstance(doc["runId"], int) or doc["runId"] < 1:
    print("Windows provenance manifest runId must be a positive integer")
    raise SystemExit(1)
if expected_run_id and str(doc["runId"]) != expected_run_id:
    print(f"Windows provenance manifest runId {doc['runId']}, expected {expected_run_id}")
    raise SystemExit(1)
if isinstance(doc["runAttempt"], bool) or not isinstance(doc["runAttempt"], int) or doc["runAttempt"] < 1:
    print("Windows provenance manifest runAttempt must be a positive integer")
    raise SystemExit(1)
if expected_run_attempt and str(doc["runAttempt"]) != expected_run_attempt:
    print(f"Windows provenance manifest runAttempt {doc['runAttempt']}, expected {expected_run_attempt}")
    raise SystemExit(1)
if doc["target"] != target:
    print(f"Windows provenance manifest target {doc['target']}, expected {target}")
    raise SystemExit(1)
if doc["filename"] != filename:
    print(f"Windows provenance manifest filename {doc['filename']}, expected {filename}")
    raise SystemExit(1)
if not isinstance(doc["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", doc["sha256"]):
    print("Windows provenance manifest SHA-256 must be 64 lowercase hexadecimal characters")
    raise SystemExit(1)
with open(installer_path, "rb") as f:
    digest = hashlib.sha256()
    for chunk in iter(lambda: f.read(1024 * 1024), b""):
        digest.update(chunk)
    actual = digest.hexdigest()
if doc["sha256"] != actual:
    print(f"Windows provenance manifest SHA-256 {doc['sha256']} does not match local bytes {actual}")
    raise SystemExit(1)
PY
  )" || die "$error"
}
# end validate_windows_pair
# L0-WP23: Windows joins the feed only when the release names it. The #777 artifact identity and
# provenance checks apply to that opt-in handoff; a release without it honestly omits Windows.
WIN_FILES=()
if [ -n "$WINDOWS_DIR" ]; then
  [ -d "$WINDOWS_DIR" ] || die "--windows-dir $WINDOWS_DIR is not a directory"
  [ -n "$WINDOWS_ARTIFACT_ID" ] || die "--windows-artifact-id <digits> is required with --windows-dir"
  [[ "$WINDOWS_ARTIFACT_ID" =~ ^[0-9]+$ ]] || die "--windows-artifact-id must be digits (got '$WINDOWS_ARTIFACT_ID')"
  WIN_FILES=("$WINDOWS_FILE")
  PLATFORMS+=(windows-x86_64)
  WINDOWS_CHECK_VERSION="$VERSION"
  [ "$REHEARSAL" -eq 0 ] || WINDOWS_CHECK_VERSION=""
  validate_windows_pair "$WINDOWS_DIR" "$WINDOWS_CHECK_VERSION" "supplied Windows handoff"
else
  [ -z "$WINDOWS_ARTIFACT_ID" ] || die "--windows-artifact-id is only valid with --windows-dir"
fi
# A Tauri v2 NSIS updater payload is the complete installer. Publishing its feed entry therefore
# makes the installer public even when a separately staged installer object remains private.
if [ "$ACK_PUBLIC_WINDOWS" -eq 1 ] && { [ "$PUBLISH" -eq 0 ] || [ -z "$WINDOWS_DIR" ]; }; then
  die "--ack-public-windows-installer is only valid with --publish and --windows-dir"
fi
if [ "$PUBLISH" -eq 1 ] && [ -n "$WINDOWS_DIR" ] && [ "$ACK_PUBLIC_WINDOWS" -eq 0 ]; then
  die "--publish with --windows-dir requires --ack-public-windows-installer because public Windows updater URLs expose the complete NSIS installer"
fi
# Every update file signed and shipped beside the macOS tarball (bash-3.2 safe for an empty WIN_FILES).
SIGNED_FILES=("${LINUX_FILES[@]}" ${WIN_FILES[@]+"${WIN_FILES[@]}"})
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
# G-SS1: the two-phase release. PQ_GATE: the versions the app checks both halves of every update
# for (scripts/ci/pq-release-keys.mjs gateApplies: x.y.z with major > 0 or minor >= 6).
PQ_GATE=0
python3 -c "import sys;a,b,c=map(int,sys.argv[1].split('.'));sys.exit(0 if a>0 or b>=6 else 1)" "$VERSION" && PQ_GATE=1
if [ "$STAGE_ONLY" -eq 1 ]; then
  [ "$PUBLISH" -eq 0 ] || die "--stage-only publishes nothing; drop --publish (it belongs to the --from-stage run)"
  [ "$FROM_STAGE" -eq 0 ] || die "--stage-only and --from-stage are the two phases; pass one"
  [ -z "$PQ_DIR" ] || die "--pq-dir belongs to the --from-stage run (the stage writes the files the PQ signatures cover)"
  [ "$CLEANUP" -eq 0 ] || die "--cleanup belongs to a publishing run"
fi
[ -z "$PQ_DIR" ] || [ "$FROM_STAGE" -eq 1 ] || die "--pq-dir needs --from-stage: the PQ signatures cover a stage's exact files"
if [ "$FROM_STAGE" -eq 1 ]; then
  [ -n "$PQ_DIR" ] || [ "$PQ_GATE" -eq 0 ] || die "a $VERSION feed needs its PQ signatures: --from-stage --pq-dir <dir>"
  [ -z "$PQ_DIR" ] || [ -d "$PQ_DIR" ] || die "--pq-dir $PQ_DIR is not a directory"
fi
if [ "$PUBLISH" -eq 1 ] && [ "$REHEARSAL" -eq 0 ] && [ "$PQ_GATE" -eq 1 ] && [ -z "$PQ_DIR" ]; then
  die "a $VERSION release publishes only with the feed's PQ signatures: run --stage-only, sign the staged files, then --from-stage --pq-dir <dir> --publish"
fi
if [ "$CHECK_ONLY" -eq 1 ]; then
  if [ "$STAGE_ONLY" -eq 1 ]; then say "stage only: steps 1-5 and STAGE.json in --out; nothing is published"; fi
  if [ "$FROM_STAGE" -eq 1 ]; then say "from the stage in --out: nothing rebuilt; $([ -n "$PQ_DIR" ] && echo "PQ signatures from $PQ_DIR merged into latest.json before SHA256SUMS" || echo "no PQ signatures (version $VERSION is not gated)")"; fi
  if [ -n "$POLICY_MIN" ]; then say "update policy: minimum $POLICY_MIN, signed with the updater key at release time, embedded in latest.json"; fi
  if [ -n "$WINDOWS_DIR" ]; then
    say "Windows x86_64: $WINDOWS_FILE from $TARGET_SHA (provenance and SHA-256 verified)"
    if [ "$REHEARSAL" -eq 1 ]; then say "Windows manifest version validation deferred until the rehearsal app version is read"; fi
  fi
  if [ "$ACK_PUBLIC_WINDOWS" -eq 1 ]; then say "owner acknowledged that public Windows updater URLs expose the complete NSIS installer"; fi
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

# The ceremony is for this exact reviewed checkout. Untracked staging is allowed, but no tracked
# byte may differ from TARGET_SHA; both checks precede build, network artifact use and key access.
ACTUAL_HEAD="$(GIT_MASTER=1 git -C "$ROOT" rev-parse HEAD)"
[ "$ACTUAL_HEAD" = "$TARGET_SHA" ] || die "checkout HEAD $ACTUAL_HEAD is not --target $TARGET_SHA"
GIT_MASTER=1 git -C "$ROOT" diff --quiet || die "checkout has tracked unstaged changes"
GIT_MASTER=1 git -C "$ROOT" diff --cached --quiet || die "checkout has tracked staged changes"

if [ "$REHEARSAL" -eq 1 ]; then
  [ -d "$APP" ] || die "no app at $APP"
  APP_VERSION="$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist" 2>/dev/null)" ||
    die "no CFBundleShortVersionString in $APP"
else
  APP_VERSION="$VERSION"
fi
if [ -n "$WINDOWS_DIR" ]; then
  validate_windows_pair "$WINDOWS_DIR" "$APP_VERSION" "supplied Windows handoff"
fi

[ ! -L "$OUT" ] || die "--out $OUT must not be a symlink"
if [ "$FROM_STAGE" -eq 1 ]; then
  [ -f "$OUT/STAGE.json" ] || die "--from-stage: $OUT holds no STAGE.json (run --stage-only first)"
else
  mkdir -p "$OUT"
  [ -z "$(ls -A "$OUT")" ] || die "--out $OUT is not empty"
fi
OUT="$(cd "$OUT" && pwd)"
chmod 700 "$OUT"
WORK="$OUT/.work"
mkdir -p "$WORK"
chmod 700 "$WORK"

gh auth status >/dev/null 2>&1 || die "gh is not signed in"
if [ -n "$WINDOWS_DIR" ]; then
ARTIFACT_JSON="$WORK/windows-artifact.json"
RUN_JSON="$WORK/windows-run.json"
JOBS_JSON="$WORK/windows-run-jobs.json"
ARTIFACT_ZIP="$WORK/windows-artifact.zip"
gh api -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10' \
  "repos/$REPO_SLUG/actions/artifacts/$WINDOWS_ARTIFACT_ID" > "$ARTIFACT_JSON" ||
  die "cannot read GitHub Actions artifact $WINDOWS_ARTIFACT_ID"
python3 - "$ARTIFACT_JSON" "$WINDOWS_ARTIFACT_ID" "$TARGET_SHA" "$WORK/windows-artifact-fields" <<'PY' ||
import json, re, sys
doc = json.load(open(sys.argv[1]))
artifact_id, target, out = int(sys.argv[2]), sys.argv[3], sys.argv[4]
if doc.get("id") != artifact_id:
    raise SystemExit(f"artifact id {doc.get('id')}, expected {artifact_id}")
name = doc.get("name")
if not isinstance(name, str) or not re.fullmatch(r"citrate-core-windows-x64-[A-Za-z0-9._-]+", name):
    raise SystemExit(f"artifact name {name!r} does not match citrate-core-windows-x64-<label>")
if doc.get("expired") is not False:
    raise SystemExit("artifact is expired or expiry state is missing")
digest = doc.get("digest")
if not isinstance(digest, str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
    raise SystemExit("artifact digest must be sha256:<64 lowercase hexadecimal characters>")
workflow_run = doc.get("workflow_run")
if not isinstance(workflow_run, dict) or not isinstance(workflow_run.get("id"), int):
    raise SystemExit("artifact has no workflow run identity")
if workflow_run.get("head_sha") != target:
    raise SystemExit(f"artifact workflow head_sha {workflow_run.get('head_sha')}, expected {target}")
with open(out, "w", encoding="ascii") as f:
    f.write(f"{workflow_run['id']}\n{digest[7:]}\n{name}\n")
PY
  die "GitHub Actions artifact $WINDOWS_ARTIFACT_ID failed metadata validation"
WINDOWS_RUN_ID="$(sed -n '1p' "$WORK/windows-artifact-fields")"
WINDOWS_ARCHIVE_SHA="$(sed -n '2p' "$WORK/windows-artifact-fields")"
WINDOWS_ARTIFACT_NAME="$(sed -n '3p' "$WORK/windows-artifact-fields")"
gh api -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10' \
  "repos/$REPO_SLUG/actions/runs/$WINDOWS_RUN_ID" > "$RUN_JSON" ||
  die "cannot read GitHub Actions run $WINDOWS_RUN_ID"
python3 - "$RUN_JSON" "$WINDOWS_RUN_ID" "$TARGET_SHA" "$REPO_SLUG" "$WORK/windows-run-attempt" <<'PY' ||
import json, sys
doc = json.load(open(sys.argv[1]))
run_id, target, repo, out = int(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5]
if doc.get("id") != run_id:
    raise SystemExit(f"run id {doc.get('id')}, expected {run_id}")
if (doc.get("repository") or {}).get("full_name") != repo:
    raise SystemExit(f"run repository must be {repo}")
if doc.get("path") != ".github/workflows/release-windows.yml":
    raise SystemExit("workflow path must be .github/workflows/release-windows.yml")
if doc.get("status") != "completed" or doc.get("conclusion") != "success":
    raise SystemExit("workflow run must be completed successfully")
if doc.get("head_sha") != target:
    raise SystemExit(f"workflow run head_sha {doc.get('head_sha')}, expected {target}")
run_attempt = doc.get("run_attempt")
if isinstance(run_attempt, bool) or not isinstance(run_attempt, int) or run_attempt < 1:
    raise SystemExit("workflow run_attempt must be a positive integer")
with open(out, "w", encoding="ascii") as f:
    f.write(f"{run_attempt}\n")
PY
  die "GitHub Actions run $WINDOWS_RUN_ID failed identity validation"
WINDOWS_RUN_ATTEMPT="$(sed -n '1p' "$WORK/windows-run-attempt")"
gh api --paginate --slurp -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10' \
  "repos/$REPO_SLUG/actions/runs/$WINDOWS_RUN_ID/attempts/$WINDOWS_RUN_ATTEMPT/jobs?per_page=100" > "$JOBS_JSON" ||
  die "cannot list GitHub Actions jobs for run $WINDOWS_RUN_ID attempt $WINDOWS_RUN_ATTEMPT"
validate_windows_smoke_jobs() {
python3 - "$1" <<'PY'
import json, sys
try:
    with open(sys.argv[1], encoding="utf-8") as source:
        pages = json.load(source)
except Exception as exc:
    raise SystemExit(f"workflow jobs returned invalid JSON: {exc}")
if not isinstance(pages, list) or not pages:
    raise SystemExit("workflow jobs must contain at least one paginated response")
jobs = []
for page in pages:
    if not isinstance(page, dict) or not isinstance(page.get("jobs"), list):
        raise SystemExit("each workflow jobs page must contain a jobs array")
    jobs.extend(page["jobs"])
if not jobs:
    raise SystemExit("workflow jobs response contains no jobs")
for job in jobs:
    if not isinstance(job, dict) or not isinstance(job.get("name"), str) or not job["name"]:
        raise SystemExit("every workflow job must have a nonempty name")
for required in ("smoke test (windows-2022)", "smoke test (windows-2025)"):
    matches = [job for job in jobs if job["name"] == required]
    if len(matches) != 1:
        raise SystemExit(f"expected exactly one {required!r} job, found {len(matches)}")
    job = matches[0]
    if job.get("status") != "completed" or job.get("conclusion") != "success":
        raise SystemExit(f"job {required!r} must be completed successfully")
PY
}
# end validate_windows_smoke_jobs
validate_windows_smoke_jobs "$JOBS_JSON" ||
  die "GitHub Actions run $WINDOWS_RUN_ID attempt $WINDOWS_RUN_ATTEMPT failed Windows smoke-job validation"
WINDOWS_ARCHIVE_HEADERS="$WORK/windows-artifact-archive.headers"
GITHUB_API_TOKEN="$(gh auth token)" || die "cannot read the authenticated GitHub token"
case "$GITHUB_API_TOKEN" in
  ""|*[!A-Za-z0-9_]*)
    unset GITHUB_API_TOKEN
    die "authenticated GitHub token contains unsafe curl-config characters" ;;
esac
WINDOWS_ARCHIVE_API_CODE=""
if ! WINDOWS_ARCHIVE_API_CODE="$({
  printf 'url = "https://api.github.com/repos/%s/actions/artifacts/%s/zip"\n' "$REPO_SLUG" "$WINDOWS_ARTIFACT_ID"
  printf 'header = "Accept: application/vnd.github+json"\n'
  printf 'header = "X-GitHub-Api-Version: 2026-03-10"\n'
  printf 'header = "Authorization: Bearer %s"\n' "$GITHUB_API_TOKEN"
} | curl --config - --proto '=https' --tlsv1.2 --fail --silent --show-error \
  --max-redirs 0 --dump-header "$WINDOWS_ARCHIVE_HEADERS" --output /dev/null \
  --write-out '%{http_code}')"; then
  unset GITHUB_API_TOKEN
  die "cannot request GitHub Actions artifact $WINDOWS_ARTIFACT_ID archive redirect"
fi
unset GITHUB_API_TOKEN
[ "$WINDOWS_ARCHIVE_API_CODE" = "302" ] ||
  die "GitHub Actions artifact archive endpoint answered $WINDOWS_ARCHIVE_API_CODE, expected 302"
WINDOWS_ARCHIVE_URL="$(python3 - "$WINDOWS_ARCHIVE_HEADERS" <<'PY'
import sys
from urllib.parse import urlsplit

lines = open(sys.argv[1], "rb").read().splitlines()
locations = []
for line in lines:
    if line.lower().startswith(b"location:"):
        locations.append(line.split(b":", 1)[1].strip().decode("ascii", "strict"))
if len(locations) != 1:
    raise SystemExit(f"archive response must contain exactly one Location header, found {len(locations)}")
url = locations[0]
if any(ord(c) < 0x20 or ord(c) == 0x7f for c in url) or '"' in url or "\\" in url:
    raise SystemExit("archive Location contains unsafe characters")
parsed = urlsplit(url)
host = (parsed.hostname or "").lower()
try:
    port = parsed.port
except ValueError as error:
    raise SystemExit(f"archive Location has an invalid port: {error}")
if parsed.scheme != "https":
    raise SystemExit("archive Location must use HTTPS")
if parsed.username is not None or parsed.password is not None:
    raise SystemExit("archive Location must not contain credentials")
if parsed.fragment:
    raise SystemExit("archive Location must not contain a fragment")
if port not in (None, 443):
    raise SystemExit("archive Location must use the default HTTPS port")
if not parsed.path or not parsed.path.startswith("/"):
    raise SystemExit("archive Location must contain an absolute path")
if not (host.endswith(".blob.core.windows.net") or host == "results-receiver.actions.githubusercontent.com"):
    raise SystemExit(f"archive Location host {host!r} is not an approved GitHub Actions storage host")
print(url)
PY
)" || die "GitHub Actions artifact archive redirect is unsafe"
STORAGE_CODE=""
if ! STORAGE_CODE="$({
  printf 'url = "%s"\n' "$WINDOWS_ARCHIVE_URL"
} | curl --config - --proto '=https' --tlsv1.2 --fail --silent --show-error \
  --max-redirs 0 --output "$ARTIFACT_ZIP" --write-out '%{http_code}')"; then
  unset WINDOWS_ARCHIVE_URL
  rm -f "$ARTIFACT_ZIP"
  die "cannot download GitHub Actions artifact $WINDOWS_ARTIFACT_ID from approved storage"
fi
unset WINDOWS_ARCHIVE_URL
[ "$STORAGE_CODE" = "200" ] || {
  rm -f "$ARTIFACT_ZIP"
  die "GitHub Actions artifact storage answered $STORAGE_CODE, expected 200"
}
python3 - "$ARTIFACT_ZIP" "$WINDOWS_ARCHIVE_SHA" <<'PY' ||
import hashlib, sys
digest = hashlib.sha256()
with open(sys.argv[1], "rb") as f:
    for chunk in iter(lambda: f.read(1024 * 1024), b""):
        digest.update(chunk)
if digest.hexdigest() != sys.argv[2]:
    raise SystemExit(f"downloaded artifact digest sha256:{digest.hexdigest()}, expected sha256:{sys.argv[2]}")
PY
  die "downloaded artifact does not match its API-reported sha256 digest"

WINDOWS_SOURCE="$WORK/windows-authenticated"
mkdir -p "$WINDOWS_SOURCE"
chmod 700 "$WINDOWS_SOURCE"
python3 - "$ARTIFACT_ZIP" "$WINDOWS_SOURCE" "$WINDOWS_FILE" "$WINDOWS_MANIFEST" <<'PY' ||
import os, stat, sys, zipfile
archive, out, installer, manifest = sys.argv[1:]
want = {installer, manifest}
with zipfile.ZipFile(archive) as z:
    entries = [i for i in z.infolist() if not i.is_dir()]
    names = [i.filename for i in entries]
    if len(entries) != 2 or set(names) != want or len(set(names)) != 2:
        raise SystemExit(f"artifact must contain exactly {sorted(want)}, found {sorted(names)}")
    for info in entries:
        mode = info.external_attr >> 16
        if stat.S_ISLNK(mode):
            raise SystemExit(f"artifact member {info.filename} must not be a symlink")
        target = os.path.join(out, info.filename)
        with z.open(info) as src, open(target, "xb") as dst:
            while True:
                chunk = src.read(1024 * 1024)
                if not chunk:
                    break
                dst.write(chunk)
        os.chmod(target, 0o600)
PY
  die "GitHub Actions artifact $WINDOWS_ARTIFACT_ID is not the exact Windows handoff"
[ ! -L "$WINDOWS_SOURCE/$WINDOWS_FILE" ] || die "authenticated $WINDOWS_FILE must not be a symlink"
[ ! -L "$WINDOWS_SOURCE/$WINDOWS_MANIFEST" ] || die "authenticated $WINDOWS_MANIFEST must not be a symlink"
validate_windows_pair "$WINDOWS_SOURCE" "$APP_VERSION" "authenticated Windows handoff" "$WINDOWS_RUN_ID" "$WINDOWS_RUN_ATTEMPT"
cmp -s "$WINDOWS_DIR/$WINDOWS_FILE" "$WINDOWS_SOURCE/$WINDOWS_FILE" ||
  die "supplied Windows installer differs from authenticated artifact $WINDOWS_ARTIFACT_ID"
cmp -s "$WINDOWS_DIR/$WINDOWS_MANIFEST" "$WINDOWS_SOURCE/$WINDOWS_MANIFEST" ||
  die "supplied Windows manifest differs from authenticated artifact $WINDOWS_ARTIFACT_ID"
WINDOWS_EXPECTED_SHA="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["sha256"])' "$WINDOWS_SOURCE/$WINDOWS_MANIFEST")"
chmod 500 "$WINDOWS_SOURCE"
chmod 400 "$WINDOWS_SOURCE/$WINDOWS_FILE" "$WINDOWS_SOURCE/$WINDOWS_MANIFEST"
say "authenticated Windows artifact $WINDOWS_ARTIFACT_ID ($WINDOWS_ARTIFACT_NAME) from successful run $WINDOWS_RUN_ID"
fi

# No updater key or passphrase is touched until the checkout and downloaded handoff are bound.
security find-identity -v -p codesigning | grep -qF "\"$IDENTITY\"" || die "signing identity not in the keychain: $IDENTITY"
xcrun notarytool history --keychain-profile "$NOTARY_PROFILE" >/dev/null 2>&1 || die "notarytool profile '$NOTARY_PROFILE' does not work"
CONF_PUBKEY="$(python3 -c "import json;print(json.load(open('$ROOT/src-tauri/tauri.conf.json'))['plugins']['updater']['pubkey'])")"
[ "$CONF_PUBKEY" = "$V052_UPDATER_PUBKEY" ] || die "tauri.conf.json's updater pubkey is not the one 0.5.2 installs trust; refusing to sign a release they cannot accept"
[ -f "$KEY_FILE" ] || die "no updater key at $KEY_FILE"
security find-generic-password -s "$KEY_ITEM" -a citrate-updater >/dev/null 2>&1 || die "no updater key passphrase in the keychain ($KEY_ITEM)"
command -v minisign >/dev/null || die "minisign is needed to verify each signature against the pinned key (brew install minisign)"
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
# The release points at the same full commit SHA already bound to the authenticated Windows handoff.
gh api "repos/$REPO_SLUG/commits/$TARGET_SHA" >/dev/null 2>&1 ||
  die "GitHub has no commit $TARGET_SHA; push the release commit first (or pass --target <a pushed commit>)"

tauri() { (cd "$ROOT" && npx --no-install tauri "$@"); }
tauri --version >/dev/null 2>&1 || die "the Tauri CLI is not installed here (npm ci in $ROOT)"

file_sha256() {
  python3 - "$1" <<'PY'
import hashlib, sys
digest = hashlib.sha256()
with open(sys.argv[1], "rb") as f:
    for chunk in iter(lambda: f.read(1024 * 1024), b""):
        digest.update(chunk)
print(digest.hexdigest())
PY
}
verify_windows_output() {
  local boundary="$1" actual
  [ -n "$WINDOWS_DIR" ] || return 0
  [ ! -L "$OUT/$WINDOWS_FILE" ] || die "$WINDOWS_FILE became a symlink $boundary"
  [ -f "$OUT/$WINDOWS_FILE" ] || die "$WINDOWS_FILE is missing $boundary"
  actual="$(file_sha256 "$OUT/$WINDOWS_FILE")"
  [ "$actual" = "$WINDOWS_EXPECTED_SHA" ] || die "$WINDOWS_FILE changed $boundary ($actual, expected $WINDOWS_EXPECTED_SHA)"
}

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

# The pinned minisign updater key, and the Windows re-check every later boundary runs.
PUBKEY="$(python3 -c "import base64,sys;print(base64.b64decode(sys.argv[1]).decode().strip().splitlines()[-1])" "$V052_UPDATER_PUBKEY")"
verify_windows_ready() {
  local boundary="$1"
  [ -n "$WINDOWS_DIR" ] || return 0
  verify_windows_output "$boundary"
  [ -f "$OUT/$WINDOWS_FILE.sig" ] || die "$WINDOWS_FILE.sig is missing $boundary"
  base64 -d < "$OUT/$WINDOWS_FILE.sig" > "$WORK/$WINDOWS_FILE.recheck.minisig"
  minisign -V -q -P "$PUBKEY" -m "$OUT/$WINDOWS_FILE" -x "$WORK/$WINDOWS_FILE.recheck.minisig" ||
    die "$WINDOWS_FILE.sig does not verify $boundary"
}
# G-SS1: STAGE.json binds a stage to its arguments and bytes. stage_fields prints the arguments part
# (the same for the stage and the --from-stage run, or the publish phase refuses).
stage_fields() {
  python3 - "$VERSION" "$TAG" "$TARGET_SHA" "$REHEARSAL" "$PUBLISH_TARGET" "$SHIPPED" "${WINDOWS_ARTIFACT_ID:-}" "${POLICY_MIN:-}" <<'PY'
import hashlib, json, os, sys
v, tag, target, reh, pt, shipped, win, pmin = sys.argv[1:]
notes = os.environ.get("RELEASE_NOTES", "")
print(json.dumps({"format": "citrate-core release stage v1", "version": v, "tag": tag, "target": target,
                  "rehearsal": reh == "1", "publishTarget": pt, "linuxArches": shipped, "windowsArtifactId": win,
                  "policyMin": pmin, "notesSha256": hashlib.sha256(notes.encode()).hexdigest()}, sort_keys=True))
PY
}
# The sha256 of every regular file in --out (not .work, not STAGE.json), as JSON {name: sha256}.
stage_files() {
  python3 - "$OUT" <<'PY'
import hashlib, json, os, stat, sys
out = sys.argv[1]
files = {}
for n in sorted(os.listdir(out)):
    if n in (".work", "STAGE.json"):
        continue
    p = os.path.join(out, n)
    st = os.lstat(p)
    if not stat.S_ISREG(st.st_mode):
        raise SystemExit(f"{p} is not a regular file")
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    files[n] = h.hexdigest()
print(json.dumps(files, sort_keys=True))
PY
}

# The overlay the macOS release bundles with (release.yml uses the same file).
MAC_OVERLAY="$ROOT/src-tauri/tauri.bundle-lite.conf.json"
resign_and_check_app() {
  "$ROOT/scripts/macos-sidecar-entitlements.sh" resign "$APP" "$IDENTITY" "$MAC_OVERLAY" ||
    die "re-signing $APP_NAME with its entitlements failed"
  "$ROOT/scripts/macos-sidecar-entitlements.sh" check "$APP" "$MAC_OVERLAY" ||
    die "$APP_NAME's entitlements are wrong (the app must hold entitlements.plist, agent-node entitlements-node.plist (allow-jit only), every other sidecar entitlements-sidecar.plist)"
}
# A rehearsal's DMG: the given app at the volume root, signed.
rehearsal_dmg() {
  rm -rf "$WORK/dmg-src" && mkdir -p "$WORK/dmg-src"
  ditto "$APP" "$WORK/dmg-src/$APP_NAME"
  hdiutil create -quiet -volname "Citrate Core" -srcfolder "$WORK/dmg-src" -ov -format UDZO "$WORK/app.dmg"
  rm -rf "$WORK/dmg-src"
  codesign --force --timestamp --sign "$IDENTITY" "$WORK/app.dmg"
}

if [ "$FROM_STAGE" -eq 0 ]; then
# ---- 1. build (real) or the given app (rehearsal) -----------------------------------------------
if [ "$REHEARSAL" -eq 0 ]; then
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
  # L0-REQ-1 part 2, as release.yml: Tauri signs every externalBin with entitlements.plist, so the
  # sidecars would hold the app's microphone. Re-sign them with entitlements-sidecar.plist
  # (agent-node, which runs codex-acp: entitlements-node.plist, allow-jit only; ACP-061) and
  # re-seal the app with entitlements.plist, then check every binary (0.6.0 RC1 signed DMG, harness
  # run 49007412994: sign.entitlements failed on all eight sidecars).
  resign_and_check_app
  DMG_SRC="$(select_dmg "$BUNDLE")"
  cp "$DMG_SRC" "$WORK/app.dmg"
else
  say "1/7 rehearsal: codesigning the given app and making its DMG"
  [ -d "$APP" ] || die "no app at $APP"
  # APP_VERSION was read before artifact authentication and key access. A rehearsal tag is a
  # throwaway version; the app and Windows handoff both carry the packaged app's real version.
  say "1/7 the rehearsal app is version $APP_VERSION (tagged $TAG)"
  cp -R "$APP" "$WORK/$APP_NAME"
  APP="$WORK/$APP_NAME"
  codesign --force --deep --options runtime --timestamp --sign "$IDENTITY" "$APP"
  # --deep gives no binary the app's entitlements: re-sign as a release build is (main executable
  # with entitlements.plist, agent-node with entitlements-node.plist, every other sidecar with
  # entitlements-sidecar.plist), then check.
  resign_and_check_app
  rehearsal_dmg
fi
# The built (or given) app carries every sidecar and every staged resource, read from its
# Contents/MacOS and Contents/Resources only: the app and its binaries are never run.
(cd "$ROOT" && node scripts/check-bundle.mjs app --app "$APP" --overlay src-tauri/tauri.bundle-lite.conf.json --target aarch64-apple-darwin) ||
  die "$APP_NAME is missing a sidecar or a resource, or carries a stale one (see check-bundle above)"
codesign --verify --deep --strict "$APP" || die "the app's signature does not verify"
check_app_version "$APP"
check_dmg_version "$WORK/app.dmg"

# ---- 2. notarize and staple ------------------------------------------------------------------
# notarize <file> <json out>: submit, wait, and require Accepted.
notarize() {
  local status
  xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait --output-format json > "$2"
  status="$(python3 -c "import json,sys;print(json.load(open(sys.argv[1])).get('status',''))" "$2")"
  [ "$status" = "Accepted" ] || die "notarization status '$status' for $(basename "$1") (see $2; xcrun notarytool log <id>)"
}
# As release.yml: the APP is notarized and stapled first, the DMG is rebuilt around the stapled app,
# then the DMG is notarized and stapled. Stapling only the DMG left the app inside it without a
# ticket (0.6.0 RC1 signed DMG, harness run 49007412994: notarization.staple failed on the app).
say "2/7 notarizing the app (this waits for Apple)"
rm -f "$WORK/app-notarize.zip"
ditto -c -k --keepParent "$APP" "$WORK/app-notarize.zip"
notarize "$WORK/app-notarize.zip" "$WORK/notary-app.json"
rm -f "$WORK/app-notarize.zip"
xcrun stapler staple "$APP" >/dev/null
xcrun stapler validate "$APP" >/dev/null || die "the app ticket does not validate"
say "2/7 rebuilding the DMG around the stapled app"
if [ "$REHEARSAL" -eq 0 ]; then
  "$ROOT/scripts/macos-sidecar-entitlements.sh" dmg-replace "$WORK/app.dmg" "$APP" "$IDENTITY"
else
  rehearsal_dmg
fi
check_dmg_version "$WORK/app.dmg"
say "2/7 notarizing the DMG (this waits for Apple)"
notarize "$WORK/app.dmg" "$WORK/notary.json"
xcrun stapler staple "$WORK/app.dmg" >/dev/null
xcrun stapler validate "$WORK/app.dmg" >/dev/null || die "the DMG ticket does not validate"
spctl -a -t exec -vv "$APP" 2>&1 | grep -q "source=Notarized Developer ID" || die "Gatekeeper does not accept the app as Notarized Developer ID"

# ---- 3. update files -------------------------------------------------------------------------
say "3/7 update files"
cp "$WORK/app.dmg" "$OUT/Citrate-Core_${VERSION}_aarch64.dmg"
# The update tarball is made from the STAPLED app (tauri build's own tarball predates the staple).
COPYFILE_DISABLE=1 tar -C "$(dirname "$APP")" -czf "$OUT/Citrate-Core.app.tar.gz" "$APP_NAME"
for f in "${LINUX_FILES[@]}"; do cp "$LINUX_DIR/$f" "$OUT/$f"; done
if [ -n "$WINDOWS_DIR" ]; then
  cp "$WINDOWS_SOURCE/$WINDOWS_FILE" "$OUT/$WINDOWS_FILE"
  chmod 600 "$OUT/$WINDOWS_FILE"
fi

# ---- 4. sign the update files with the v2 updater key, and verify against the pinned key --------
say "4/7 signing the update files (tauri signer sign) and verifying each against the pinned key"
# One release time: the feed's pub_date and the update policy's issuedAt.
RELEASE_TS="$(date -u +%s)"
sign_update_file() (
  local file="$1"
  TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY_FILE")"
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(security find-generic-password -s "$KEY_ITEM" -a citrate-updater -w)"
  export TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
  tauri signer sign "$file" >/dev/null
)
# 0.5.4: the policy file is written BEFORE the key subshell (#698 review), with the key variables
# removed from node's environment even if the caller's shell had them, so node never sees the key.
if [ -n "$POLICY_MIN" ]; then
  rm -f "$OUT/update-policy.json" "$OUT/update-policy.json.sig"
  (cd "$ROOT" && env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
    node scripts/updater-feed.mjs policy --min "$POLICY_MIN" --issued-at "$RELEASE_TS" \
    --reason "Citrate Core $POLICY_MIN or later is required" --out "$OUT/update-policy.json") >/dev/null
  [ -f "$OUT/update-policy.json" ] || die "updater-feed.mjs wrote no update-policy.json"
fi
# Remove stale outputs before any secret-bearing process. Each signer invocation gets its own
# short-lived subshell; no rm, loop, node process or other external utility inherits the key.
for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do rm -f "$OUT/$f.sig"; done
if [ -n "$POLICY_MIN" ]; then rm -f "$OUT/update-policy.json.sig"; fi
verify_windows_output "before updater-key access"
for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do sign_update_file "$OUT/$f"; done
if [ -n "$POLICY_MIN" ]; then sign_update_file "$OUT/update-policy.json"; fi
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

if [ "$STAGE_ONLY" -eq 1 ]; then
  verify_windows_ready "before the stage record"
  python3 - "$OUT/STAGE.json" "$(stage_fields)" "$(stage_files)" <<'PY'
import json, sys
path, fields, files = sys.argv[1], json.loads(sys.argv[2]), json.loads(sys.argv[3])
fields["files"] = files
with open(path, "x") as f:
    json.dump(fields, f, indent=2, sort_keys=True)
    f.write("\n")
PY
  say "STAGED in $OUT: $(python3 -c "import json,sys;print(len(json.load(open(sys.argv[1]))['files']))" "$OUT/STAGE.json") files recorded in STAGE.json; latest.json carries no pq yet"
  say "next: sign these exact update files with the updater PQ keys (one <platform>.pq.json per feed platform), then re-run with --from-stage --pq-dir <dir>"
  exit 0
fi
else
# ---- from a stage (G-SS1): nothing rebuilt or re-signed; the stage must be this release, unchanged --
say "1-5/7 from the stage in $OUT (nothing rebuilt)"
# A publish phase that stopped after merging (a failed upload) may be re-run: the staged, unsigned
# latest.json is kept in .work on the first run and restored here; SHA256SUMS is rewritten in step 6.
[ -f "$WORK/latest.staged.json" ] || cp -p "$OUT/latest.json" "$WORK/latest.staged.json"
cp "$WORK/latest.staged.json" "$OUT/latest.json"
rm -f "$OUT/SHA256SUMS"
python3 - "$OUT/STAGE.json" "$(stage_fields)" "$(stage_files)" <<'PY' || die "the stage in $OUT is not this release's, or a staged file changed (see above)"
import json, sys
stage, fields, files = json.load(open(sys.argv[1])), json.loads(sys.argv[2]), json.loads(sys.argv[3])
bad = [f"{k}: staged {stage.get(k)!r}, now {v!r}" for k, v in fields.items() if stage.get(k) != v]
want = stage.get("files") or {}
bad += [f"{n}: missing" for n in want if n not in files]
bad += [f"{n}: not in the stage" for n in files if n not in want]
bad += [f"{n}: sha256 {files[n]} is not the staged {want[n]}" for n in want if n in files and files[n] != want[n]]
if not want or "latest.json" not in want:
    bad.append("the stage records no latest.json")
for b in bad:
    print(f"release-local: stage mismatch: {b}", file=sys.stderr)
raise SystemExit(1 if bad else 0)
PY
for f in Citrate-Core.app.tar.gz "${SIGNED_FILES[@]}"; do
  [ -f "$OUT/$f" ] && [ -f "$OUT/$f.sig" ] || die "the stage has no $f or $f.sig"
  base64 -d < "$OUT/$f.sig" > "$WORK/$f.restage.minisig"
  minisign -V -q -P "$PUBKEY" -m "$OUT/$f" -x "$WORK/$f.restage.minisig" || die "$f.sig does not verify against the pinned updater key"
done
NOTES="${RELEASE_NOTES:-Citrate Core $VERSION}"
if [ -n "$PQ_DIR" ]; then
  say "5/7 merging the feed's PQ signatures from $PQ_DIR (each verified against the pinned updater keys)"
  (cd "$ROOT" && node scripts/release/feed-pq.mjs merge --feed "$OUT/latest.json" --dir "$OUT" --pq-dir "$PQ_DIR" \
    --keys "$ROOT/src-tauri/src/lanes/l9/pq_release_keys.json") || die "the PQ signatures in $PQ_DIR do not verify; latest.json is unchanged"
fi
fi
# A 0.6.0+ feed that is published carries a PQ object on every platform that verifies against the
# pinned keys, checked once more here, right before the checksums cover latest.json.
if [ "$PQ_GATE" -eq 1 ] && [ -n "$PQ_DIR" ]; then
  (cd "$ROOT" && node scripts/release/feed-pq.mjs check --feed "$OUT/latest.json" --dir "$OUT" \
    --keys "$ROOT/src-tauri/src/lanes/l9/pq_release_keys.json") || die "latest.json's PQ signatures do not verify"
fi

# ---- 6. checksums ----------------------------------------------------------------------------
verify_windows_ready "before checksums"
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

# A real release may only advance the live feed. This runs after the local dist is complete but
# before the first upload or draft release creation; rehearsals use isolated tags/prefixes instead.
if [ "$REHEARSAL" -eq 0 ]; then
  if [ "$PUBLISH_TARGET" = "spaces" ]; then
    LIVE_FEED_URL="$CDN_PUBLIC/$UPD_PREFIX/latest.json"
  else
    LIVE_FEED_URL="https://github.com/$REPO_SLUG/releases/latest/download/latest.json"
  fi
  LIVE_CODE="$(curl -s -o "$WORK/live-feed.json" -w '%{http_code}' -L "$LIVE_FEED_URL")"
  [ "$LIVE_CODE" = "200" ] || die "live feed $LIVE_FEED_URL answers $LIVE_CODE; refusing to publish without a monotonicity check"
  LIVE_VERSION="$(python3 -c "import json;print(json.load(open('$WORK/live-feed.json')).get('version',''))")"
  [[ "$LIVE_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "live feed $LIVE_FEED_URL has invalid version '$LIVE_VERSION'"
  python3 - "$LIVE_VERSION" "$VERSION" <<'PY' ||
import sys
old, new = (tuple(map(int, value.split("."))) for value in sys.argv[1:])
raise SystemExit(0 if new > old else 1)
PY
    die "live feed version $LIVE_VERSION is not older than release $VERSION"
  say "live feed monotonicity: $LIVE_VERSION -> $VERSION"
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

  verify_windows_ready "before publication"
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
require_github_tag_absent() {
  local response="$WORK/github-tag-before.txt" errors="$WORK/github-tag-before.err" status
  if gh api --include -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10' \
    "repos/$REPO_SLUG/git/ref/tags/$TAG" > "$response" 2> "$errors"; then
    die "exact remote tag refs/tags/$TAG already exists"
  fi
  status="$(python3 - "$response" "$errors" <<'PY'
import re, sys
codes = []
for path in sys.argv[1:]:
    with open(path, encoding="utf-8", errors="replace") as response:
        for line in response:
            match = re.match(r"HTTP/\S+\s+(\d{3})(?:\s|$)", line.rstrip("\r\n"))
            if not match:
                match = re.search(r"\(HTTP (\d{3})\)", line)
            if match:
                codes.append(match.group(1))
if not codes:
    raise SystemExit(1)
print(codes[-1])
PY
)" || die "cannot verify remote tag refs/tags/$TAG: GitHub API/read failure without an HTTP status"
  [ "$status" = "404" ] || die "cannot verify remote tag refs/tags/$TAG: GitHub API answered HTTP $status"
}
# end require_github_tag_absent

verify_github_draft_metadata() {
  local releases_json="$WORK/github-draft-releases.json" error
  gh api --paginate --slurp -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10' \
    "repos/$REPO_SLUG/releases?per_page=100" > "$releases_json" ||
    die "cannot list GitHub releases to verify draft $TAG"
  error="$(python3 - "$releases_json" "$TAG" "$TARGET_SHA" <<'PY'
import json, sys
path, tag, target = sys.argv[1:]
try:
    with open(path, encoding="utf-8") as source:
        pages = json.load(source)
except Exception as exc:
    print(f"GitHub draft list returned invalid JSON: {exc}")
    raise SystemExit(1)
if not isinstance(pages, list) or any(not isinstance(page, list) for page in pages):
    print("GitHub draft list must be a paginated array of release arrays")
    raise SystemExit(1)
matches = [release for page in pages for release in page if isinstance(release, dict) and release.get("tag_name") == tag]
if len(matches) != 1:
    print(f"expected exactly one draft release with tag {tag}, found {len(matches)}")
    raise SystemExit(1)
draft = matches[0]
if draft.get("draft") is not True:
    print(f"release {tag} draft state is {draft.get('draft')!r}, expected true")
    raise SystemExit(1)
if draft.get("target_commitish") != target:
    print(f"draft target_commitish {draft.get('target_commitish')!r}, expected {target}")
    raise SystemExit(1)
PY
)" || die "$error"
}
# end verify_github_draft_metadata

require_github_release_absent() {
  local releases_json="$WORK/github-release-absence.json" error
  gh api --paginate --slurp -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10' \
    "repos/$REPO_SLUG/releases?per_page=100" > "$releases_json" ||
    die "cannot list GitHub releases to verify deletion of $TAG"
  error="$(python3 - "$releases_json" "$TAG" <<'PY'
import json, sys
path, tag = sys.argv[1:]
try:
    with open(path, encoding="utf-8") as source:
        pages = json.load(source)
except Exception as exc:
    print(f"GitHub release list returned invalid JSON: {exc}")
    raise SystemExit(1)
if not isinstance(pages, list) or any(not isinstance(page, list) for page in pages):
    print("GitHub release list must be a paginated array of release arrays")
    raise SystemExit(1)
matches = [release for page in pages for release in page if isinstance(release, dict) and release.get("tag_name") == tag]
if matches:
    print(f"release {tag} still exists after deletion")
    raise SystemExit(1)
PY
)" || die "$error"
}
# end require_github_release_absent

verify_github_tag_target() {
  local ref_json="$WORK/github-tag-after.json" error
  gh api -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2026-03-10' \
    "repos/$REPO_SLUG/git/ref/tags/$TAG" > "$ref_json" ||
    die "cannot resolve created remote tag refs/tags/$TAG"
  error="$(python3 - "$ref_json" "$TAG" "$TARGET_SHA" <<'PY'
import json, re, sys
path, tag, target = sys.argv[1:]
try:
    with open(path, encoding="utf-8") as source:
        doc = json.load(source)
except Exception as exc:
    print(f"created remote tag refs/tags/{tag} returned invalid JSON: {exc}")
    raise SystemExit(1)
expected_ref = f"refs/tags/{tag}"
if doc.get("ref") != expected_ref:
    print(f"created remote tag ref {doc.get('ref')!r}, expected {expected_ref}")
    raise SystemExit(1)
obj = doc.get("object")
kind = obj.get("type") if isinstance(obj, dict) else None
sha = obj.get("sha") if isinstance(obj, dict) else None
if kind != "commit":
    print(f"remote tag refs/tags/{tag} resolves to {kind or 'no object type'}, expected a lightweight commit ref")
    raise SystemExit(1)
if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-f]{40}", sha):
    print(f"remote tag refs/tags/{tag} has invalid commit SHA {sha!r}")
    raise SystemExit(1)
if sha != target:
    print(f"remote tag refs/tags/{tag} commit {sha} does not match --target {target}")
    raise SystemExit(1)
PY
)" || die "$error"
}
# end verify_github_tag_target

require_github_tag_absent
verify_windows_ready "before publication"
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

verify_github_draft_metadata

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
  # Close the asset-verification race: never let publication adopt a tag another process created
  # while the draft was being checked.
  require_github_tag_absent
  # Verified and still tagless: now, and only now, it becomes the release 0.5.2 installs read.
  gh release edit "$TAG" --repo "$REPO_SLUG" --draft=false --latest
  # Release publication owns tag creation under repository rules. Accept it only if the resulting
  # lightweight commit ref resolves exactly to the reviewed target.
  verify_github_tag_target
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
  # Rehearsal drafts never create a tag; verify both objects remain absent after deleting the draft.
  gh release delete "$TAG" --repo "$REPO_SLUG" --yes
  require_github_release_absent
  require_github_tag_absent
  say "rehearsal draft $TAG deleted"
fi
