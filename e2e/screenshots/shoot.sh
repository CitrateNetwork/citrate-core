#!/usr/bin/env bash
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
#
# shoot.sh: the one command that regenerates the docs screenshots of the real Citrate Core app.
#
#   e2e/screenshots/shoot.sh --host citrate-core-linux-build [--ref origin/main] [--release live|X.Y.Z]
#                            [--profile /root/citrate-shots-profile] [--out e2e/screenshots/out]
#   e2e/screenshots/shoot.sh --host H --sign-in --save-profile /root/citrate-shots-profile   (owner, once)
#   e2e/screenshots/shoot.sh --local ...     (already on the Linux host; same flags, no ssh)
#
# What it does, on the Linux build host, in a new folder it deletes afterwards:
#   1. ships the checkout of --ref (a git bundle; nothing is fetched from GitHub on the host);
#   2. downloads the Linux x86_64 .deb the live updater feed serves (or vX.Y.Z from the same CDN)
#      and verifies its signature against the updater key the app pins (fetch-feed-release.sh);
#   3. unless --release-only: builds the app executable of --ref (npm ci; tauri build --no-bundle)
#      and puts it in place of the package's, so the shots show --ref with the release's sidecars;
#   4. runs lib/run-local.sh: the real app on a private Xvfb display, driven by WebKitWebDriver;
#   5. copies out/ back (PNGs + manifest.json) and removes the host folder.
# Never run this on a Mac or a desktop session: it starts the app. It is meant for the build hosts.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
if [ "${SHOTS_HOST_RUN:-}" = 1 ]; then
  # Re-entered on the host by the workstation part below: the settings come from the environment.
  : "${SHOTS_DIR:?}" "${RELEASE:?}" "${RELEASE_ONLY:?}" "${SIGN_IN:?}" "${PHASE:?}"
  PROFILE="${PROFILE:-}" SAVE_PROFILE="${SAVE_PROFILE:-}"
  set -- --host-run
fi
HOST="" LOCAL=0 REF="${REF:-HEAD}" RELEASE="${RELEASE:-live}" PROFILE="${PROFILE:-}" OUT="$HERE/out" SIGN_IN="${SIGN_IN:-0}"
SAVE_PROFILE="${SAVE_PROFILE:-}" RELEASE_ONLY="${RELEASE_ONLY:-0}" PHASE="${PHASE:-all}" KEEP=0
while [ $# -gt 0 ]; do
  case "$1" in
    --host) HOST="$2"; shift 2 ;;
    --local) LOCAL=1; shift ;;
    --host-run) LOCAL=1; shift ;;
    --ref) REF="$2"; shift 2 ;;
    --release) RELEASE="$2"; shift 2 ;;
    --release-only) RELEASE_ONLY=1; shift ;;
    --profile) PROFILE="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --phase) PHASE="$2"; shift 2 ;;
    --sign-in) SIGN_IN=1; shift ;;
    --save-profile) SAVE_PROFILE="$2"; shift 2 ;;
    --keep) KEEP=1; shift ;;
    -h|--help) sed -n '5,22p' "$0"; exit 0 ;;
    *) echo "shoot.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
[ "$LOCAL" = 1 ] || [ -n "$HOST" ] || { echo "give --host <build host> (or --local on the host itself)" >&2; exit 2; }
[ "$SIGN_IN" = 0 ] || RELEASE_ONLY=1   # the sign-in needs only the app, not a branch build
# Every value below ends up in a URL or a remote command line: accept only the shapes they can have.
[[ "$RELEASE" = live || "$RELEASE" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "--release must be live or X.Y.Z" >&2; exit 2; }
for v in "$PROFILE" "$SAVE_PROFILE"; do
  [ -z "$v" ] || [[ "$v" =~ ^/root/citrate-shots-profile[A-Za-z0-9._-]*$ ]] ||
    { echo "a profile folder must be /root/citrate-shots-profile* (got '$v')" >&2; exit 2; }
done
case "$PHASE" in fresh|signed-in|all) ;; *) echo "--phase must be fresh, signed-in or all" >&2; exit 2 ;; esac
[ -z "$HOST" ] || [[ "$HOST" =~ ^[A-Za-z0-9._@-]+$ ]] || { echo "--host '$HOST' is not a plain ssh host name" >&2; exit 2; }

# ---- the part that runs on the Linux host --------------------------------------------------------
host_run() {
  # $1 = the run folder (holds core/ checked out at the ref)
  local D="$1"
  # Only a folder this script made: /root/citrate-shots-XXXXXX (remote) or $TMPDIR/citrate-shots.XXXXXX.
  case "$D" in
    /root/citrate-shots-??????|"${TMPDIR:-/tmp}"/citrate-shots.??????|/tmp/citrate-shots.??????) ;;
    *) echo "shoot.sh: '$D' is not a run folder this script made" >&2; return 2 ;;
  esac
  [ -d "$D/core" ] && [ ! -L "$D" ] || { echo "shoot.sh: '$D' holds no checkout" >&2; return 2; }
  cd "$D"
  mkdir -p shim
  if ! command -v minisign >/dev/null; then
    printf '#!/bin/sh\nexec python3 -I %s "$@"\n' "$D/core/e2e/screenshots/lib/minisign-verify.py" >shim/minisign
    chmod +x shim/minisign
  fi
  local feed=""
  [ "$RELEASE" = live ] || feed="file://$D/feed.json"
  if [ -n "$feed" ]; then
    curl -fsSL --retry 3 -o feed.json "https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/v$RELEASE/latest.json" ||
      { echo "no feed file for v$RELEASE on the CDN" >&2; return 1; }
  fi
  PATH="$D/shim:$PATH" K1L_FEED_URL="${feed:-https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/latest.json}" \
    bash core/scripts/ci/linux-native-acceptance/fetch-feed-release.sh x86_64 rel
  local exe=()
  if [ "$RELEASE_ONLY" = 0 ]; then
    echo "build the app executable at $(git -C core rev-parse --short HEAD)"
    ( cd core && export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR="$D/target" &&
      npm ci --no-audit --no-fund >"$D/build.log" 2>&1 &&
      node_modules/.bin/tauri build --no-bundle -- --locked >>"$D/build.log" 2>&1 ) ||
      { tail -n 40 "$D/build.log"; echo "the build failed (build.log above)" >&2; return 1; }
    exe=(--app-exe "$D/target/release/citrate-core")
  fi
  local args=(--deb rel/from.deb ${exe[@]+"${exe[@]}"} --work "$D/w" --out "$D/out" --phase "$PHASE")
  [ -z "$PROFILE" ] || args+=(--profile "$PROFILE")
  [ "$SIGN_IN" = 0 ] || args+=(--sign-in --save-profile "$SAVE_PROFILE")
  bash core/e2e/screenshots/lib/run-local.sh "${args[@]}"
  {
    echo "ref $(git -C core rev-parse HEAD)"
    echo "release $(cat rel/from-version) (sidecars; deb sha256 $(sha256sum <rel/from.deb | cut -c1-64))"
    [ "$RELEASE_ONLY" = 1 ] && echo "app executable: the release's" || echo "app executable: built from ref"
  } >"$D/out/SOURCE.txt"
}

if [ "${SHOTS_HOST_RUN:-}" = 1 ]; then
  host_run "$SHOTS_DIR"
  exit $?
fi

if [ "$LOCAL" = 1 ]; then
  D="$(mktemp -d "${TMPDIR:-/tmp}/citrate-shots.XXXXXX")"
  git -C "$REPO" worktree add --detach "$D/core" "$REF" >/dev/null
  rc=0
  SHOTS_HOST_RUN=1 SHOTS_DIR="$D" REF="$REF" RELEASE="$RELEASE" RELEASE_ONLY="$RELEASE_ONLY" PROFILE="$PROFILE" \
    SIGN_IN="$SIGN_IN" SAVE_PROFILE="$SAVE_PROFILE" PHASE="$PHASE" bash "$D/core/e2e/screenshots/shoot.sh" || rc=$?
  mkdir -p "$OUT" && cp -a "$D/out/." "$OUT/" 2>/dev/null || true
  git -C "$REPO" worktree remove --force "$D/core" || true
  [ "$KEEP" = 1 ] || rm -rf -- "$D"
  exit "$rc"
fi

# ---- from a workstation: ship the ref to the host, run there, bring the shots back ---------------
SHA="$(git -C "$REPO" rev-parse "$REF")"
BUNDLE="$(mktemp -t citrate-shots-bundle.XXXXXX)"
D=""
cleanup() {
  rm -f -- "$BUNDLE"
  # D always has the literal /root/citrate-shots- prefix (checked when it was made).
  if [ -n "$D" ] && [ "$KEEP" != 1 ]; then ssh "$HOST" "rm -rf -- '$D'" || echo "could not remove $HOST:$D" >&2; fi
}
trap cleanup EXIT
git -C "$REPO" bundle create "$BUNDLE" "$SHA" "$(git -C "$REPO" symbolic-ref -q HEAD || echo HEAD)" >/dev/null 2>&1 ||
  git -C "$REPO" bundle create "$BUNDLE" --all >/dev/null
# A new folder for this run only (mktemp: unique, never an existing one).
D="$(ssh "$HOST" 'mktemp -d /root/citrate-shots-XXXXXX')"
[[ "$D" =~ ^/root/citrate-shots-[A-Za-z0-9]{6}$ ]] || { echo "unexpected host folder '$D'" >&2; D=""; exit 1; }
ssh "$HOST" "df -h / | tail -n1"
scp -q "$BUNDLE" "$HOST:$D/core.bundle"
ssh "$HOST" "git init -q '$D/core' && git -C '$D/core' fetch -q '$D/core.bundle' '$SHA' 2>/dev/null || git -C '$D/core' fetch -q '$D/core.bundle' '+refs/*:refs/bundle/*'; git -C '$D/core' checkout -q --detach '$SHA'"
rc=0
tty=(); [ -t 0 ] && tty=(-t)   # -t only for a person at a terminal (the --sign-in prompt)
ssh ${tty[@]+"${tty[@]}"} "$HOST" "SHOTS_HOST_RUN=1 SHOTS_DIR='$D' REF='$SHA' RELEASE='$RELEASE' RELEASE_ONLY='$RELEASE_ONLY' PROFILE='$PROFILE' SIGN_IN='$SIGN_IN' SAVE_PROFILE='$SAVE_PROFILE' PHASE='$PHASE' bash '$D/core/e2e/screenshots/shoot.sh'" || rc=$?
mkdir -p "$OUT"
scp -q "$HOST:$D/out/*" "$OUT/" 2>/dev/null || true
[ "$KEEP" != 1 ] || echo "kept $HOST:$D"
echo "shots in $OUT (manifest.json lists what was captured, skipped and why)"
exit "$rc"
