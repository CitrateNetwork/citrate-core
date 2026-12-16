#!/usr/bin/env bash
# linux-native-acceptance.sh — K1-L / SCL-S14.6: run the PACKAGED Linux build of Citrate Core
# (.deb and AppImage) through the S14.6 acceptance scenarios natively, inside a sealed namespace:
#
#   update   install the older package, launch, quit, install the newer package over it (dpkg -i
#            for the .deb, replace the file for the AppImage), relaunch with the same HOME
#   launch   the app starts and the supervisor brings up the sidecars the app starts by itself
#   restart  a sidecar killed with SIGKILL is started again under the same app
#   quit     closing the window (WM_DELETE_WINDOW, as a window manager's close button sends)
#            ends the app and every process it started; no listening socket is left
#   reap     after the app is killed with SIGKILL, the next launch stops the orphaned sidecars
#            of the earlier run before it starts its own; then quit is clean again
#   update-e2e  (--update-e2e DIR, RC52 G8) the app's own updater, end to end: a test build N
#            that pins a throwaway key finds N+1 on a loopback feed, verifies its signature,
#            installs it and restarts into it; an altered signature, another key's signature,
#            an altered artifact and a feed that is not newer are each refused with no restart.
#            DIR comes from linux-native-acceptance/update-e2e-build.sh; docs/UPDATER_E2E.md
#   acp      (--acp, F-26 / A-03) one real ACP turn with each bundled agent (goose, Codex) in the
#            installed .deb, and one approval card nobody answers: the app's own page is driven
#            through WebKitWebDriver and calls the commands the chat calls; the bundled agent runs
#            under the app's ACP host; its model call goes through Core's model proxy to a stand-in
#            local model server with a fixed answer (linux-native-acceptance/acp-model-stub.py).
#            docs/LINUX_NATIVE_ACCEPTANCE.md, "Packaged ACP acceptance"
#
# Plan and criteria: .agentile/sprints/active/sprint-scl-s14-native/S14.6_LINUX_PLAN.md.
# How to run it safely: docs/LINUX_NATIVE_ACCEPTANCE.md.
#
# SAFETY. Launching Citrate Core on the DGX desktop session has ended that session before
# (core#318). This script never does that. It re-runs itself as PID 1 of fresh user, PID, mount,
# network, IPC and UTS namespaces (`unshare ... setsid`), makes every mount it inherited from the
# host read-only, hides /home, /tmp, /var/tmp, /run, /dev/shm, /sys/fs/cgroup and the GPU device
# nodes behind private mounts, starts everything after that in a nested user and mount namespace
# with no capability and no_new_privs (so the seal cannot be undone), gives the app its own
# loopback-only network, its own session bus, keyring and Xvfb display, and checks all of that
# (with negative controls) BEFORE the first launch. If any check fails it exits 2 and never
# launches the app. Every signal it sends goes to a pid inside the namespace.
#
# Usage:
#   scripts/ci/linux-native-acceptance.sh --deb NEW.deb [--deb-from OLD.deb]
#                                         [--appimage NEW.AppImage [--appimage-from OLD.AppImage]]
#                                         [--acp] [--log-dir DIR] [--work DIR]
#   scripts/ci/linux-native-acceptance.sh --fetch <aarch64|x86_64> [--cache DIR] ...
#        download the packages pinned in linux-native-acceptance/pins.txt (sha256-checked);
#        add --fetch-only to download and stop. A pin is either an asset of its GitHub release
#        (the owner's 053-UPDATER decision: release files are hosted on GitHub releases) whose
#        sha256 digest GitHub reports equals the pin, checked before any download; or, for a
#        release that is on the CDN only (0.5.9), the file at downloads/updater/v<ver>/ whose
#        release updater signature is committed in linux-native-acceptance/sigs/v<ver>/, and
#        whose bytes must verify (minisign) against the key src-tauri/tauri.conf.json pins.
#   scripts/ci/linux-native-acceptance.sh --check-pins
#        check every pin that way (all arches; needs gh and GH_TOKEN for GitHub pins), and that
#        every "to" pin is the release the live updater feed serves today; then stop
#   scripts/ci/linux-native-acceptance.sh --verify-pin <to|from> <arch> <deb|AppImage> FILE
#        check FILE against its pin (sha256, and the updater signature for a CDN pin) and stop
#   scripts/ci/linux-native-acceptance.sh --update-e2e DIR [--log-dir DIR] [--work DIR]
#        the update-e2e scenario on the AppImages update-e2e-build.sh wrote to DIR
#   scripts/ci/linux-native-acceptance.sh --self-test [--log-dir DIR]
#        run the scenarios against a stand-in app in seven modes (one good, six broken) and
#        require PASS for the good one and the matching FAIL (and, for the two node modes, the
#        named cause) for each broken one
# Env:
#   K1L_LAUNCH_TIMEOUT   seconds for the required sidecars to come up (default 180)
#   K1L_SETTLE_SECS      seconds to wait after that before recording the sidecar set (default 15)
#   K1L_RESTART_TIMEOUT  seconds for a killed sidecar to come back (default 90)
#   K1L_QUIT_TIMEOUT     seconds for the app and all it started to be gone after quit (default 60)
#   K1L_REQUIRED         sidecars that must start on launch (default "citrate")
#   K1L_RESTART_TARGET   sidecar the restart scenario kills (default citrate)
#   K1L_QUIT             x11 (default) or term (SIGTERM to the app; the self-test uses it)
#   K1L_UE_TIMEOUT       update-e2e: seconds for an outcome line (default 240)
#   K1L_UE_SETTLE        update-e2e: seconds to watch for a restart after a refusal (default 15)
#   K1L_PERF_IDLE_SECS   LQ-WP16 perf record (default 0 = off). When > 0, the launch of the package
#                        under test (fresh / update) also writes logs/perf-<kind>.json: seconds from
#                        app start to the required sidecars running, then, this many seconds after
#                        app start (the budget measures at 120), the RSS of the app and of each
#                        sidecar from /proc/<pid>/status. Shape: scripts/ci/lq/perf-budget.mjs.
#   K1L_PERF_VERSION, K1L_PERF_RUNNER, K1L_PERF_URL  copied into that record (version of the package
#                        under test, the runner label + "/<kind>", the run's URL); empty when unset, and
#                        perf-budget.mjs then refuses the run as a baseline.
#   K1L_ACP_AGENTS       acp: the agents that each run one turn (default "goose codex")
#   K1L_ACP_PERMISSION_AGENT  acp: the agent of the approval-card leg (default goose; empty = no card leg)
#   K1L_ACP_NO_ANSWER_SECS    acp: how long the open card is left unanswered (default 20)
#   K1L_ACP_TURN_TIMEOUT      acp: seconds for one command, a turn included (default 180)
#   K1L_ACP_ONLY         1 = with --acp, skip launch/restart/quit/reap and run only the acp scenario
#   K1L_PINS_FILE        the pins file (default linux-native-acceptance/pins.txt; its sigs/ dir is
#                        next to it). Tests only.
#   K1L_FEED_URL         the live updater feed --check-pins compares "to" with (default production)
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SELF="$ROOT/scripts/ci/linux-native-acceptance.sh"
HERE="$ROOT/scripts/ci/linux-native-acceptance"
# shellcheck source=scripts/ci/linux-native-acceptance/ref-binary.sh
. "$HERE/ref-binary.sh" || { echo "linux-native-acceptance: cannot load $HERE/ref-binary.sh" >&2; exit 2; }
# shellcheck source=scripts/ci/lib/pidns.sh
. "$ROOT/scripts/ci/lib/pidns.sh"

PIN_REPO="CitrateNetwork/citrate-core"
PINS="${K1L_PINS_FILE:-$HERE/pins.txt}"
SIGS="$(dirname "$PINS")/sigs"
PIN_CDN="https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater"
FEED_URL="${K1L_FEED_URL:-$PIN_CDN/latest.json}"
SIDECAR_NAMES="citrate node-agent mem-mcp llama-server ipfs comms-member-daemon cluster-daemon hermes"
# acp: the file name of the app's default local model (src-tauri/src/model.rs MODEL_FILE; the two
# are held equal by linux-native-acceptance/acp.test.mjs). The acp scenario puts a placeholder of
# that name, marked verified, in the throwaway HOME so the app starts its local model server; the
# stand-in server never reads it.
ACP_MODEL_FILE="gemma-4-E4B-it-Q4_0.gguf"
ACP_DRIVER_PORT=4477

die() { echo "::error::$*" >&2; exit 2; }

# ============================================================================================
# Outer phase: stage the packages, then enter the namespace.
# ============================================================================================
outer_main() {
  local DEB="" DEB_FROM="" AI="" AI_FROM="" FETCH="" CACHE="" WORK="" LOG_DIR="" SELFTEST=0 FETCH_ONLY=0 UE="" ACP=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --deb) DEB="$2"; shift 2 ;;
      --deb-from) DEB_FROM="$2"; shift 2 ;;
      --appimage) AI="$2"; shift 2 ;;
      --appimage-from) AI_FROM="$2"; shift 2 ;;
      --fetch) FETCH="$2"; shift 2 ;;
      --cache) CACHE="$2"; shift 2 ;;
      --work) WORK="$2"; shift 2 ;;
      --log-dir) LOG_DIR="$2"; shift 2 ;;
      --self-test) SELFTEST=1; shift ;;
      --fetch-only) FETCH_ONLY=1; shift ;;
      --update-e2e) UE="$2"; shift 2 ;;
      --acp) ACP=1; shift ;;
      --check-pins) check_pins ""; exit $? ;;
      --verify-pin) [ $# -ge 5 ] || die "usage: --verify-pin <to|from> <arch> <deb|AppImage> FILE"
        verify_pin "$2" "$3" "$4" "$5"; exit $? ;;
      -h|--help) sed -n '2,75p' "$SELF"; exit 0 ;;
      *) die "unknown argument: $1" ;;
    esac
  done
  [ "$(uname -s)" = Linux ] || die "Linux only"
  local t
  for t in unshare nsenter setpriv setsid dpkg dpkg-deb python3 ss ip sha256sum Xvfb; do
    command -v "$t" >/dev/null || die "missing tool: $t"
  done
  if [ "$ACP" -eq 1 ]; then
    command -v WebKitWebDriver >/dev/null || die "missing tool: WebKitWebDriver (apt-get install webkit2gtk-driver), needed by --acp"
  fi
  WORK="${WORK:-$ROOT/target/linux-native-acceptance}"
  mkdir -p "$WORK" || die "cannot create $WORK"
  WORK="$(cd "$WORK" && pwd)"
  case "$WORK" in /|/home|/home/*/|"$HOME"|"$HOME/") die "refusing work dir $WORK" ;; esac

  if [ -n "$FETCH" ]; then
    CACHE="${CACHE:-$WORK/cache}"
    mkdir -p "$CACHE"
    fetch_pinned "$FETCH" "$CACHE" || exit 1
    [ "$FETCH_ONLY" -eq 1 ] && exit 0
    [ -z "$DEB" ] && [ -f "$CACHE/to.deb" ] && DEB="$CACHE/to.deb"
    [ -z "$DEB_FROM" ] && [ -f "$CACHE/from.deb" ] && DEB_FROM="$CACHE/from.deb"
    [ -z "$AI" ] && [ -f "$CACHE/to.AppImage" ] && AI="$CACHE/to.AppImage"
    [ -z "$AI_FROM" ] && [ -f "$CACHE/from.AppImage" ] && AI_FROM="$CACHE/from.AppImage"
  fi

  if ! unshare --user --map-root-user --pid --fork --mount-proc --net --ipc --uts true 2>/dev/null; then
    echo "::error::cannot create unprivileged user+pid+net namespaces; refusing to run"
    echo "  (Ubuntu 24.04 runner: sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0;"
    echo "   never change that on a desktop)"
    exit 2
  fi

  if [ "$SELFTEST" -eq 1 ]; then
    self_test "$WORK" "${LOG_DIR:-$WORK/self-test-logs}"
    exit $?
  fi
  [ -n "$DEB$AI$UE" ] || die "nothing to test: pass --deb and/or --appimage (or --fetch), or --update-e2e"
  local RUN; RUN="$(mktemp -d "$WORK/run.XXXXXX")" || die "mktemp failed"
  [ "$ACP" -eq 0 ] || [ -n "$DEB" ] || die "--acp needs the .deb under test (--deb or --fetch)"
  stage_and_enter "$RUN" "$DEB" "$DEB_FROM" "$AI" "$AI_FROM" "${K1L_QUIT:-x11}" "$UE" "$ACP"
  local rc=$?
  if [ -n "$LOG_DIR" ]; then mkdir -p "$LOG_DIR" && cp -r "$RUN/logs/." "$LOG_DIR/"; fi
  cleanup_run "$RUN" "$WORK"
  exit "$rc"
}

# Remove one run directory: only a direct run.* child of the work dir, never a symlink.
cleanup_run() {
  local run="$1" work="$2"
  [ "${K1L_KEEP:-0}" = 1 ] && { echo "kept run dir: $run"; return 0; }
  case "$run" in "$work"/run.*) ;; *) echo "not removing $run (outside $work)"; return 0 ;; esac
  [ -d "$run" ] && [ ! -L "$run" ] || return 0
  # The namespace made files owned by subordinate ids only if it used them; it maps root to us.
  rm -rf -- "${run:?}/root-deb" "${run:?}/home-"* "${run:?}/apps" "${run:?}/pkgs" "${run:?}/ref-"* "${run:?}/feed" "${run:?}/ue-sigs" "${run:?}/acp-"* 2>/dev/null
  echo "logs: $run/logs"
}

# A pin is the GitHub release asset v<ver>/Citrate-Core-linux-<arch>.<kind>, and the release must
# hold that asset with the pinned sha256 (GitHub's digest), checked before anything is downloaded.
# Or (LQ-WP15, a release on the CDN only, like 0.5.9): the file <PIN_CDN>/v<ver>/<name>, with the
# release updater key's signature for it committed as sigs/v<ver>/<name>.minisig (copied from that
# release's feed). The signed trusted comment must name the file; the bytes are verified against
# the pinned updater key after download (verify_pin), so a CDN pin is never trusted on its URL.
check_pin() { # ver arch kind sha url
  local ver="$1" arch="$2" kind="$3" sha="$4" url="$5" name digest
  name="Citrate-Core-linux-$arch.$kind"
  if [ "$url" = "$PIN_CDN/v$ver/$name" ]; then
    local s="$SIGS/v$ver/$name.minisig"
    [ -f "$s" ] || { echo "::error::pin $ver $arch $kind: no committed updater signature sigs/v$ver/$name.minisig"; return 1; }
    grep -qE "^trusted comment: .*"$'\t'"file:${name//./\\.}\$" "$s" ||
      { echo "::error::pin $ver $arch $kind: the signed trusted comment does not name $name"; return 1; }
    echo "  $ver $arch $kind: CDN release file, updater signature committed (bytes verified at download)"
    return 0
  fi
  [ "$url" = "https://github.com/$PIN_REPO/releases/download/v$ver/$name" ] ||
    { echo "::error::pin $ver $arch $kind is neither the GitHub release asset v$ver/$name nor $PIN_CDN/v$ver/$name: $url"; return 1; }
  command -v gh >/dev/null || { echo "::error::gh is needed to check the pin against the release"; return 1; }
  digest="$(gh release view "v$ver" --repo "$PIN_REPO" --json assets \
    -q ".assets[] | select(.name == \"$name\") | .digest" 2>/dev/null)" ||
    { echo "::error::no release v$ver on $PIN_REPO"; return 1; }
  [ -n "$digest" ] || { echo "::error::release v$ver has no asset $name"; return 1; }
  [ "$digest" = "sha256:$sha" ] ||
    { echo "::error::release v$ver's $name is $digest, not the pinned sha256:$sha"; return 1; }
  echo "  $ver $arch $kind: asset on release v$ver, digest matches the pin"
}

check_pins() { # arch ("" = every arch, and every "to" pin must be the live feed's release)
  local want="$1" role ver a kind sha url n=0 bad=0 live=""
  [ -f "$PINS" ] || die "missing $PINS"
  if [ -z "$want" ]; then
    live="$(curl -fsSL --retry 3 "$FEED_URL" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["version"])')" &&
      [[ "$live" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
      { echo "::error::cannot read the live updater feed's version ($FEED_URL)"; return 1; }
  fi
  while read -r role ver a kind sha url; do
    case "$role" in ''|\#*) continue ;; esac
    [ -z "$want" ] || [ "$a" = "$want" ] || continue
    check_pin "$ver" "$a" "$kind" "$sha" "$url" || bad=1
    if [ -n "$live" ] && [ "$role" = to ] && [ "$ver" != "$live" ]; then
      echo "::error::\"to\" pin $ver $a $kind is not the release the live feed serves ($live); bump it with each Linux release"
      bad=1
    fi
    n=$((n + 1))
  done <"$PINS"
  [ "$n" -gt 0 ] || { echo "::error::no pins${want:+ for arch $want}"; return 1; }
  return "$bad"
}

# FILE against its pin: the sha256, and for a CDN pin the committed updater signature, verified
# with minisign against the public key the app pins (src-tauri/tauri.conf.json plugins.updater).
verify_pin() { # role arch kind file
  local want_role="$1" arch="$2" want_kind="$3" f="$4" role ver a kind sha url name pub rc
  [ -f "$PINS" ] || die "missing $PINS"
  [ -f "$f" ] || { echo "::error::no such file: $f"; return 1; }
  while read -r role ver a kind sha url; do
    case "$role" in ''|\#*) continue ;; esac
    [ "$role" = "$want_role" ] && [ "$a" = "$arch" ] && [ "$kind" = "$want_kind" ] || continue
    [ "$(sha256sum <"$f" | cut -d' ' -f1)" = "$sha" ] ||
      { echo "::error::sha256 mismatch for $role $ver $arch $kind: $f"; return 1; }
    name="Citrate-Core-linux-$arch.$kind"
    [ "$url" = "$PIN_CDN/v$ver/$name" ] || return 0
    command -v minisign >/dev/null || { echo "::error::minisign is required for a CDN pin ($name)"; return 1; }
    pub="$(mktemp)" || return 1
    python3 -I -c 'import base64,json,sys; sys.stdout.write(base64.b64decode(json.load(open(sys.argv[1]))["plugins"]["updater"]["pubkey"]).decode())' \
      "$ROOT/src-tauri/tauri.conf.json" >"$pub" ||
      { rm -f -- "$pub"; echo "::error::cannot read the updater key from src-tauri/tauri.conf.json"; return 1; }
    minisign -Vq -p "$pub" -m "$f" -x "$SIGS/v$ver/$name.minisig" >/dev/null 2>&1; rc=$?
    rm -f -- "$pub"
    [ "$rc" -eq 0 ] ||
      { echo "::error::$name $ver does not verify against the updater key pinned in src-tauri/tauri.conf.json"; return 1; }
    echo "  $role $ver $kind: updater signature verifies (pinned key)"
    return 0
  done <"$PINS"
  echo "::error::no $want_role pin for $arch $want_kind"; return 1
}

fetch_pinned() { # arch cache
  local arch="$1" cache="$2" line role ver a kind sha url f
  [ -f "$PINS" ] || die "missing $PINS"
  check_pins "$arch" || return 1
  local n=0
  while read -r role ver a kind sha url; do
    case "$role" in ''|\#*) continue ;; esac
    [ "$a" = "$arch" ] || continue
    f="$cache/$role.$kind"
    if [ ! -f "$f" ] || [ "$(sha256sum <"$f" | cut -d' ' -f1)" != "$sha" ]; then
      echo "▶ fetch $role $ver $arch $kind"
      curl -fsSL --retry 3 -o "$f.part" "$url" || { echo "::error::download failed: $url"; return 1; }
      mv "$f.part" "$f"
    fi
    if [ "$(sha256sum <"$f" | cut -d' ' -f1)" != "$sha" ]; then
      echo "::error::sha256 mismatch for $url"; rm -f -- "$f"; return 1
    fi
    verify_pin "$role" "$arch" "$kind" "$f" || { rm -f -- "$f"; return 1; }
    echo "  $role $ver $kind sha256 ok"
    n=$((n + 1))
  done <"$PINS"
  [ "$n" -gt 0 ] || { echo "::error::no pins for arch $arch"; return 1; }
}

is_appimage() { # ELF with the AppImage type-2 magic "AI\x02" at offset 8
  [ "$(head -c 4 "$1" | od -An -tx1 | tr -d ' \n')" = 7f454c46 ] &&
    [ "$(dd if="$1" bs=1 skip=8 count=3 2>/dev/null | od -An -tx1 | tr -d ' \n')" = 414902 ]
}

stage_and_enter() { # run deb deb_from ai ai_from quit [update-e2e dir] [acp 0|1]
  local RUN="$1" DEB="$2" DEB_FROM="$3" AI="$4" AI_FROM="$5" QUIT="$6" UE="${7:-}" ACP="${8:-0}"
  mkdir -p "$RUN/pkgs" "$RUN/logs"
  local KINDS="" src dst
  for pair in "to.deb:$DEB" "from.deb:$DEB_FROM" "to.AppImage:$AI" "from.AppImage:$AI_FROM"; do
    dst="${pair%%:*}"; src="${pair#*:}"
    [ -n "$src" ] || continue
    [ -f "$src" ] || { echo "::error::package not found: $src"; return 2; }
    case "$dst" in
      *.deb) dpkg-deb -f "$src" Package Version >/dev/null 2>&1 || { echo "::error::not a .deb: $src"; return 2; } ;;
      *.AppImage) is_appimage "$src" || { echo "::error::not a type-2 AppImage: $src"; return 2; } ;;
    esac
    ln -f "$src" "$RUN/pkgs/$dst" 2>/dev/null || cp -- "$src" "$RUN/pkgs/$dst" || return 2
    echo "staged $dst <- $src ($(sha256sum <"$src" | cut -c1-16))"
  done
  [ -f "$RUN/pkgs/to.deb" ] && KINDS="deb"
  [ -f "$RUN/pkgs/to.AppImage" ] && KINDS="$KINDS appimage"
  if [ -n "$UE" ]; then
    # update-e2e inputs (update-e2e-build.sh): N and N+1 AppImages, N+1's signatures, versions.
    local f
    for f in from.AppImage to.AppImage to.AppImage.sig to.AppImage.other.sig versions; do
      [ -f "$UE/$f" ] || { echo "::error::update-e2e input missing: $UE/$f"; return 2; }
      cp -- "$UE/$f" "$RUN/pkgs/ue-$f" || return 2
    done
    is_appimage "$RUN/pkgs/ue-from.AppImage" && is_appimage "$RUN/pkgs/ue-to.AppImage" ||
      { echo "::error::update-e2e: not type-2 AppImages"; return 2; }
    echo "staged update-e2e <- $UE ($(tr '\n' ' ' <"$UE/versions"))"
    KINDS="$KINDS update-e2e"
  fi
  if [ "$ACP" -eq 1 ]; then
    # acp runs on the installed .deb, after its other scenarios (or alone with K1L_ACP_ONLY=1).
    [ "${K1L_ACP_ONLY:-0}" = 1 ] && KINDS="${KINDS/deb/}"
    KINDS="$KINDS acp-deb"
  fi
  # Host facts the inner probes check against; the inner side cannot see them any more.
  # The inner side runs from a copy of the harness inside the run dir: the checkout may live
  # under /tmp or /home, which the namespace hides.
  mkdir -p "$RUN/harness/scripts/ci/lib" "$RUN/harness/scripts/ci/linux-native-acceptance"
  cp "$SELF" "$RUN/harness/scripts/ci/" && cp "$ROOT/scripts/ci/lib/pidns.sh" "$RUN/harness/scripts/ci/lib/" &&
    cp "$HERE/x11_windows.py" "$HERE/unseal-attempt.sh" "$HERE/node-rpc-probe.py" "$HERE/ref-binary.sh" \
      "$HERE/acp-drive.py" "$HERE/acp-model-stub.py" \
      "$RUN/harness/scripts/ci/linux-native-acceptance/" || return 2
  # K1L_RPC_PROBE=1: what the node must answer, from the network cut this checkout ships.
  local want_gen="" want_fp="" want_rev=""
  if [ "${K1L_RPC_PROBE:-0}" = 1 ]; then
    read -r want_gen want_fp want_rev < <(python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["genesisHash"], d["consensusFingerprint"], d["chainRev"])' \
      "$ROOT/release/network-cut.json") || { echo "::error::cannot read release/network-cut.json for K1L_RPC_PROBE"; return 2; }
  fi
  awk '$8 ~ /^@/ {print substr($8, 2)}' /proc/net/unix | sort -u >"$RUN/logs/host-abstract-sockets.txt"
  # Identity (device:inode) of the caller's directories: the checkout, its top-level dirs, the
  # caller's working directory and HOME. Inside, no path (relative, symlinked or absolute) may
  # resolve to any of them.
  local d
  for d in "$ROOT" "$ROOT/src" "$ROOT/scripts" "$ROOT/.git" "$PWD" "$HOME"; do
    [ -e "$d" ] && echo "$(stat -L -c '%d:%i' -- "$d") $d"
  done >"$RUN/logs/host-dir-ids.txt"
  # Paths outside the namespace the caller can write (their own files, world-writable ones), on
  # every real filesystem to a small depth, plus the checkout, cwd, HOME and the package sources.
  # Inside, none of them may be writable.
  host_writable_paths "$DEB" "$DEB_FROM" "$AI" "$AI_FROM" >"$RUN/logs/host-writable.txt"
  echo "▶ enter: unshare --user --map-root-user --pid --fork --mount-proc --net --ipc --uts setsid"
  unshare --user --map-root-user --pid --fork --mount-proc --net --ipc --uts \
    setsid env -i PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin LANG=C.UTF-8 \
      K1L_HOST_HOME="$HOME" K1L_HOST_UID="$(id -u)" K1L_RUN="$RUN" K1L_KINDS="$KINDS" \
      K1L_HOST_ROOT="$ROOT" K1L_HOST_PWD="$PWD" \
      K1L_QUIT="$QUIT" K1L_HARNESS_REV="$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo unknown)" \
      K1L_LAUNCH_TIMEOUT="${K1L_LAUNCH_TIMEOUT:-180}" K1L_SETTLE_SECS="${K1L_SETTLE_SECS:-15}" \
      K1L_RESTART_TIMEOUT="${K1L_RESTART_TIMEOUT:-90}" K1L_QUIT_TIMEOUT="${K1L_QUIT_TIMEOUT:-60}" \
      K1L_REQUIRED="${K1L_REQUIRED:-citrate}" K1L_RESTART_TARGET="${K1L_RESTART_TARGET:-citrate}" \
      K1L_EXTRA_ENV="${K1L_EXTRA_ENV:-}" \
      K1L_RPC_PROBE="${K1L_RPC_PROBE:-0}" K1L_RPC_TIMEOUT="${K1L_RPC_TIMEOUT:-120}" \
      K1L_WANT_GENESIS="$want_gen" K1L_WANT_FINGERPRINT="$want_fp" K1L_WANT_CHAIN_REV="$want_rev" \
      K1L_UE_TIMEOUT="${K1L_UE_TIMEOUT:-240}" K1L_UE_SETTLE="${K1L_UE_SETTLE:-15}" \
      K1L_PERF_IDLE_SECS="${K1L_PERF_IDLE_SECS:-0}" K1L_PERF_VERSION="${K1L_PERF_VERSION:-}" \
      K1L_PERF_RUNNER="${K1L_PERF_RUNNER:-}" K1L_PERF_URL="${K1L_PERF_URL:-}" \
      K1L_ACP_AGENTS="${K1L_ACP_AGENTS-goose codex}" K1L_ACP_PERMISSION_AGENT="${K1L_ACP_PERMISSION_AGENT-goose}" \
      K1L_ACP_NO_ANSWER_SECS="${K1L_ACP_NO_ANSWER_SECS:-20}" K1L_ACP_TURN_TIMEOUT="${K1L_ACP_TURN_TIMEOUT:-180}" \
      K1L_ACP_MODEL_FILE="$ACP_MODEL_FILE" \
      bash "$RUN/harness/scripts/ci/linux-native-acceptance.sh" --inner
  local rc=$?
  [ -f "$RUN/logs/summary.txt" ] && cat "$RUN/logs/summary.txt"
  return "$rc"
}

host_writable_paths() { # extra-path ...
  local p mp fstype
  {
    for p in "$ROOT" "$ROOT/src" "$ROOT/.git" "$PWD" "$HOME" "$@"; do
      [ -n "$p" ] && [ -e "$p" ] && [ -w "$p" ] && echo "$p"
    done
    # Pseudo and network filesystems are skipped (autofs would mount on lookup); /home, /tmp,
    # /var/tmp, /run and /root are covered by the hidden-directory probes.
    while read -r mp fstype; do
      case "$fstype" in
        proc|sysfs|cgroup|cgroup2|devtmpfs|devpts|mqueue|debugfs|tracefs|securityfs|pstore|bpf|configfs) continue ;;
        fusectl|binfmt_misc|hugetlbfs|autofs|efivarfs|rpc_pipefs|nsfs|nfs|nfs4|cifs|smb3|fuse.*) continue ;;
      esac
      case "$mp" in /proc|/proc/*|/sys|/sys/*|/dev|/dev/*|/home|/home/*|/tmp|/tmp/*|/var/tmp|/var/tmp/*|/run|/run/*|/root|/root/*) continue ;; esac
      find "$mp" -xdev -maxdepth 3 \( -path /home -o -path /tmp -o -path /var/tmp -o -path /run -o -path /root \) -prune \
        -o \( -type d -o -type f \) -writable -print 2>/dev/null | head -n 2000
    done < <(findmnt -rn -o TARGET,FSTYPE)
  } | sort -u
}

# --------------------------------------------------------------------------------------------
# Self-test: build a stand-in app as two real .deb versions per mode and run the scenarios.
# --------------------------------------------------------------------------------------------
build_fake_deb() { # out version mode
  local out="$1" ver="$2" mode="$3" tree
  tree="$(mktemp -d "${out%/*}/tree.XXXXXX")"
  mkdir -p "$tree/DEBIAN" "$tree/usr/bin" "$tree/usr/lib/citrate-core-fake"
  cat >"$tree/DEBIAN/control" <<EOF
Package: citrate-core
Version: $ver
Architecture: $(dpkg --print-architecture)
Maintainer: K1-L self-test
Description: K1-L harness self-test stand-in (not the app)
EOF
  install -m 0755 "$HERE/fake-app.sh" "$tree/usr/bin/citrate-core"
  local s; for s in citrate ipfs mem-mcp; do install -m 0755 "$(command -v sleep)" "$tree/usr/bin/$s"; done
  echo "$mode" >"$tree/usr/lib/citrate-core-fake/mode"
  echo "$ver" >"$tree/usr/lib/citrate-core-fake/version"
  dpkg-deb --root-owner-group -Zgzip --build "$tree" "$out" >/dev/null || return 1
  rm -rf -- "${tree:?}"
}

self_test() { # work logdir
  local work="$1" logdir="$2" mode want need rc run fails=0
  mkdir -p "$logdir"
  : >"$logdir/self-test.txt"
  # Structural: every process this script starts after the seal goes through CONFINE (with
  # controls: each confined launch, unconfined, must be flagged).
  if python3 -I "$HERE/confine-check.py" "$SELF" >"$logdir/confine-check.txt" 2>&1; then
    echo "self-test confine-check: $(tail -n 1 "$logdir/confine-check.txt") -> ok" | tee -a "$logdir/self-test.txt"
  else
    sed 's/^/self-test confine-check: /' "$logdir/confine-check.txt" | tee -a "$logdir/self-test.txt"
    echo "self-test confine-check: -> WRONG" | tee -a "$logdir/self-test.txt"
    fails=$((fails + 1))
  fi
  # acp: the stand-in model server and the drive's judgement, each against its own controls.
  local t
  for t in acp-model-stub acp-drive; do
    if python3 -I "$HERE/$t.py" --self-test >"$logdir/$t-self-test.txt" 2>&1; then
      echo "self-test $t: $(tail -n 1 "$logdir/$t-self-test.txt") -> ok" | tee -a "$logdir/self-test.txt"
    else
      sed "s/^/self-test $t: /" "$logdir/$t-self-test.txt" | tee -a "$logdir/self-test.txt"
      echo "self-test $t: -> WRONG" | tee -a "$logdir/self-test.txt"
      fails=$((fails + 1))
    fi
  done
  # mode → the scenario that must fail ("" = everything passes)
  # mode:scenario-that-must-fail[:text the summary must show]. node-never / node-exits (#772): the
  # launch fails and the summary names the cause; lock-held (LQ-WP14): it names the LOCK holder.
  for spec in "good:" "leak-on-quit:quit" "no-restart:restart" "no-sweep:reap" "dup-no-restart:restart" \
    "node-never:launch update" "node-exits:launch update" \
    "lock-held:launch update:LOCK held: .local/share/citrate-core-fake/db/LOCK" \
    "keyring-dies::the session keyring daemon" \
    "keyring-dies-startup::died during launch"; do
    mode="${spec%%:*}"; want="${spec#*:}"; need=""
    case "$want" in *:*) need="${want#*:}"; want="${want%%:*}" ;; esac
    # keyring-dies kills and restarts a real session keyring: without the daemon the stand-in app
    # never spawns citrate and the mode would fail for the wrong reason (review of #1480).
    if [[ "$mode" == keyring-dies* ]] && ! command -v gnome-keyring-daemon >/dev/null 2>&1; then
      echo "self-test $mode: needs gnome-keyring-daemon on this runner (install gnome-keyring) -> WRONG" | tee -a "$logdir/self-test.txt"
      fails=$((fails + 1)); continue
    fi
    run="$(mktemp -d "$work/run.XXXXXX")" || return 2
    mkdir -p "$run/src"
    build_fake_deb "$run/src/from.deb" 0.0.1 "$mode" && build_fake_deb "$run/src/to.deb" 0.0.2 "$mode" || return 2
    # LQ-WP16: the good mode also writes the perf record (a short idle wait keeps the test fast).
    local perf=0; [ "$mode" = good ] && perf=3
    K1L_REQUIRED="citrate ipfs mem-mcp" K1L_LAUNCH_TIMEOUT=20 K1L_SETTLE_SECS=1 \
      K1L_RESTART_TIMEOUT=10 K1L_QUIT_TIMEOUT=10 \
      K1L_PERF_IDLE_SECS="$perf" K1L_PERF_VERSION=0.0.2 K1L_PERF_RUNNER=self-test K1L_PERF_URL=https://example.invalid/run/1 \
      stage_and_enter "$run" "$run/src/to.deb" "$run/src/from.deb" "" "" term >"$logdir/$mode.out" 2>&1
    rc=$?
    cp "$run/logs/summary.txt" "$logdir/$mode.summary.txt" 2>/dev/null
    local verdict=WRONG got
    got="$(grep -o '^FAIL deb [a-z]*' "$run/logs/summary.txt" 2>/dev/null | awk '{print $3}' | sort -u | paste -sd' ')"
    if [ -z "$want" ]; then
      [ "$rc" -eq 0 ] && [ -z "$got" ] && grep -q '^RESULT: PASS' "$run/logs/summary.txt" && verdict=ok
    else
      [ "$rc" -eq 1 ] && [ "$got" = "$want" ] && verdict=ok
      if [ -n "$need" ] && ! grep -qF -- "$need" "$run/logs/summary.txt" 2>/dev/null; then verdict=WRONG; got="$got (summary lacks: $need)"; fi
    fi
    case "$mode" in
      good) python3 -I - "$run/logs/perf-deb.json" 20 >>"$logdir/perf.txt" 2>&1 <<'PY' || verdict=WRONG ;;
import json, sys
r = json.load(open(sys.argv[1]))
num = lambda x: isinstance(x, (int, float)) and not isinstance(x, bool) and x >= 0
p = r["rss_mb_by_process"]
# The runner names the package kind too, so deb and AppImage records never share a baseline (R2).
assert r["version"] == "0.0.2" and r["runner"] == "self-test/deb" and r["url"].startswith("https://"), r
assert r["idle_secs"] == 3 and num(r["launch_to_sidecars_s"]) and r["launch_to_sidecars_s"] <= float(sys.argv[2]), r
assert {"citrate-core", "citrate", "ipfs", "mem-mcp"} <= set(p) and all(num(v) and v > 0 for v in p.values()), p
# The app is its whole process tree minus the sidecars (for an AppImage the runtime's pid is not the
# app; R2 @c4719c62), listed per process name; its total is the "citrate-core" entry.
ap = r["app_processes"]
assert ap and all(num(v) and v > 0 for v in ap.values()) and not ({"citrate", "ipfs", "mem-mcp"} & set(ap)), ap
assert abs(r["idle_rss_mb_app"] - round(sum(ap.values()), 1)) < 0.05 and r["idle_rss_mb_app"] == p["citrate-core"], r
print("perf record ok:", json.dumps(r))
PY
      node-never) grep -q "citrate was never spawned" "$run/logs/summary.txt" 2>/dev/null || verdict=WRONG ;;
      node-exits) { grep -q "citrate started (pid [0-9]*) and exited" "$run/logs/summary.txt" &&
        grep -q "app log sidecars/citrate.log: fake-app: citrate exited with status 3" "$run/logs/summary.txt"; } 2>/dev/null || verdict=WRONG ;;
    esac
    echo "self-test $mode: expect ${want:-all pass}, got rc=$rc failing=[${got}] -> $verdict" | tee -a "$logdir/self-test.txt"
    [ "$verdict" = ok ] || fails=$((fails + 1))
    cleanup_run "$run" "$work" >/dev/null
    rm -rf -- "${run:?}/src"
  done
  if [ "$fails" -eq 0 ]; then echo "SELF-TEST: PASS" | tee -a "$logdir/self-test.txt"; return 0; fi
  echo "SELF-TEST: FAIL ($fails mode(s) misjudged)" | tee -a "$logdir/self-test.txt"
  return 1
}

# ============================================================================================
# Inner phase: PID 1 of the namespace.
# ============================================================================================
W=/mnt/work
SUMMARY=""
FAILED=0
INFRA_PIDS=()

say() { echo "$*" | tee -a "$SUMMARY"; }
pass() { say "PASS $*"; }
fail() { say "FAIL $*"; FAILED=1; }

# Set (ro) or clear (rw) the read-only flag of the mount at an absolute path, with -r for the
# whole subtree, through mount_setattr(2). Unlike a remount it leaves every other mount flag as it
# is, so it also works on the mounts this user namespace inherited with locked flags.
mount_attr() { # ro|rw path [-r]
  python3 -I - "$@" <<'PY'
import ctypes, os, sys
mode, path = sys.argv[1], sys.argv[2]
recursive = sys.argv[3:] == ["-r"]
class MountAttr(ctypes.Structure):
    _fields_ = [("attr_set", ctypes.c_uint64), ("attr_clr", ctypes.c_uint64),
                ("propagation", ctypes.c_uint64), ("userns_fd", ctypes.c_uint64)]
MOUNT_ATTR_RDONLY, AT_RECURSIVE, AT_FDCWD, SYS_MOUNT_SETATTR = 0x1, 0x8000, -100, 442  # 442 on x86_64 and aarch64
attr = MountAttr(MOUNT_ATTR_RDONLY, 0, 0, 0) if mode == "ro" else MountAttr(0, MOUNT_ATTR_RDONLY, 0, 0)
libc = ctypes.CDLL(None, use_errno=True)
rc = libc.syscall(ctypes.c_long(SYS_MOUNT_SETATTR), ctypes.c_int(AT_FDCWD), path.encode(),
                  ctypes.c_uint(AT_RECURSIVE if recursive else 0), ctypes.byref(attr), ctypes.c_size_t(ctypes.sizeof(attr)))
if mode not in ("ro", "rw") or not path.startswith("/") or rc != 0:
    sys.exit(f"mount_setattr {mode} {path}: {os.strerror(ctypes.get_errno())}")
PY
}

seal() {
  # Private mounts only: unshare --mount-proc made this mount namespace with private propagation,
  # so nothing here reaches the host's mount table.
  INHERITED_MOUNT_IDS=" $(awk '{print $1}' /proc/self/mountinfo | tr '\n' ' ')"
  # In the user namespace the caller's own files are owned by the mapped root, so every mount
  # inherited from the host is made read-only first (the whole tree, in one call); the namespace's
  # own /proc stays writable. What the seal mounts below is the only writable space.
  mount_attr ro / -r || return 1
  mount_attr rw /proc || return 1
  mount -t tmpfs -o mode=0755 tmpfs /mnt || return 1
  mkdir /mnt/work && mount --bind "$K1L_RUN" /mnt/work || return 1
  mount_attr rw /mnt/work || return 1
  # The staged packages may be hard links to the caller's files, and PID 1 runs the harness copy:
  # both stay read-only inside the writable run dir. (Callers that reuse seal, such as join-e2e.sh,
  # may stage no pkgs dir.)
  local ro
  for ro in pkgs harness; do
    [ -d "/mnt/work/$ro" ] || continue
    mount --bind "/mnt/work/$ro" "/mnt/work/$ro" && mount_attr ro "/mnt/work/$ro" || return 1
  done
  local d
  for d in /tmp /var/tmp /run /home /root /sys/fs/cgroup; do
    [ -d "$d" ] || continue
    mount -t tmpfs -o mode=1777 tmpfs "$d" || return 1
  done
  # A minimal /dev: the usual character devices only (no GPU, no input devices), own devpts.
  mkdir -p /mnt/dev && mount -t tmpfs -o mode=0755 tmpfs /mnt/dev || return 1
  local n
  for n in null zero full random urandom tty; do
    touch "/mnt/dev/$n" && mount --bind "/dev/$n" "/mnt/dev/$n" || return 1
  done
  mkdir /mnt/dev/shm /mnt/dev/pts
  mount -t tmpfs -o mode=1777 tmpfs /mnt/dev/shm || return 1
  mount -t devpts -o newinstance,ptmxmode=0666 devpts /mnt/dev/pts || return 1
  ln -s pts/ptmx /mnt/dev/ptmx; ln -s /proc/self/fd /mnt/dev/fd
  ln -s /proc/self/fd/0 /mnt/dev/stdin; ln -s /proc/self/fd/1 /mnt/dev/stdout; ln -s /proc/self/fd/2 /mnt/dev/stderr
  mount --move /mnt/dev /dev || return 1
  mkdir -p /run/lock /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix
  ip link set lo up || return 1
  # Last: the nested user and mount namespace every later process runs in (see CONFINE). It is a
  # copy of the finished seal, kept by bind mounts of its namespace files, not by a process.
  mkdir "$CONFINE_NS" && : >"$CONFINE_NS/user" && : >"$CONFINE_NS/mnt" &&
    unshare --user="$CONFINE_NS/user" --mount="$CONFINE_NS/mnt" --map-root-user true || return 1
  # The caller's working directory was just mounted over, but a cwd keeps pointing at the old
  # directory, so relative paths would still reach the caller's files. Move into the run dir
  # before anything else runs; the app and every probe inherit it.
  cd -P "$W" || return 1
}

# Every process the harness starts after the seal (the app, the package's install scripts, the
# AppImage extraction, the private display, bus and keyring, the X and bus clients, the
# update-e2e feed server and helpers) is started through this prefix (the self-test enforces it:
# linux-native-acceptance/confine-check.py):
#   - it joins the nested user and mount namespace that `seal` made last. The mounts that
#     namespace inherited from the seal's are locked there (read-only flags cannot be cleared,
#     the mounts over hidden directories cannot be removed), and a process in it has no
#     capability in the seal's namespace, so it cannot enter that one either. All of them share
#     the one nested namespace, so the app can still see and stop sidecars of an earlier run;
#   - setpriv then drops every capability (effective, permitted, inheritable, ambient, bounding)
#     and sets no_new_privs before exec, so nothing it runs can gain one back.
# The working directory is the run dir (use `env -C` for another one). nsenter and setpriv exec,
# so the started program keeps the pid the harness sees as $!.
CONFINE_NS=/mnt/confine
CONFINE=(nsenter --preserve-credentials --user="$CONFINE_NS/user" --mount="$CONFINE_NS/mnt" --wd="$W" --
  setpriv --no-new-privs --inh-caps=-all --ambient-caps=-all --bounding-set=-all --)

# Isolation checks. Each one has a positive or negative control so a check that cannot see what
# it looks for does not pass silently.
probe() { # name, then the command; records the result, returns its status
  local name="$1"; shift
  if "$@" >>"$W/logs/probes.log" 2>&1; then say "probe ok: $name"; return 0; fi
  say "probe FAILED: $name"; return 1
}
p_pid1() { pidns_assert_init && scan_strays && [ "${#STRAYS[@]}" -eq 0 ]; }
p_home_hidden() { [ -n "$K1L_HOST_HOME" ] && [ ! -e "$K1L_HOST_HOME" ] && [ -z "$(ls -A /home)" ]; }
p_run_hidden() { [ ! -e "/run/user/$K1L_HOST_UID" ] && [ ! -e /run/dbus/system_bus_socket ]; }
p_env_clean() { [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}${DBUS_SESSION_BUS_ADDRESS:-}${XDG_RUNTIME_DIR:-}" ]; }
p_cgroup_hidden() { [ "$(stat -f -c %T /sys/fs/cgroup)" = tmpfs ] && [ ! -e /sys/fs/cgroup/cgroup.procs ]; }
p_gpu_hidden() { ! ls -d /dev/dri /dev/nvidia* >/dev/null 2>&1; }
p_net_lo_only() { [ "$(ip -o link show | awk -F': ' '{print $2}' | tr '\n' ' ')" = "lo " ]; }
p_abstract_sockets() {
  # Every abstract socket the host had (systemd user manager bus, X server, ...) must be
  # unreachable here, and a socket made here must be reachable (positive control).
  python3 -I - "$W/logs/host-abstract-sockets.txt" <<'PY'
import socket, sys
names = [l.rstrip("\n") for l in open(sys.argv[1]) if l.strip()]
own = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
own.bind("\0k1l-positive-control"); own.listen(1)
c = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
c.connect("\0k1l-positive-control"); c.close(); own.close()
reached = []
for n in names:
    for kind in (socket.SOCK_STREAM, socket.SOCK_SEQPACKET, socket.SOCK_DGRAM):
        s = socket.socket(socket.AF_UNIX, kind); s.settimeout(1)
        try:
            s.connect("\0" + n); reached.append(n)
        except OSError:
            pass
        finally:
            s.close()
print(f"host abstract sockets: {len(names)}, reachable here: {len(reached)} {reached[:5]}")
sys.exit(1 if reached or not names else 0)
PY
}
p_stray_scan_control() {
  ( exec sleep 300 </dev/null >/dev/null 2>&1 & echo "$!" >"$W/logs/nc.pid" )
  local nc seen=0 l
  nc="$(<"$W/logs/nc.pid")"
  scan_strays
  for l in "${STRAYS[@]}"; do [ "${l%% *}" = "$nc" ] && seen=1; done
  kill -KILL "$nc" 2>/dev/null
  wait_gone "$nc" 5
  [ "$seen" -eq 1 ]
}
# Directory handles (cwd, root, open directory fds) of the given pids that no longer resolve
# through their own path, i.e. directories the seal mounted over: "pid handle path" per line.
id_of() { stat -L -c '%d:%i' -- "$1" 2>/dev/null; }
hidden_handles() { # pid ...
  local pid h t
  for pid in "$@"; do
    for h in "/proc/$pid/cwd" "/proc/$pid/root" "/proc/$pid/fd/"*; do
      [ -d "$h" ] || continue
      t="$(readlink "$h" 2>/dev/null)" || continue
      [ -n "$(id_of "$h")" ] && [ "$(id_of "$h")" = "$(id_of "$t")" ] || echo "$pid ${h#/proc/$pid/} $t"
    done
  done
}
all_pids() { local d; for d in /proc/[0-9]*; do echo "${d#/proc/}"; done; }
# Paths under a base directory that resolve to one of the caller's directories
# (logs/host-dir-ids.txt): ".", "../" chains, "./src"-style children, and symlinks made here that
# point back at the checkout, the caller's cwd, HOME, or another process's cwd.
reaches_host() { # base [extra-symlink-target ...]
  local base="$1"; shift
  declare -A host=()
  local id path rel up="" n=0
  while read -r id path; do [ -n "$id" ] && host[$id]="$path"; done <"$W/logs/host-dir-ids.txt"
  [ "${#host[@]}" -gt 0 ] || { echo "no host directory ids recorded"; return 0; }
  local -a cands=(. src scripts .git)
  for n in $(seq 1 16); do up="${up}../"; cands+=("$up" "${up}src" "${up}scripts"); done
  for rel in "${cands[@]}"; do
    id="$(id_of "$base/$rel")" || continue
    [ -n "${host[$id]:-}" ] && echo "$base/$rel -> ${host[$id]}"
  done
  local links; links="$(mktemp -d "$W/logs/escape-links.XXXXXX")" || { echo "mktemp failed"; return 0; }
  local t k=0
  for t in "$K1L_HOST_ROOT" "$K1L_HOST_ROOT/src" "$K1L_HOST_PWD" "$K1L_HOST_HOME" \
           ../../../../../../../../../../../../../../.. /proc/1/cwd /proc/self/cwd "$@"; do
    k=$((k + 1)); ln -s -- "$t" "$links/l$k" || continue
    id="$(id_of "$links/l$k")" || continue
    [ -n "${host[$id]:-}" ] && echo "symlink -> $t reaches ${host[$id]}"
  done
  rm -rf -- "${links:?}"
  while IFS= read -r -d '' t; do
    id="$(id_of "$t")" || continue
    [ -n "${host[$id]:-}" ] && echo "symlink $t reaches ${host[$id]}"
  done < <(find -H "$base" -xdev -type l -print0 2>/dev/null)
}
# Negative controls: handles on directories taken BEFORE the seal (the host /tmp and the caller's
# checkout), held open by PID 1 and by a child started in the mounted-over /tmp. Both scans must
# flag them; then the handles are dropped.
p_hidden_handle_control() {
  ( cd -P "/proc/1/fd/$PRESEAL_TMP_FD" && exec sleep 300 </dev/null >/dev/null 2>&1 ) &
  local child=$! seen_child seen_fd
  local i; for i in $(seq 1 50); do [ "$(readlink "/proc/$child/exe" 2>/dev/null)" = "$(readlink -f "$(command -v sleep)")" ] && break; sleep 0.1; done
  seen_child="$(hidden_handles "$child" | grep -c ' cwd ')"
  seen_fd="$(hidden_handles 1 | grep -c " fd/$PRESEAL_TMP_FD ")"
  kill -KILL "$child" 2>/dev/null; wait "$child" 2>/dev/null
  echo "control: child in mounted-over /tmp flagged=$seen_child, PID 1 fd on it flagged=$seen_fd"
  [ "$seen_child" -ge 1 ] && [ "$seen_fd" -ge 1 ]
}
p_checkout_reach_control() {
  local hits; hits="$(reaches_host "/proc/1/fd/$PRESEAL_ROOT_FD" "/proc/1/fd/$PRESEAL_ROOT_FD")"
  echo "control: through a pre-seal handle on the checkout:"; echo "$hits"
  # ".", "src" and a symlink to the handle must all be seen.
  echo "$hits" | grep -q '/\. -> ' && echo "$hits" | grep -q '/src -> ' && echo "$hits" | grep -q '^symlink -> /proc/1/fd/'
}
drop_preseal_handles() { exec {PRESEAL_TMP_FD}<&- {PRESEAL_ROOT_FD}<&-; PRESEAL_TMP_FD=""; PRESEAL_ROOT_FD=""; }
p_cwd_sealed() {
  local c s h
  c="$(readlink /proc/1/cwd)"; s="$(readlink /proc/self/cwd)"
  echo "cwd: PID 1 $c, probe $s (run dir $W)"
  h="$(hidden_handles $(all_pids))"; [ -n "$h" ] && echo "hidden handles:" && echo "$h"
  case "$c" in "$W"|"$W"/*) ;; *) return 1 ;; esac
  case "$s" in "$W"|"$W"/*) ;; *) return 1 ;; esac
  [ -z "$h" ]
}
p_checkout_unreachable() {
  # Relative to the working directory itself ("."), not to its path: a directory that was mounted
  # over keeps its old contents for a process whose cwd it is.
  local hits; hits="$(reaches_host .)"
  [ -n "$hits" ] && echo "reachable from the working directory ($(readlink /proc/1/cwd)):" && echo "$hits"
  [ -z "$hits" ]
}
# Paths the scan reads on stdin that are writable here: access(W_OK) for any path, and for an
# existing regular file also an actual open for appending (O_WRONLY|O_APPEND, nothing written,
# so the file is left as it was).
writable_of() {
  local p
  while IFS= read -r p; do
    [ -n "$p" ] && [ -e "$p" ] || continue
    if [ -w "$p" ] || { [ -f "$p" ] && [ ! -L "$p" ] && { : >>"$p"; } 2>/dev/null; }; then echo "$p"; fi
  done
}
p_writable_scan_control() {
  # Negative control: the scan must flag a directory and a file that are writable here (the run
  # dir's logs), and the append-open alone must succeed on that file.
  local f="$W/logs/probes.log"
  [ "$(printf '%s\n' "$W/logs" "$f" | writable_of | paste -sd' ')" = "$W/logs $f" ] && { : >>"$f"; } 2>/dev/null
}
p_host_paths_readonly() {
  local hits
  hits="$(writable_of <"$W/logs/host-writable.txt")"
  echo "caller-writable host paths recorded: $(grep -c . "$W/logs/host-writable.txt"), writable here: $(grep -c . <<<"$hits")"
  [ -n "$hits" ] && echo "$hits" | head -n 50
  [ -z "$hits" ]
}
p_inherited_readonly() {
  # Every mount the namespace inherited from the host is read-only here, except the namespace's
  # own /proc; the seal's own tmpfs mounts and the run dir are the only writable places.
  local id mp opts procid bad=0
  # The mount id of the /proc this namespace sees (the topmost of the stacked /proc mounts).
  local fd; exec {fd}</proc
  procid="$(awk '$1 == "mnt_id:" {print $2}' "/proc/self/fdinfo/$fd")"; exec {fd}<&-
  [ -n "$procid" ] || { echo "cannot read the mount id of /proc"; return 1; }
  while read -r id _ _ _ mp opts _; do
    [[ "$INHERITED_MOUNT_IDS" == *" $id "* ]] || continue
    [ "$id" = "$procid" ] && continue
    case ",$opts," in *,ro,*) ;; *) echo "writable inherited mount: $mp ($opts)"; bad=1 ;; esac
  done </proc/self/mountinfo
  [ "$bad" -eq 0 ]
}
p_staged_readonly() {
  # The staged packages may be hard links to the caller's files, and the harness copy is what PID 1
  # is running: neither may be writable from inside.
  local f bad=0
  for f in "$W/pkgs" "$W/pkgs/"* "$W/harness" "$W/harness/scripts/ci/linux-native-acceptance.sh"; do
    [ -e "$f" ] && [ -w "$f" ] && { echo "writable: $f"; bad=1; }
  done
  [ "$bad" -eq 0 ]
}
p_socket_scan_control() {
  local before after
  before="$(listening)"
  python3 -I -c 'import socket,time; s=socket.socket(); s.bind(("127.0.0.1",0)); s.listen(1); time.sleep(30)' &
  local lp=$!
  local i; for i in $(seq 1 50); do after="$(listening)"; [ "$after" != "$before" ] && break; sleep 0.1; done
  kill -KILL "$lp" 2>/dev/null; wait "$lp" 2>/dev/null
  [ "$after" != "$before" ] && [ "$(listening)" = "$before" ]
}

p_unseal_refused() {
  # A fixture started exactly as the app is (the same launcher, in the background, from the run
  # dir) tries to undo the seal with mount operations; every attempt must be refused. It must also
  # run with no effective capability, with no_new_privs, and in a user and mount namespace of its
  # own (not PID 1's).
  local out="$W/logs/unseal-attempt.log" rc caps nnp user mnt
  "${CONFINE[@]}" env -i PATH="$PATH" HOME="$W" bash "$HERE/unseal-attempt.sh" </dev/null >"$out" 2>&1 &
  wait "$!"; rc=$?
  cat "$out"
  read -r _ caps _ nnp < <(grep '^caps:' "$out")
  read -r _ _ user _ mnt < <(grep '^ns:' "$out")
  [ "$rc" -eq 0 ] || { echo "an attempt to undo the seal succeeded (rc=$rc)"; return 1; }
  [ "$(grep -c ': refused$' "$out")" -eq 9 ] || { echo "expected 9 refused attempts"; return 1; }
  [ "$caps" = 0000000000000000 ] || { echo "effective capabilities: $caps"; return 1; }
  [ "$nnp" = 1 ] || { echo "no_new_privs not set"; return 1; }
  [ -n "$user" ] && [ "$user" != "$(readlink /proc/self/ns/user)" ] || { echo "same user namespace as PID 1"; return 1; }
  [ -n "$mnt" ] && [ "$mnt" != "$(readlink /proc/self/ns/mnt)" ] || { echo "same mount namespace as PID 1"; return 1; }
}
p_seal_intact() { p_inherited_readonly && p_home_hidden && p_staged_readonly; }

listening() { # [exempt-pid ...]: listening TCP/UDP/unix sockets in this network namespace,
  # sorted, leaving out sockets held only by the exempt pids (the session's own services).
  local ex=" $* "
  { ss -Hlntup; ss -Hlxp; } 2>/dev/null | awk -v ex="$ex" '{
      proto = $1; addr = $5; owned = 0; other = 0; line = $0
      while (match(line, /pid=[0-9]+/)) {
        pid = substr(line, RSTART + 4, RLENGTH - 4); line = substr(line, RSTART + RLENGTH)
        if (index(ex, " " pid " ")) owned = 1; else other = 1
      }
      if (owned && !other) next
      print proto, addr
    }' | sort -u
}

alive() { [ -e "/proc/$1" ] && [ "$(state_of "$1")" != Z ]; }
state_of() { local s; { IFS= read -r s <"/proc/$1/stat"; } 2>/dev/null || return 1; s="${s##*) }"; echo "${s%% *}"; }
ppid_of() { local s; { IFS= read -r s <"/proc/$1/stat"; } 2>/dev/null || return 1; s="${s##*) }"; s="${s#* }"; echo "${s%% *}"; }
wait_gone() { # pid secs
  local i; for i in $(seq 1 $(( $2 * 10 ))); do alive "$1" || return 0; sleep 0.1; done
  ! alive "$1"
}

# Descendants of a pid (excluding it): "pid exe" per line.
descendants() {
  local root="$1" d pid pp
  declare -A kids=()
  for d in /proc/[0-9]*; do
    pid="${d#/proc/}"; pp="$(ppid_of "$pid")" || continue
    kids[$pp]="${kids[$pp]:-} $pid"
  done
  local queue=("$root") cur c
  while [ "${#queue[@]}" -gt 0 ]; do
    cur="${queue[0]}"; queue=("${queue[@]:1}")
    for c in ${kids[$cur]:-}; do
      alive "$c" || { queue+=("$c"); continue; }
      echo "$c $(readlink "/proc/$c/exe" 2>/dev/null || echo '?')"
      queue+=("$c")
    done
  done
}

# Sidecars among the descendants of the app: "name pid exe" per line.
sidecars_of() {
  local pid exe name
  while read -r pid exe; do
    exe="${exe% (deleted)}"; name="${exe##*/}"
    case " $SIDECAR_NAMES " in *" $name "*) echo "$name $pid $exe" ;; esac
  done < <(descendants "$1")
}

have_required() { # app_pid
  local s list; list="$(sidecars_of "$1" | awk '{print $1}' | sort -u | tr '\n' ' ')"
  for s in $K1L_REQUIRED; do case " $list " in *" $s "*) ;; *) return 1 ;; esac; done
}

# #772: why a required sidecar is not running at the deadline. $1 kind, $2 label, $3 the
# "name pid" lines of every required sidecar seen during the wait. Names the cause per sidecar
# (never spawned, or started and exited), copies the app's log folder (XDG_DATA_HOME/<identifier>/
# logs: the supervisor's per-sidecar logs and crash records) and the LOCK files under HOME next to
# the run logs, and prints the newest lines of each missing sidecar's own log into the summary.
explain_missing() {
  local kind="$1" label="$2" seen="$3" s pids now applogs out
  if [ -n "${KEYRING_PID:-}" ] && ! kill -0 "$KEYRING_PID" 2>/dev/null; then
    say "    cause: the session keyring daemon (pid $KEYRING_PID) is not running, so the app cannot read its keychain"
  fi
  now="$(sidecars_of "$APP_PID" | awk '{print $1}' | sort -u | tr '\n' ' ')"
  applogs="$HOME_DIR/.local/share/ai.citrate.core/logs"
  out="$W/logs/fail-$kind-$label"
  mkdir -p "$out"
  for s in $K1L_REQUIRED; do
    case " $now " in *" $s "*) continue ;; esac
    pids="$(awk -v n="$s" '$1 == n {print $2}' <<<"$seen" | sort -un | paste -sd, -)"
    if [ -n "$pids" ]; then
      say "    cause: $s started (pid $pids) and exited before the deadline"
    else
      say "    cause: $s was never spawned by the app"
    fi
    if [ -f "$applogs/sidecars/$s.log" ]; then
      tail -n 20 "$applogs/sidecars/$s.log" | sed "s|^|    app log sidecars/$s.log: |" | tee -a "$SUMMARY"
    else
      say "    app log sidecars/$s.log: none (this package may predate per-sidecar logs)"
    fi
  done
  [ -d "$applogs" ] && cp -a "$applogs" "$out/app-logs" 2>/dev/null
  find "$HOME_DIR" -name LOCK -printf '%p %s bytes, modified %TY-%Tm-%Td %TH:%TM:%TS\n' >"$out/locks.txt" 2>/dev/null
  say "    logs: logs/${out##*/}/ (app log folder, LOCK files: $(wc -l <"$out/locks.txt" | tr -d ' '))"
  # LQ-WP14: every process in this namespace holding a LOCK file under this run's home (a previous
  # scenario's node still exiting, or a stray), which would keep a new node from opening its RocksDB.
  local d f l
  for d in /proc/[0-9]*; do
    for f in "$d"/fd/*; do
      l="$(readlink "$f" 2>/dev/null)" || continue
      [[ "$l" == "$HOME_DIR"/*/LOCK ]] || continue
      say "    LOCK held: ${l#"$HOME_DIR"/} by pid ${d#/proc/} ($(tr '\0' ' ' <"$d/cmdline" 2>/dev/null | cut -c1-120))"
    done
  done
}

# LQ-WP16: resident set size of one pid in MB (one decimal), from /proc/<pid>/status VmRSS (kB).
# Bash builtins only (no program is started for the reading).
rss_mb() { # pid
  local k v _
  while read -r k v _; do
    [ "$k" = "VmRSS:" ] && { printf '%d.%d' $((v / 1024)) $(((v % 1024) * 10 / 1024)); return 0; }
  done 2>/dev/null <"/proc/$1/status"
  return 1
}

json_str() { local s="${1//\\/\\\\}"; s="${s//\"/\\\"}"; printf '"%s"' "${s//[$'\001'-$'\037']/?}"; }

# LQ-WP16: logs/perf-<kind>.json for the launch of the package under test (K1L_PERF_IDLE_SECS > 0).
# launch_to_sidecars_s = app start to every K1L_REQUIRED sidecar running. RSS is read once,
# K1L_PERF_IDLE_SECS after app start. The app is its whole process tree minus the sidecars (for an
# AppImage the started pid is the AppImage runtime, not the app; the WebKit helpers are the app's
# too), listed per process name in app_processes, its total recorded as "citrate-core"; each sidecar
# is summed per name. The runner label carries the kind (<runner>/<kind>), so perf-budget.mjs never
# mixes deb and AppImage runs in one baseline (one runner type per budget).
perf_record() { # kind label t0_epochrealtime t_up_epochrealtime
  local kind="$1" label="$2" t0="$3" tup="$4" now wait name pid exe mb out="$W/logs/perf-$kind.json"
  case "$label" in fresh|update) ;; *) return 0 ;; esac
  [ "${K1L_PERF_IDLE_SECS:-0}" -gt 0 ] 2>/dev/null || return 0
  local -i us0=$(( ${t0/./} )) usup=$(( ${tup/./} ))
  now="${EPOCHREALTIME/./}"; wait=$(( (us0 + K1L_PERF_IDLE_SECS * 1000000 - now) / 1000000 ))
  [ "$wait" -gt 0 ] && sleep "$wait"
  alive "$APP_PID" || { fail "$kind perf [$label]: the app exited before the ${K1L_PERF_IDLE_SECS}s RSS reading"; return 1; }
  local -A by=() appby=()
  mb="$(rss_mb "$APP_PID")" || { fail "$kind perf [$label]: no VmRSS for the app (pid $APP_PID)"; return 1; }
  exe="$(readlink "/proc/$APP_PID/exe" 2>/dev/null || echo app)"; exe="${exe% (deleted)}"
  appby[${exe##*/}]="$mb"
  local app="$mb"
  while read -r pid exe; do
    exe="${exe% (deleted)}"; name="${exe##*/}"
    mb="$(rss_mb "$pid")" || continue
    case " $SIDECAR_NAMES " in
      *" $name "*) by[$name]="$(awk -v a="${by[$name]:-0}" -v b="$mb" 'BEGIN{printf "%.1f", a + b}' </dev/null)" ;;
      *) appby[$name]="$(awk -v a="${appby[$name]:-0}" -v b="$mb" 'BEGIN{printf "%.1f", a + b}' </dev/null)"
         app="$(awk -v a="$app" -v b="$mb" 'BEGIN{printf "%.1f", a + b}' </dev/null)" ;;
    esac
  done < <(descendants "$APP_PID")
  by[citrate-core]="$app"
  local launch; launch="$(awk -v d=$((usup - us0)) 'BEGIN{printf "%.1f", d / 1000000}' </dev/null)"
  local runner="${K1L_PERF_RUNNER:-}"; [ -n "$runner" ] && runner="$runner/$kind"
  {
    printf '{"version": %s, "runner": %s, "url": %s, "kind": %s, ' "$(json_str "${K1L_PERF_VERSION:-}")" \
      "$(json_str "$runner")" "$(json_str "${K1L_PERF_URL:-}")" "$(json_str "$kind")"
    printf '"idle_secs": %d, "launch_to_sidecars_s": %s, "idle_rss_mb_app": %s, "rss_mb_by_process": {' \
      "$K1L_PERF_IDLE_SECS" "$launch" "$app"
    local first=1; for name in $(printf '%s\n' "${!by[@]}" | sort); do
      [ $first -eq 1 ] || printf ', '; first=0; printf '%s: %s' "$(json_str "$name")" "${by[$name]}"
    done
    printf '}, "app_processes": {'
    first=1; for name in $(printf '%s\n' "${!appby[@]}" | sort); do
      [ $first -eq 1 ] || printf ', '; first=0; printf '%s: %s' "$(json_str "$name")" "${appby[$name]}"
    done
    printf '}}\n'
  } >"$out"
  pass "$kind perf [$label]: launch_to_sidecars_s $launch, idle RSS app ${app} MB ($(printf '%s ' "${!appby[@]}")) at ${K1L_PERF_IDLE_SECS}s (logs/${out##*/})"
}

APP_PID=""
# A launch whose session keyring dies while the harness waits for the sidecars (review R2b of #1480:
# job 141794181875, the daemon aborted 0-3 s after a normal quit, after the pre-launch check) is
# stopped, the keyring is started again and the launch is tried once more; a second death in the same
# leg is a FAIL. It also fails fast instead of waiting the whole launch timeout on a dead keyring.
launch_app() { # kind label
  local rc
  launch_once "$1" "$2"; rc=$?
  [ "$rc" -eq 3 ] || return "$rc"
  say "     $1 session: the session keyring daemon (pid $KEYRING_PID) died during launch [$2] start-up; stopped the app, starting the keyring again and launching once more"
  launch_once "$1" "$2"; rc=$?
  if [ "$rc" -eq 3 ]; then
    fail "$1 launch [$2]: the session keyring daemon died again during start-up (twice in one leg)"
    return 1
  fi
  return "$rc"
}

launch_once() { # kind label; 0 up, 1 failed, 3 the session keyring died while waiting
  local kind="$1" label="$2" t0 tup=""
  ensure_keyring "$kind" "$label" || { fail "$kind launch [$label]: the session keyring daemon died and could not be started again"; return 1; }
  t0="$EPOCHREALTIME"
  local log="$W/logs/app-$kind-$label.log"
  local -a envv=(HOME="$HOME_DIR" XDG_CONFIG_HOME="$HOME_DIR/.config" XDG_DATA_HOME="$HOME_DIR/.local/share"
    XDG_CACHE_HOME="$HOME_DIR/.cache" XDG_STATE_HOME="$HOME_DIR/.local/state"
    XDG_RUNTIME_DIR="$XRT" DBUS_SESSION_BUS_ADDRESS="unix:path=$XRT/bus" DISPLAY="$K1L_PRIVATE_DISPLAY"
    NO_AT_BRIDGE=1 TMPDIR=/tmp)
  # shellcheck disable=SC2206 # K1L_EXTRA_ENV is a space-separated list of NAME=value
  [ -n "$K1L_EXTRA_ENV" ] && envv+=($K1L_EXTRA_ENV)
  if [ "$kind" = appimage ]; then envv+=(APPIMAGE_EXTRACT_AND_RUN=1); fi
  "${CONFINE[@]}" env "${envv[@]}" "$APP_EXE" </dev/null >>"$log" 2>&1 &
  APP_PID=$!
  local i seen="" kr_died=0
  for i in $(seq 1 "$K1L_LAUNCH_TIMEOUT"); do
    alive "$APP_PID" || break
    if [ -n "${KEYRING_PID:-}" ] && ! kill -0 "$KEYRING_PID" 2>/dev/null; then kr_died=1; break; fi
    have_required "$APP_PID" && { tup="$EPOCHREALTIME"; break; }
    seen="$seen$(sidecars_of "$APP_PID" | awk '{print $1, $2}')"$'\n'
    sleep 1
  done
  if [ "$kr_died" -eq 1 ] && ! have_required "$APP_PID"; then
    local -a kids; mapfile -t kids < <(descendants "$APP_PID" | awk '{print $1}')
    force_stop "$APP_PID" "${kids[@]}"; wait "$APP_PID" 2>/dev/null
    stop_strays; return 3
  fi
  if ! alive "$APP_PID"; then
    fail "$kind launch [$label]: the app exited during start-up (log: logs/${log##*/})"
    tail -n 20 "$log" | sed 's/^/    | /' | tee -a "$SUMMARY"
    stop_strays; return 1
  fi
  if ! have_required "$APP_PID"; then
    fail "$kind launch [$label]: required sidecar(s) '$K1L_REQUIRED' not running after ${K1L_LAUNCH_TIMEOUT}s"
    sidecars_of "$APP_PID" | sed 's/^/    running: /' | tee -a "$SUMMARY"
    explain_missing "$kind" "$label" "$seen"
    tail -n 20 "$log" | sed 's/^/    | /' | tee -a "$SUMMARY"
    stop_strays; return 1
  fi
  sleep "$K1L_SETTLE_SECS"
  local wins=""
  if [ "$K1L_QUIT" = x11 ]; then
    local p
    for p in "$APP_PID" $(descendants "$APP_PID" | awk '{print $1}'); do
      wins="$wins$("${CONFINE[@]}" env DISPLAY="$K1L_PRIVATE_DISPLAY" python3 -I "$HERE/x11_windows.py" list "$p" 2>/dev/null)"
    done
  fi
  pass "$kind launch [$label] in ${i}s: sidecars $(sidecars_of "$APP_PID" | awk '{print $1}' | sort | uniq -c | awk '{print $2 (($1>1)?"x"$1:"")}' | tr '\n' ' ')${wins:+ window: ${wins%%$'\n'*}}"
  sidecars_of "$APP_PID" >"$W/logs/sidecars-$kind-$label.txt"
  perf_record "$kind" "$label" "$t0" "${tup:-$EPOCHREALTIME}" || return 1
  return 0
}

quit_app() { # kind label → app and everything it started gone, no listener left
  local kind="$1" label="$2" t0=$SECONDS asked=0 p
  local -a before; mapfile -t before < <(descendants "$APP_PID" | awk '{print $1}')
  if [ "$K1L_QUIT" = x11 ]; then
    for p in "$APP_PID" "${before[@]}"; do
      "${CONFINE[@]}" env DISPLAY="$K1L_PRIVATE_DISPLAY" python3 -I "$HERE/x11_windows.py" close "$p" >>"$W/logs/quit.log" 2>&1 && asked=1
    done
    [ "$asked" -eq 1 ] || { fail "$kind quit [$label]: no window of the app accepts WM_DELETE_WINDOW"; force_stop "${before[@]}"; return 1; }
  else
    kill -TERM "$APP_PID" 2>/dev/null
  fi
  if ! wait_gone "$APP_PID" "$K1L_QUIT_TIMEOUT"; then
    fail "$kind quit [$label]: the app was still running ${K1L_QUIT_TIMEOUT}s after quit"
    force_stop "$APP_PID" "${before[@]}"; return 1
  fi
  wait "$APP_PID" 2>/dev/null
  local left=() i
  for i in $(seq 1 "$K1L_QUIT_TIMEOUT"); do
    infra_tree
    scan_strays 1 "${INFRA_TREE[@]}"
    [ "${#STRAYS[@]}" -eq 0 ] && break
    sleep 1
  done
  left=("${STRAYS[@]}")
  local svc; svc="$(for p in "${INFRA_TREE[@]}"; do case " ${INFRA_PIDS[*]} " in *" $p "*) ;; *) readlink "/proc/$p/exe" 2>/dev/null ;; esac; done | sed 's|.*/||' | sort -u | tr '\n' ' ')"
  [ -n "$svc" ] && say "     $kind quit [$label]: session services the private bus started (not counted): $svc"
  local now; now="$(listening "${INFRA_TREE[@]}")"
  if [ "${#left[@]}" -ne 0 ]; then
    fail "$kind quit [$label]: ${#left[@]} process(es) left after quit"
    printf '    left: %s\n' "${left[@]}" | tee -a "$SUMMARY"
    local l; for l in "${left[@]}"; do kill -KILL "${l%% *}" 2>/dev/null; done
    return 1
  fi
  if [ "$now" != "$BASE_SOCKETS" ]; then
    fail "$kind quit [$label]: listening sockets left after quit"
    comm -13 <(echo "$BASE_SOCKETS") <(echo "$now") | sed 's/^/    socket: /' | tee -a "$SUMMARY"
    return 1
  fi
  pass "$kind quit [$label] in $((SECONDS - t0))s: no process and no listening socket left"
}

# The session's own processes: Xvfb, the private bus, the keyring, and anything the bus started
# (for example dconf-service). On a desktop these belong to the login session, not to the app.
INFRA_TREE=()
infra_tree() {
  INFRA_TREE=("${INFRA_PIDS[@]}")
  local p c
  for p in "${INFRA_PIDS[@]}"; do
    for c in $(descendants "$p" | awk '{print $1}'); do INFRA_TREE+=("$c"); done
  done
}

# After a failed step: end every process that is not the session's (the app, its sidecars, any
# orphans), so the next step starts clean. Only pids inside this namespace exist to be signalled.
stop_strays() {
  infra_tree
  scan_strays 1 "${INFRA_TREE[@]}"
  local l; for l in "${STRAYS[@]}"; do kill -KILL "${l%% *}" 2>/dev/null; done
  sleep 1
}

force_stop() { local p; for p in "$@"; do kill -KILL "$p" 2>/dev/null; done; sleep 1; }

scenario_restart() { # kind
  local kind="$1" old new exe line i
  line="$(sidecars_of "$APP_PID" | awk -v t="$K1L_RESTART_TARGET" '$1 == t {print; exit}')"
  [ -n "$line" ] || { fail "$kind restart: no '$K1L_RESTART_TARGET' sidecar to kill"; return 1; }
  old="$(echo "$line" | awk '{print $2}')"; exe="$(echo "$line" | awk '{print $3}')"
  # Every process running the target binary before the kill, anywhere in the namespace: only a
  # pid outside this set counts as the restart (another instance that was already running is not).
  local -a before=() ; local d
  for d in /proc/[0-9]*; do
    [ "$(readlink "$d/exe" 2>/dev/null)" = "$exe" ] && before+=("${d#/proc/}")
  done
  kill -KILL "$old"
  for i in $(seq 1 "$K1L_RESTART_TIMEOUT"); do
    new="$(sidecars_of "$APP_PID" | awk -v e="$exe" -v b=" ${before[*]} " '$3 == e && !index(b, " " $2 " ") {print $2; exit}')"
    [ -n "$new" ] && ! alive "$old" && break
    sleep 1
  done
  if [ -n "$new" ] && ! alive "$old"; then
    pass "$kind restart: $K1L_RESTART_TARGET killed (pid $old), started again as pid $new in ${i}s (new pid; ${#before[@]} instance(s) before the kill)"
  else
    fail "$kind restart: $K1L_RESTART_TARGET (pid $old) not started again within ${K1L_RESTART_TIMEOUT}s (pids before the kill: ${before[*]})"
    return 1
  fi
}

scenario_reap() { # kind
  local kind="$1" orphans=() pid name exe i
  launch_app "$kind" crash-1 || return 1
  local -a sc; mapfile -t sc < <(sidecars_of "$APP_PID")
  # Kill the app process itself (for the AppImage, the process running citrate-core).
  local victim="$APP_PID" p e
  for p in $(descendants "$APP_PID" | awk '$2 ~ /\/citrate-core$/ {print $1}'); do victim="$p"; done
  kill -KILL "$victim"; [ "$victim" != "$APP_PID" ] && kill -KILL "$APP_PID" 2>/dev/null
  wait "$APP_PID" 2>/dev/null
  sleep 2
  for line in "${sc[@]}"; do
    read -r name pid exe <<<"$line"; alive "$pid" && orphans+=("$name:$pid")
  done
  say "     $kind reap: after SIGKILL of the app, ${#orphans[@]} sidecar(s) still running: ${orphans[*]:-none}"
  launch_app "$kind" crash-2 || { force_stop "${orphans[@]##*:}"; return 1; }
  local left=() o
  for i in $(seq 1 "$K1L_QUIT_TIMEOUT"); do
    left=(); for o in "${orphans[@]}"; do alive "${o##*:}" && left+=("$o"); done
    [ "${#left[@]}" -eq 0 ] && break
    sleep 1
  done
  if [ "${#left[@]}" -eq 0 ]; then
    pass "$kind reap: the relaunch stopped all ${#orphans[@]} orphaned sidecar(s) of the killed run"
  else
    fail "$kind reap: orphaned sidecar(s) of the killed run still running after relaunch: ${left[*]}"
    force_stop "${left[@]##*:}"
  fi
  quit_app "$kind" crash-2
}

install_pkg() { # kind role
  local kind="$1" role="$2"
  if [ "$kind" = deb ]; then
    local R="$W/root-deb"
    if [ ! -d "$R/var/lib/dpkg" ]; then
      mkdir -p "$R/var/lib/dpkg/updates" "$R/var/lib/dpkg/info" "$R/var/lib/dpkg/triggers" && : >"$R/var/lib/dpkg/status"
    fi
    "${CONFINE[@]}" dpkg --force-not-root --force-depends --force-script-chrootless --root="$R" \
      --log="$W/logs/dpkg.log" -i "$W/pkgs/$role.deb" >>"$W/logs/dpkg.out" 2>&1 ||
      { fail "$kind install $role: dpkg -i failed (logs/dpkg.out)"; return 1; }
    APP_EXE="$R/usr/bin/citrate-core"
    say "     $kind install $role: dpkg -i -> citrate-core $(dpkg --root="$R" -s citrate-core 2>/dev/null | awk '/^Version:/ {print $2}')"
  else
    mkdir -p "$W/apps"
    cp -f "$W/pkgs/$role.AppImage" "$W/apps/Citrate-Core.AppImage.new" && chmod +x "$W/apps/Citrate-Core.AppImage.new" &&
      mv -f "$W/apps/Citrate-Core.AppImage.new" "$W/apps/Citrate-Core.AppImage" ||
      { fail "$kind install $role: could not place the AppImage"; return 1; }
    APP_EXE="$W/apps/Citrate-Core.AppImage"
    say "     $kind install $role: AppImage $(sha256sum <"$APP_EXE" | cut -c1-16)"
  fi
}

# After an update, the sidecars must be the new package's binaries (not the old ones).
check_sidecars_are_new() { # kind
  local kind="$1" name pid exe ref want got bad=0
  while read -r name pid exe; do
    got="$(sha256sum <"/proc/$pid/exe" 2>/dev/null | cut -d' ' -f1)"
    if [ "$kind" = deb ]; then ref="$(ref_binary deb "$exe" "$W/root-deb")"
    else ref="$(ref_binary appimage "$exe" "$W/ref-appimage-to/squashfs-root")"; fi
    want=""; [ -z "$ref" ] || want="$(sha256sum <"$ref" 2>/dev/null | cut -d' ' -f1)"
    [ -n "$got" ] && [ -n "$want" ] && [ "$got" = "$want" ] || { bad=1; say "    $name pid $pid ($exe) runs ${got:0:12}, new package has ${want:0:12} (${ref:-no reference path})"; }
  done < <(sidecars_of "$APP_PID")
  [ "$bad" -eq 0 ]
}

# K1L_RPC_PROBE=1 (LQ-WP15 branch-build): after a launch passed, the app's own node must answer
# citrate_nodeIdentity on its local RPC with chain 40204 and the genesis (and, at the cut's rev, the
# consensus fingerprint) of release/network-cut.json; linux-native-acceptance/node-rpc-probe.py.
rpc_probe() { # kind label
  [ "${K1L_RPC_PROBE:-0}" = 1 ] || return 0
  local kind="$1" label="$2" out rc
  out="$("${CONFINE[@]}" python3 -I "$HERE/node-rpc-probe.py" --chain-id 0x9d0c --genesis "$K1L_WANT_GENESIS" \
    --fingerprint "$K1L_WANT_FINGERPRINT" --chain-rev "$K1L_WANT_CHAIN_REV" --timeout "$K1L_RPC_TIMEOUT" 2>&1)"
  rc=$?
  printf '%s\n' "$out" >"$W/logs/rpc-$kind-$label.txt"
  if [ "$rc" -eq 0 ]; then
    pass "$kind rpc [$label]: the node answers on 127.0.0.1:8545 with chain 40204 and the genesis of release/network-cut.json ($(grep -c '^PASS' <<<"$out") checks; logs/rpc-$kind-$label.txt)"
  else
    fail "$kind rpc [$label]: $(grep '^FAIL' <<<"$out" | head -n 3 | paste -sd ';' -) (logs/rpc-$kind-$label.txt)"
  fi
}

run_kind() { # kind
  local kind="$1"
  HOME_DIR="$W/home-$kind"; mkdir -p "$HOME_DIR"
  start_session_services "$kind" || { fail "$kind session: could not start the private bus/keyring"; return 1; }
  infra_tree; BASE_SOCKETS="$(listening "${INFRA_TREE[@]}")"
  if [ "$kind" = appimage ]; then
    # Reference copy of the new AppImage's files, to identify the binaries it runs.
    # (The staged package is a hard link and may not be executable; run a private copy.)
    ( mkdir -p "$W/ref-appimage-to" && cp "$W/pkgs/to.AppImage" "$W/ref-to.AppImage" && chmod +x "$W/ref-to.AppImage" &&
      "${CONFINE[@]}" env -C "$W/ref-appimage-to" "$W/ref-to.AppImage" --appimage-extract >>"$W/logs/ref-extract.log" 2>&1 &&
      true ) && rm -f -- "$W/ref-to.AppImage"
    [ -x "$W/ref-appimage-to/squashfs-root/usr/bin/citrate-core" ] ||
      say "     $kind: could not extract the new AppImage for reference (logs/ref-extract.log)"
  fi
  local from=0; [ -f "$W/pkgs/from.$( [ "$kind" = deb ] && echo deb || echo AppImage)" ] && from=1
  if [ "$from" -eq 1 ]; then
    install_pkg "$kind" from || return 1
    if launch_app "$kind" from; then quit_app "$kind" from; else force_stop $(descendants "$APP_PID" | awk '{print $1}') "$APP_PID"; fi
    local data_before; data_before="$(find "$HOME_DIR" -mindepth 1 -maxdepth 4 -type d | wc -l)"
    install_pkg "$kind" to || return 1
    if launch_app "$kind" update; then
      rpc_probe "$kind" update
      if check_sidecars_are_new "$kind"; then
        pass "$kind update: relaunch over the old install runs the new package's sidecars; HOME kept ($data_before dirs before)"
      else
        fail "$kind update: a sidecar after the update is not the new package's binary"
      fi
    else
      fail "$kind update: the new package did not launch over the old install"
      force_stop $(descendants "$APP_PID" | awk '{print $1}') "$APP_PID"
      return 1
    fi
  else
    install_pkg "$kind" to || return 1
    launch_app "$kind" fresh || { force_stop $(descendants "$APP_PID" | awk '{print $1}') "$APP_PID"; return 1; }
    rpc_probe "$kind" fresh
  fi
  scenario_restart "$kind"
  quit_app "$kind" after-restart
  scenario_reap "$kind"
  stop_session_services
}

# --------------------------------------------------------------------------------------------
# acp (--acp): one real ACP turn per bundled agent, and one approval card nobody answers, in the
# installed package. Nothing is added to the app: WebKitWebDriver starts it (the platform webview
# offers automation to an app started with TAURI_WEBVIEW_AUTOMATION=true), acp-drive.py calls the
# chat's own commands from the app's page, and the app's supervisor starts the stand-in model
# server through its developer override CITRATE_LLAMA_SERVER_BIN. Fresh HOME; the only seeded
# state is a placeholder model file marked verified. The app is quit as a member quits it, and
# must leave no process and no listener, like every other leg.
# --------------------------------------------------------------------------------------------
run_acp() { # kind (deb)
  local kind="$1" tag="acp-$1"
  HOME_DIR="$W/home-$tag"; mkdir -p "$HOME_DIR"
  start_session_services "$tag" || { fail "$tag session: could not start the private bus/keyring"; return 1; }
  infra_tree; BASE_SOCKETS="$(listening "${INFRA_TREE[@]}")"
  install_pkg "$kind" to || { stop_session_services; return 1; }
  local data="$HOME_DIR/.local/share/ai.citrate.core" dir="$W/$tag" calls="$W/logs/$tag-model-calls.jsonl"
  mkdir -p "$data/models" "$dir" &&
    printf 'placeholder for packaged ACP acceptance; never loaded\n' >"$data/models/$K1L_ACP_MODEL_FILE" &&
    printf '{"verified":true}\n' >"$data/models/$K1L_ACP_MODEL_FILE.status.json" &&
    printf '#!/bin/sh\nexec python3 -I "%s" --k1l-log "%s" --k1l-side-effect "%s" "$@"\n' \
      "$HERE/acp-model-stub.py" "$calls" "$dir/side-effect" >"$dir/llama-server" &&
    chmod 0755 "$dir/llama-server" || { fail "$tag: could not prepare the HOME"; stop_session_services; return 1; }
  ensure_keyring "$tag" drive || { fail "$tag: the session keyring daemon died and could not be started again"; stop_session_services; return 1; }
  local -a envv=(HOME="$HOME_DIR" XDG_CONFIG_HOME="$HOME_DIR/.config" XDG_DATA_HOME="$HOME_DIR/.local/share"
    XDG_CACHE_HOME="$HOME_DIR/.cache" XDG_STATE_HOME="$HOME_DIR/.local/state"
    XDG_RUNTIME_DIR="$XRT" DBUS_SESSION_BUS_ADDRESS="unix:path=$XRT/bus" DISPLAY="$K1L_PRIVATE_DISPLAY"
    NO_AT_BRIDGE=1 TMPDIR=/tmp TAURI_WEBVIEW_AUTOMATION=true CITRATE_LLAMA_SERVER_BIN="$dir/llama-server")
  # shellcheck disable=SC2206 # K1L_EXTRA_ENV is a space-separated list of NAME=value
  [ -n "$K1L_EXTRA_ENV" ] && envv+=($K1L_EXTRA_ENV)
  "${CONFINE[@]}" env "${envv[@]}" WebKitWebDriver --host=127.0.0.1 --port="$ACP_DRIVER_PORT" </dev/null >>"$W/logs/$tag-webdriver.log" 2>&1 &
  local drv=$!
  local -a card=()
  [ -z "$K1L_ACP_PERMISSION_AGENT" ] || card=(--permission-agent "$K1L_ACP_PERMISSION_AGENT" --permission-marker K1L-ACP-PERMISSION
    --side-effect "$dir/side-effect" --no-answer-secs "$K1L_ACP_NO_ANSWER_SECS")
  "${CONFINE[@]}" env "${envv[@]}" python3 -I "$HERE/acp-drive.py" --driver "http://127.0.0.1:$ACP_DRIVER_PORT" --app "$APP_EXE" \
    --agents "${K1L_ACP_AGENTS// /,}" --expect-text "K1L-ACP-STUB-OK: the packaged turn reached the stand-in model." \
    --bundle-root "$W/root-$kind" --stub-log "$calls" --out "$W/logs/$tag" --turn-timeout "$K1L_ACP_TURN_TIMEOUT" \
    --keep-app "${card[@]}" </dev/null >"$W/logs/$tag-drive.log" 2>&1
  local rc=$? line n_pass=0 n_fail=0
  while IFS= read -r line; do
    case "$line" in
      "PASS "*) say "$line"; n_pass=$((n_pass + 1)) ;;
      "FAIL "*) say "$line"; n_fail=$((n_fail + 1)); FAILED=1 ;;
    esac
  done <"$W/logs/$tag-drive.log"
  if [ "$rc" -ne 0 ] && [ "$n_fail" -eq 0 ]; then
    fail "$tag: the drive ended with status $rc and no verdict (logs/$tag-drive.log)"
    tail -n 20 "$W/logs/$tag-drive.log" | sed 's/^/    | /' | tee -a "$SUMMARY"
  fi
  [ "$rc" -ne 0 ] || [ "$n_fail" -ne 0 ] || pass "$tag: $n_pass checks on the packaged app (record: logs/$tag/acp-record.json; the stand-in model's calls: logs/${calls##*/})"
  [ ! -e "$dir/side-effect" ] || fail "$tag: the file an unanswered shell call would create exists"
  # The app WebKitWebDriver started, to quit it as the other legs do.
  local p exe; APP_PID=""
  while read -r p exe; do
    # No early exit: descendants would write the rest of its list into a closed pipe.
    [ -z "$APP_PID" ] && [ "${exe% (deleted)}" = "$APP_EXE" ] && APP_PID="$p"
  done < <(descendants "$drv")
  if [ -z "$APP_PID" ]; then
    fail "$tag: the app is not running at the end of the drive (logs/$tag-webdriver.log)"
    kill -TERM "$drv" 2>/dev/null; wait_gone "$drv" 5 || kill -KILL "$drv" 2>/dev/null
    stop_strays; stop_session_services; return 1
  fi
  sidecars_of "$APP_PID" >"$W/logs/sidecars-$tag.txt"
  # The driver is the session's, not the app's, while the app is quit and the leftovers are counted.
  INFRA_PIDS+=("$drv")
  quit_app "$tag" after-turns || stop_strays
  kill -TERM "$drv" 2>/dev/null; wait_gone "$drv" 5 || kill -KILL "$drv" 2>/dev/null
  local -a keep=(); for p in "${INFRA_PIDS[@]}"; do [ "$p" = "$drv" ] || keep+=("$p"); done
  INFRA_PIDS=("${keep[@]}")
  stop_session_services
}

XRT=""
SESSION_SENV=()
KEYRING_PID=""
# The session's throwaway keyring (started by start_session_services, and again by ensure_keyring).
start_keyring() { # kind
  local -a senv=("${SESSION_SENV[@]}")
  local i
  if command -v gnome-keyring-daemon >/dev/null; then
    # A throwaway login keyring in the run's HOME, created and unlocked up front, so the app's
    # keyring calls never wait on an unlock prompt (there is no one to answer it).
    printf 'k1l-throwaway-keyring' | "${CONFINE[@]}" env "${senv[@]}" gnome-keyring-daemon --foreground --unlock --components=secrets \
      >>"$W/logs/session.log" 2>&1 &
    local kr=$!
    SESSION_PIDS+=("$kr"); INFRA_PIDS+=("$kr")
    # Wait (bounded) until that daemon owns org.freedesktop.secrets, and check that the owner is
    # that daemon, before asking the collection anything.
    local owned="" owner=""
    for i in $(seq 1 100); do
      kill -0 "$kr" 2>/dev/null || break
      owned="$("${CONFINE[@]}" env "${senv[@]}" dbus-send --session --print-reply --dest=org.freedesktop.DBus \
        /org/freedesktop/DBus org.freedesktop.DBus.NameHasOwner string:org.freedesktop.secrets 2>/dev/null |
        awk '/boolean/ {print $2}')"
      [ "$owned" = true ] && break
      sleep 0.1
    done
    [ "$owned" = true ] || { say "     $1 session: gnome-keyring-daemon (pid $kr) did not own org.freedesktop.secrets within 10 s"; return 1; }
    owner="$("${CONFINE[@]}" env "${senv[@]}" dbus-send --session --print-reply --dest=org.freedesktop.DBus \
      /org/freedesktop/DBus org.freedesktop.DBus.GetConnectionUnixProcessID string:org.freedesktop.secrets 2>/dev/null |
      awk '/uint32/ {print $2}')"
    case " $kr $(descendants "$kr" | awk '{print $1}' | tr '\n' ' ') " in
      *" $owner "*) ;;
      *) say "     $1 session: org.freedesktop.secrets is owned by pid ${owner:-?}, not the keyring started here (pid $kr)"; return 1 ;;
    esac
    local locked=""
    for i in $(seq 1 50); do
      locked="$("${CONFINE[@]}" env "${senv[@]}" dbus-send --session --print-reply --dest=org.freedesktop.secrets \
        /org/freedesktop/secrets/aliases/default org.freedesktop.DBus.Properties.Get \
        string:org.freedesktop.Secret.Collection string:Locked 2>/dev/null | awk '/boolean/ {print $3}')"
      [ "$locked" = false ] && break
      sleep 0.1
    done
    [ "$locked" = false ] || { say "     $1 session: the private keyring's default collection is not unlocked"; return 1; }
    KEYRING_PID="$kr"
    say "     $1 session: private bus pid ${SESSION_PIDS[0]} (subreaper), keyring pid $kr (default collection unlocked)"
  else
    say "     $1 session: private bus pid ${SESSION_PIDS[0]}; no gnome-keyring-daemon (the app's keyring calls will fail)"
  fi
  return 0
}

# The packaged-acceptance flake (L0-WP21k): gnome-keyring-daemon aborts (SIGTRAP; "plain_negotiate:
# assertion 'session' failed" ... GLib-ERROR g_variant_new) when a client's bus connection goes away
# mid-OpenSession, e.g. the app SIGKILLed in [crash-1]. Bus activation of the secrets name is masked
# above, so it would stay down and the next launch could not read its keychain (the node is never
# spawned). That is the test session's fault, not the app's: before each launch, a keyring that died
# is reported (pid and its last error line) and started again on the same keyring file, which the
# throwaway password unlocks. Every restart is a summary line.
KEYRING_RESTARTS=0
KEYRING_RESTART_CAP=3
ensure_keyring() { # kind label
  [ -n "${KEYRING_PID:-}" ] || return 0
  kill -0 "$KEYRING_PID" 2>/dev/null && return 0
  if [ "$KEYRING_RESTARTS" -ge "$KEYRING_RESTART_CAP" ]; then
    say "     $1 session: the session keyring daemon died again before launch [$2]; already restarted $KEYRING_RESTARTS times this run (cap $KEYRING_RESTART_CAP), not again"
    return 1
  fi
  local why
  why="$(grep -aE "gnome-keyring-daemon:$KEYRING_PID\).*(ERROR|CRITICAL)" "$W/logs/session.log" 2>/dev/null | tail -n 1 | cut -c1-200)"
  say "     $1 session: the session keyring daemon (pid $KEYRING_PID) died before launch [$2]: ${why:-no error line in logs/session.log}; starting it again (the test session's fault, not the app's)"
  KEYRING_RESTARTS=$((KEYRING_RESTARTS + 1))
  # The known trigger is a client vanishing mid-OpenSession, i.e. after a crash leg's SIGKILL. A
  # restart before any other launch is reported loudly, so an app change that makes the keyring
  # abort on a normal quit shows up in the summary instead of hiding behind the restart.
  case "$2" in
    crash-*) ;;
    *) say "WARN $1 session: keyring restart before launch [$2], not after a crash leg (review this run)" ;;
  esac
  start_keyring "$1"
}

start_session_services() { # kind: private session bus + keyring for this HOME
  # The harness sends a window close and asserts process exit. The default
  # tray policy hides the window instead when a tray is available. Opt out in
  # this isolated profile only; owner QA separately checks the default.
  local tray_dir="$HOME_DIR/.local/share/ai.citrate.core/notify"
  mkdir -p "$tray_dir" && printf '%s\n' '{"keepRunning":false}' >"$tray_dir/tray.json" || return 1
  XRT="$W/xdg-run-$1"; mkdir -p "$XRT" && chmod 0700 "$XRT"
  # The bus runs as a child subreaper (PR_SET_CHILD_SUBREAPER survives the exec), so services
  # it activates for the app (portal, gvfs, at-spi, dconf) stay its descendants even when they
  # daemonize. They belong to the session, as on a desktop, and are reported separately.
  SESSION_SENV=(HOME="$HOME_DIR" XDG_CONFIG_HOME="$HOME_DIR/.config" XDG_DATA_HOME="$HOME_DIR/.local/share"
    XDG_CACHE_HOME="$HOME_DIR/.cache" XDG_STATE_HOME="$HOME_DIR/.local/state" XDG_RUNTIME_DIR="$XRT"
    DBUS_SESSION_BUS_ADDRESS="unix:path=$XRT/bus" DISPLAY="${K1L_PRIVATE_DISPLAY:-}" NO_AT_BRIDGE=1)
  local -a senv=("${SESSION_SENV[@]}")
  KEYRING_PID=""
  # The keyring must be the one started below, never a second gnome-keyring the bus activates on
  # demand: an activated daemon races the first one for org.freedesktop.secrets, reads its
  # half-written login.keyring ("invalid or unrecognized format") and serves a locked default
  # collection (PR #763, updater e2e on aarch64, 3 of 3 runs). So the bus reads the standard
  # session config with one private service dir listed first, which takes precedence over the
  # standard dirs: it masks gnome-keyring's bus names with a service that fails to start. Every
  # other service (portal, gvfs, at-spi, dconf) is still activated from the standard dirs.
  local masked="$XRT/dbus-masked-services" n
  mkdir -p "$masked" || return 1
  for n in org.freedesktop.secrets org.gnome.keyring org.freedesktop.impl.portal.Secret; do
    printf '[D-BUS Service]\nName=%s\nExec=/bin/false\n' "$n" >"$masked/$n.service" || return 1
  done
  cat >"$XRT/session-bus.conf" <<EOF || return 1
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <servicedir>$masked</servicedir>
  <include>/usr/share/dbus-1/session.conf</include>
</busconfig>
EOF
  "${CONFINE[@]}" env "${senv[@]}" python3 -I -c 'import ctypes, os, sys
if ctypes.CDLL(None, use_errno=True).prctl(36, 1, 0, 0, 0) != 0: sys.exit("prctl(PR_SET_CHILD_SUBREAPER) failed")
os.execvp(sys.argv[1], sys.argv[1:])' dbus-daemon --config-file="$XRT/session-bus.conf" --nofork --nopidfile \
    --address="unix:path=$XRT/bus" </dev/null >>"$W/logs/session.log" 2>&1 &
  local out=$!
  local i; for i in $(seq 1 50); do [ -S "$XRT/bus" ] && break; sleep 0.1; done
  [ -S "$XRT/bus" ] || return 1
  SESSION_PIDS=("$out"); INFRA_PIDS+=("$out")
  start_keyring "$1" || return 1
  return 0
}
stop_session_services() {
  local p c
  for p in "${SESSION_PIDS[@]}"; do
    for c in $(descendants "$p" | awk '{print $1}'); do SESSION_PIDS+=("$c"); done
  done
  for p in "${SESSION_PIDS[@]}"; do kill -TERM "$p" 2>/dev/null; done
  for p in "${SESSION_PIDS[@]}"; do wait_gone "$p" 5 || kill -KILL "$p" 2>/dev/null; done
  local keep=() q; for q in "${INFRA_PIDS[@]}"; do case " ${SESSION_PIDS[*]} " in *" $q "*) ;; *) keep+=("$q") ;; esac; done
  INFRA_PIDS=("${keep[@]}")
}

# --------------------------------------------------------------------------------------------
# update-e2e (RC52 G8): the app's own updater, end to end, on the packaged AppImage.
# N pins a throwaway key and polls http://127.0.0.1:<port>/latest.json, served here on loopback
# inside the namespace. Each case installs N afresh, launches it with CITRATE_UPDATER_E2E=1 (the
# test build then checks, downloads, verifies, installs and restarts by itself; src-tauri/src/
# updater_e2e.rs) and reads its `updater-e2e:` lines. The outcome is also checked without the log:
# the AppImage file on disk, and the binary the running process executes.
# --------------------------------------------------------------------------------------------
ue_ver() { sed -n "s/^$1=//p" "$W/pkgs/ue-versions"; }

ue_write_feed() { # version sig-file artifact-name
  "${CONFINE[@]}" python3 -I - "$1" "$(tr -d '\n' <"$2")" "http://127.0.0.1:$UE_PORT/$3" "$(uname -m)" \
    >"$W/feed/latest.json.new" <<'PY'
import json, sys
version, sig, url, arch = sys.argv[1:5]
entry = {"signature": sig, "url": url}
print(json.dumps({"version": version, "notes": "K1-L update-e2e (throwaway key, not a release)",
                  "pub_date": "2026-10-26T00:00:00Z",
                  "platforms": {f"linux-{arch}-appimage": entry, f"linux-{arch}": entry}}))
PY
  mv -f "$W/feed/latest.json.new" "$W/feed/latest.json"
}

# The .sig text with one bit of the Ed25519 signature flipped: same framing and key id.
ue_alter_sig() { # in out
  "${CONFINE[@]}" python3 -I - "$1" "$2" <<'PY'
import base64, sys
lines = base64.b64decode(open(sys.argv[1]).read().strip()).decode().split("\n")
raw = bytearray(base64.b64decode(lines[1])); raw[40] ^= 1
lines[1] = base64.b64encode(bytes(raw)).decode()
open(sys.argv[2], "w").write(base64.b64encode("\n".join(lines).encode()).decode())
PY
}

# Requests the loopback feed served since line <mark> of its log.
ue_feed_hits() { tail -n +"$(($1 + 1))" "$W/logs/feed-http.log"; }
ue_sha() { sha256sum <"$1" 2>/dev/null | cut -d' ' -f1; }
ue_lines() { grep -c "^updater-e2e: $1" "$2" 2>/dev/null; }

# Topmost ancestor of a pid below PID 1 (the AppImage runtime the app runs under).
ue_root_of() { local p="$1" pp; while pp="$(ppid_of "$p")" && [ "$pp" != 1 ] && [ "$pp" != 0 ]; do p="$pp"; done; echo "$p"; }

ue_case() { # name feed-version sig-file artifact expect (install | no-update | refused:<error text>)
  local name="$1" fver="$2" sig="$3" art="$4" expect="$5"
  local log="$W/logs/app-update-e2e-$name.log" i done_re mark
  mark="$(wc -l <"$W/logs/feed-http.log")"
  ue_write_feed "$fver" "$sig" "$art"
  mkdir -p "$W/apps"
  cp -f "$W/pkgs/ue-from.AppImage" "$W/apps/Citrate-Core.AppImage.new" && chmod +x "$W/apps/Citrate-Core.AppImage.new" &&
    mv -f "$W/apps/Citrate-Core.AppImage.new" "$W/apps/Citrate-Core.AppImage" ||
    { fail "update-e2e $name: could not place N"; return 1; }
  APP_EXE="$W/apps/Citrate-Core.AppImage"
  : >"$log"
  local -a envv=(HOME="$HOME_DIR" XDG_CONFIG_HOME="$HOME_DIR/.config" XDG_DATA_HOME="$HOME_DIR/.local/share"
    XDG_CACHE_HOME="$HOME_DIR/.cache" XDG_STATE_HOME="$HOME_DIR/.local/state"
    XDG_RUNTIME_DIR="$XRT" DBUS_SESSION_BUS_ADDRESS="unix:path=$XRT/bus" DISPLAY="$K1L_PRIVATE_DISPLAY"
    NO_AT_BRIDGE=1 TMPDIR=/tmp APPIMAGE_EXTRACT_AND_RUN=1 CITRATE_UPDATER_E2E=1)
  "${CONFINE[@]}" env "${envv[@]}" "$APP_EXE" </dev/null >>"$log" 2>&1 &
  APP_PID=$!
  if [ "$expect" = install ]; then done_re="^updater-e2e: (running version=$UE_TO |refused|check-error|not run)"
  else done_re="^updater-e2e: (no-update|refused|check-error|not run|installed)"; fi
  for i in $(seq 1 "$K1L_UE_TIMEOUT"); do
    grep -qE "$done_re" "$log" && break
    [ "$expect" != install ] && ! alive "$APP_PID" && break
    sleep 1
  done
  local outcome; outcome="$(grep -E '^updater-e2e: (no-update|refused|check-error|not run|installed)' "$log" | head -1)"
  local n_running; n_running="$(ue_lines running "$log")"
  local disk; disk="$(ue_sha "$APP_EXE")"
  if [ "$expect" = install ]; then
    local new_pid old_pid ok=1
    old_pid="$(sed -n "s/^updater-e2e: running version=$UE_FROM pid=\([0-9]*\).*/\1/p" "$log" | head -1)"
    new_pid="$(sed -n "s/^updater-e2e: running version=$UE_TO pid=\([0-9]*\).*/\1/p" "$log" | head -1)"
    # N+1 runs the same driver: on the same feed it must find itself up to date (no loop).
    for i in $(seq 1 60); do grep -q "^updater-e2e: no-update current=$UE_TO" "$log" && break; sleep 1; done
    if [ -z "$new_pid" ]; then
      fail "update-e2e $name: N did not restart into $UE_TO within ${K1L_UE_TIMEOUT}s (outcome: ${outcome:-none})"
      tail -n 20 "$log" | sed 's/^/    | /' | tee -a "$SUMMARY"
      stop_strays; return 1
    fi
    grep -q "^updater-e2e: available version=$UE_TO" "$log" && grep -q "^updater-e2e: installed version=$UE_TO" "$log" ||
      { ok=0; say "    no 'available'/'installed' line for $UE_TO"; }
    [ "$disk" = "$UE_TO_SHA" ] || { ok=0; say "    AppImage on disk ${disk:0:16} is not N+1 ${UE_TO_SHA:0:16}"; }
    [ -n "$old_pid" ] && [ "$old_pid" != "$new_pid" ] && ! alive "$old_pid" ||
      { ok=0; say "    N (pid ${old_pid:-?}) is still running or did not log its pid"; }
    local ran; ran="$(ue_sha "/proc/$new_pid/exe")"
    [ -n "$ran" ] && [ "$ran" = "$UE_TO_BIN_SHA" ] ||
      { ok=0; say "    pid $new_pid runs ${ran:0:16}, N+1's citrate-core is ${UE_TO_BIN_SHA:0:16}"; }
    grep -q "^updater-e2e: no-update current=$UE_TO" "$log" ||
      { ok=0; say "    N+1 did not find itself up to date on the same feed"; }
    ue_feed_hits "$mark" | grep -q "GET /to.AppImage " || { ok=0; say "    the artifact was never downloaded"; }
    if [ "$ok" -eq 1 ]; then
      pass "update-e2e $name: $UE_FROM found $UE_TO, verified, installed and restarted into it (pid $old_pid -> $new_pid; the running binary and the AppImage on disk are N+1's)"
    else
      fail "update-e2e $name: the update did not complete as expected"
    fi
    APP_PID="$(ue_root_of "$new_pid")"
    quit_app update-e2e "$name"
    return 0
  fi
  # A refusal: N reports it, keeps running, and nothing changes on disk.
  sleep "$K1L_UE_SETTLE"
  local ok=1 want_line
  case "$expect" in
    no-update) want_line="^updater-e2e: no-update current=$UE_FROM" ;;
    refused:*) want_line="^updater-e2e: refused version=[^ ]* error=${expect#refused:}\$" ;;
  esac
  grep -qE "$want_line" "$log" || { ok=0; say "    expected '${expect}', got: ${outcome:-no outcome line}"; }
  [ "$(ue_lines running "$log")" = 1 ] && [ "$n_running" = 1 ] || { ok=0; say "    the app started more than once (restart)"; }
  alive "$APP_PID" || { ok=0; say "    N is no longer running"; }
  [ "$(ue_sha "$APP_EXE")" = "$UE_FROM_SHA" ] || { ok=0; say "    the AppImage on disk changed"; }
  [ -z "$(grep -l "^updater-e2e: installed" "$log")" ] || { ok=0; say "    the app reported an install"; }
  if [ "$expect" = no-update ] && ue_feed_hits "$mark" | grep -q "GET /to"; then
    ok=0; say "    the artifact was downloaded for a feed that is not newer"
  fi
  if [ "$ok" -eq 1 ]; then
    pass "update-e2e $name: refused ($(echo "$outcome" | sed 's/^updater-e2e: //')); N kept running, AppImage unchanged, no restart"
  else
    fail "update-e2e $name: not refused cleanly"
    tail -n 20 "$log" | sed 's/^/    | /' | tee -a "$SUMMARY"
  fi
  quit_app update-e2e "$name"
}

UE_PORT="" UE_FROM="" UE_TO="" UE_FROM_SHA="" UE_TO_SHA="" UE_TO_BIN_SHA=""
run_update_e2e() {
  UE_FROM="$(ue_ver from)"; UE_TO="$(ue_ver to)"; UE_PORT="$(ue_ver port)"
  [ -n "$UE_FROM" ] && [ -n "$UE_TO" ] && [ -n "$UE_PORT" ] || { fail "update-e2e: bad versions file"; return 1; }
  HOME_DIR="$W/home-update-e2e"
  # A member's HOME has ~/.cache; the AppImage installer stages its backup there when /tmp is
  # another filesystem (as here, and on many desktops).
  mkdir -p "$HOME_DIR/.cache"
  UE_FROM_SHA="$(ue_sha "$W/pkgs/ue-from.AppImage")"; UE_TO_SHA="$(ue_sha "$W/pkgs/ue-to.AppImage")"
  ( mkdir -p "$W/ref-ue-to" && cp "$W/pkgs/ue-to.AppImage" "$W/ref-ue-to.AppImage" && chmod +x "$W/ref-ue-to.AppImage" &&
    "${CONFINE[@]}" env -C "$W/ref-ue-to" "$W/ref-ue-to.AppImage" --appimage-extract >>"$W/logs/ref-extract.log" 2>&1 ) &&
    rm -f -- "$W/ref-ue-to.AppImage"
  UE_TO_BIN_SHA="$(ue_sha "$W/ref-ue-to/squashfs-root/usr/bin/citrate-core")"
  [ -n "$UE_TO_BIN_SHA" ] || { fail "update-e2e: could not extract N+1 for reference (logs/ref-extract.log)"; return 1; }
  say "     update-e2e: N $UE_FROM ${UE_FROM_SHA:0:16}, N+1 $UE_TO ${UE_TO_SHA:0:16} (citrate-core ${UE_TO_BIN_SHA:0:16}), feed 127.0.0.1:$UE_PORT"
  # The feed directory: N+1, an altered copy of it, and the three signatures.
  mkdir -p "$W/feed"
  cp "$W/pkgs/ue-to.AppImage" "$W/feed/to.AppImage" && cp "$W/pkgs/ue-to.AppImage" "$W/feed/to-altered.AppImage" &&
    "${CONFINE[@]}" python3 -I -c 'import sys; f=open(sys.argv[1],"r+b"); f.seek(-1,2); b=f.read(1); f.seek(-1,2); f.write(bytes([b[0]^1]))' \
      "$W/feed/to-altered.AppImage" || { fail "update-e2e: could not stage the feed"; return 1; }
  # pkgs/ is read-only inside the namespace; derived inputs live next to the feed.
  mkdir -p "$W/ue-sigs" && ue_alter_sig "$W/pkgs/ue-to.AppImage.sig" "$W/ue-sigs/to.AppImage.altered.sig" ||
    { fail "update-e2e: could not make the altered signature"; return 1; }
  start_session_services update-e2e || { fail "update-e2e session: could not start the private bus/keyring"; return 1; }
  # The loopback feed server is part of the test session, like the bus: not counted as a stray.
  "${CONFINE[@]}" python3 -I -m http.server "$UE_PORT" --bind 127.0.0.1 --directory "$W/feed" \
    </dev/null >>"$W/logs/feed-http.log" 2>&1 &
  local srv=$! i
  INFRA_PIDS+=("$srv"); SESSION_PIDS+=("$srv")
  for i in $(seq 1 50); do ss -Hltn | grep -q "127.0.0.1:$UE_PORT " && break; sleep 0.1; done
  ss -Hltn | grep -q "127.0.0.1:$UE_PORT " || { fail "update-e2e: the loopback feed did not come up"; return 1; }
  infra_tree; BASE_SOCKETS="$(listening "${INFRA_TREE[@]}")"
  local sig="$W/pkgs/ue-to.AppImage.sig"
  # Refusals first, each from a fresh N: a not-newer feed (same and older version), an altered
  # signature, another key's signature, an altered artifact. Then the real update.
  local c
  for c in "same-version|$UE_FROM|$sig|to.AppImage|no-update" \
           "older-version|0.0.1|$sig|to.AppImage|no-update" \
           "altered-signature|$UE_TO|$W/ue-sigs/to.AppImage.altered.sig|to.AppImage|refused:The signature verification failed" \
           "other-key|$UE_TO|$W/pkgs/ue-to.AppImage.other.sig|to.AppImage|refused:The signature was created with a different key than the one provided" \
           "altered-artifact|$UE_TO|$sig|to-altered.AppImage|refused:The signature verification failed" \
           "signed-update|$UE_TO|$sig|to.AppImage|install"; do
    IFS='|' read -r n v s a e <<<"$c"
    ue_case "$n" "$v" "$s" "$a" "$e" || true
  done
  stop_session_services
}

inner_main() {
  pidns_assert_init || { echo "::error::--inner must be PID 1 and its own group leader in a fresh PID namespace" >&2; exit 2; }
  # Handles on two directories the seal will hide, taken now, for the probes' negative controls.
  exec {PRESEAL_TMP_FD}</tmp {PRESEAL_ROOT_FD}<"$K1L_HOST_ROOT" ||
    { echo "::error::cannot open the negative-control handles" >&2; exit 2; }
  seal || { echo "::error::could not seal the namespace; not launching anything" >&2; exit 2; }
  HERE="$W/harness/scripts/ci/linux-native-acceptance"
  mkdir -p "$W/logs"
  SUMMARY="$W/logs/summary.txt"
  {
    echo "linux-native-acceptance summary (SCL-S14.6)"
    echo "harness:  $K1L_HARNESS_REV"
    echo "arch:     $(uname -m)  kernel: $(uname -r)"
    echo "kinds:    ${K1L_KINDS:-none}   quit: $K1L_QUIT   required: $K1L_REQUIRED"
    local r; for r in to.deb from.deb; do
      [ -f "$W/pkgs/$r" ] && echo "package:  $r $(dpkg-deb -f "$W/pkgs/$r" Version) $(sha256sum <"$W/pkgs/$r" | cut -c1-16)"
    done
    for r in to.AppImage from.AppImage ue-from.AppImage ue-to.AppImage; do
      [ -f "$W/pkgs/$r" ] && echo "package:  $r $(sha256sum <"$W/pkgs/$r" | cut -c1-16)"
    done
  } >"$SUMMARY"
  local ok=1
  probe "pid namespace: PID 1, own session and group, no other process" p_pid1 || ok=0
  probe "host home hidden ($K1L_HOST_HOME)" p_home_hidden || ok=0
  probe "host /run/user and system bus hidden" p_run_hidden || ok=0
  probe "no inherited DISPLAY / WAYLAND / DBUS / XDG_RUNTIME_DIR" p_env_clean || ok=0
  probe "cgroup filesystem hidden" p_cgroup_hidden || ok=0
  probe "GPU device nodes hidden" p_gpu_hidden || ok=0
  probe "network: loopback only" p_net_lo_only || ok=0
  probe "host abstract sockets unreachable (with positive control)" p_abstract_sockets || ok=0
  probe "handle scan sees a directory the seal mounted over (negative control)" p_hidden_handle_control || ok=0
  probe "checkout scan sees ., src and a symlink through a pre-seal handle (negative control)" p_checkout_reach_control || ok=0
  drop_preseal_handles
  probe "working directory inside the run dir; no process holds a hidden directory" p_cwd_sealed || ok=0
  probe "caller's checkout, cwd and HOME unreachable by relative path or symlink" p_checkout_unreachable || ok=0
  probe "writable-path scan sees a writable path (negative control)" p_writable_scan_control || ok=0
  probe "every mount inherited from the host is read-only" p_inherited_readonly || ok=0
  probe "no caller-writable host path is writable here" p_host_paths_readonly || ok=0
  probe "staged packages and the harness copy are read-only" p_staged_readonly || ok=0
  probe "a process started like the app cannot undo the seal (remount, mount_setattr, umount, setns)" p_unseal_refused || ok=0
  probe "the seal is unchanged after that attempt" p_seal_intact || ok=0
  probe "stray-process scan sees a leaked sleep (negative control)" p_stray_scan_control || ok=0
  probe "listening-socket scan sees a new listener (negative control)" p_socket_scan_control || ok=0
  if [ "$ok" -ne 1 ]; then
    say "isolation incomplete: the app was NOT launched"
    echo "RESULT: FAIL (isolation)" >>"$SUMMARY"; exit 2
  fi

  export K1L_PRIVATE_DISPLAY=":77"
  "${CONFINE[@]}" Xvfb "$K1L_PRIVATE_DISPLAY" -screen 0 1280x800x24 -nolisten tcp -extension GLX >"$W/logs/xvfb.log" 2>&1 &
  INFRA_PIDS+=("$!")
  local i; for i in $(seq 1 50); do [ -S /tmp/.X11-unix/X77 ] || ss -Hlx | grep -q X11-unix/X77 && break; sleep 0.1; done
  if ! "${CONFINE[@]}" env DISPLAY="$K1L_PRIVATE_DISPLAY" python3 -I -c 'import ctypes,ctypes.util,os,sys; x=ctypes.CDLL(ctypes.util.find_library("X11") or "libX11.so.6"); x.XOpenDisplay.restype=ctypes.c_void_p; sys.exit(0 if x.XOpenDisplay(os.environ["DISPLAY"].encode()) else 1)'; then
    say "private Xvfb display did not come up"; echo "RESULT: FAIL (display)" >>"$SUMMARY"; exit 2
  fi
  say "private display $K1L_PRIVATE_DISPLAY up (Xvfb pid ${INFRA_PIDS[-1]}, namespace-local)"

  local kind
  for kind in $K1L_KINDS; do
    say "== $kind"
    case "$kind" in
      update-e2e) run_update_e2e || true ;;
      acp-*) run_acp "${kind#acp-}" || true ;;
      *) run_kind "$kind" || true ;;
    esac
  done

  # Final check before PID 1 exits (the kernel would kill any leftover and hide it).
  infra_tree
  local p; for p in "${INFRA_TREE[@]}"; do kill -TERM "$p" 2>/dev/null; done
  for p in "${INFRA_TREE[@]}"; do wait_gone "$p" 5 || kill -KILL "$p" 2>/dev/null; done
  for i in $(seq 1 20); do scan_strays; [ "${#STRAYS[@]}" -eq 0 ] && break; sleep 0.2; done
  ps -e -o pid,ppid,stat,args >"$W/logs/ps-at-exit.txt" 2>&1
  if [ "${#STRAYS[@]}" -ne 0 ]; then
    printf '    left: %s\n' "${STRAYS[@]}" | tee -a "$SUMMARY"
    fail "final: ${#STRAYS[@]} process(es) left in the namespace at the end"
  else
    say "final: no process left in the namespace"
  fi
  [ "$KEYRING_RESTARTS" -eq 0 ] || say "session keyring restarts this run: $KEYRING_RESTARTS (cap $KEYRING_RESTART_CAP; each one is a line above)"
  [ "$FAILED" -eq 0 ] && echo "RESULT: PASS" >>"$SUMMARY" || echo "RESULT: FAIL" >>"$SUMMARY"
  exit "$FAILED"
}

if [ "${1:-}" = --inner ]; then inner_main; fi
outer_main "$@"
