#!/usr/bin/env bash
# created: 2026-10-22 | branch: ci/k1l-linux-native-acceptance | author: Larry Klosowski + Claude Opus 5.5 (DGX lane)
# status: active (K1-L). SELF-TEST FIXTURE ONLY: never shipped, never part of the app.
#
# A stand-in "app" for `linux-native-acceptance.sh --self-test`. The self-test packages it as
# usr/bin/citrate-core in a throwaway .deb, next to sidecars that are copies of /bin/sleep named
# like the real ones, and runs the acceptance scenarios against it inside the namespace. Its job
# is to prove that the harness tells a good supervisor from a bad one, so its behaviour is chosen
# by usr/lib/citrate-core-fake/mode inside the package:
#   good          sweep this install's orphaned sidecars at start, restart a sidecar that dies,
#                 stop every sidecar on SIGTERM
#   leak-on-quit  like good, but leaves mem-mcp running on SIGTERM
#   no-restart    like good, but does not restart a sidecar that dies
#   no-sweep      like good, but does not stop an earlier run's orphaned sidecars at start
#   dup-no-restart  starts a second citrate sidecar and restarts none: killing one citrate
#                 leaves the other running, which must not count as a restart
#   node-never    like good, but never starts the citrate sidecar (#772: "never spawned")
#   node-exits    like good, but its citrate sidecar runs alone for 3 s, exits, and is not
#                 restarted (ipfs and mem-mcp start after it is gone);
#                 it writes a line to the app's sidecar log first (#772: "exited early"), as the
#                 real supervisor logs to <XDG_DATA_HOME>/ai.citrate.core/logs/sidecars/citrate.log
#   lock-held     (LQ-WP14) never starts citrate; a child holds the node's db/LOCK open: the
#                 harness must name the holder
#   keyring-dies  like good, but (as the real app) starts citrate only while the session's Secret
#                 Service (org.freedesktop.secrets) has an owner, and when its first run quits kills
#                 that owner, as gnome-keyring-daemon aborts when a client's bus connection goes away
#                 mid-OpenSession (runs 46357296071, 46371572349, 46377638628). The harness must
#                 restart the session keyring before the next launch and say so in the summary.
#   keyring-dies-startup  as keyring-dies, but on its first run the session keyring goes down
#                 during this app's start-up, before it reads the keychain (review R2b of #1480,
#                 job 141794181875): the harness must notice while it waits, stop the app, start the
#                 keyring again and launch once more.
set -u
BIN="$(cd "$(dirname "$0")" && pwd)"
MODE="$(cat "$BIN/../lib/citrate-core-fake/mode" 2>/dev/null || echo good)"
# The good fixture also checks the same isolated setting that lets the
# real app close instead of hiding when the harness asks it to exit.
if [ "$MODE" = good ]; then
  tray_prefs="${XDG_DATA_HOME:-$HOME/.local/share}/ai.citrate.core/notify/tray.json"
  if ! read -r prefs <"$tray_prefs" || [ "$prefs" != '{"keepRunning":false}' ]; then
    echo "fake-app: missing quit preference in isolated test profile" >&2
    exit 1
  fi
fi
SIDECARS=(citrate ipfs mem-mcp)
declare -A PIDS=()

exe_of() { readlink "/proc/$1/exe" 2>/dev/null; }

sweep() {
  local d pid exe ppid stat s
  for d in /proc/[0-9]*; do
    pid="${d#/proc/}"
    [ "$pid" = "$$" ] && continue
    exe="$(exe_of "$pid")" || continue
    for s in "${SIDECARS[@]}"; do
      [ "$exe" = "$BIN/$s" ] || continue
      { IFS= read -r stat <"$d/stat"; } 2>/dev/null || continue
      stat="${stat##*) }"; ppid="$(echo "$stat" | cut -d' ' -f2)"
      [ "$ppid" = "$$" ] && continue
      kill -TERM "$pid" 2>/dev/null
    done
  done
}

secrets_owner() { # the pid owning org.freedesktop.secrets on the session bus, or nothing
  dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus \
    org.freedesktop.DBus.GetConnectionUnixProcessID string:org.freedesktop.secrets 2>/dev/null | awk '/uint32/ {print $2}'
}

spawn() {
  [ "$MODE" = node-never ] && [ "$1" = citrate ] && return 0
  # keyring-dies: the node's key is read from the keychain, so no Secret Service, no node.
  case "$MODE" in keyring-dies*) [ "$1" = citrate ] && [ -z "$(secrets_owner)" ] && return 0 ;; esac
  if [ "$MODE" = node-exits ] && [ "$1" = citrate ]; then
    local d="${XDG_DATA_HOME:-$HOME/.local/share}/ai.citrate.core/logs/sidecars"
    mkdir -p "$d" && echo "fake-app: citrate exited with status 3 (self-test node-exits)" >>"$d/citrate.log"
    "$BIN/$1" 3 </dev/null >/dev/null 2>&1 & PIDS[$1]=$!
    return 0
  fi
  "$BIN/$1" 100000 </dev/null >/dev/null 2>&1 & PIDS[$1]=$!
}

stop_all() {
  local s kr
  # keyring-dies: once per HOME, the session keyring goes down as this client goes away (the CI
  # abort), synchronously, so it is down before the harness's next launch.
  if [ "$MODE" = keyring-dies ] && [ ! -e "$HOME/.fake-keyring-killed" ]; then
    kr="$(secrets_owner)"
    [ -n "$kr" ] && : >"$HOME/.fake-keyring-killed" && kill -KILL "$kr" 2>/dev/null
  fi
  for s in "${SIDECARS[@]}"; do
    [ "$MODE" = leak-on-quit ] && [ "$s" = mem-mcp ] && continue
    kill -TERM "${PIDS[$s]}" 2>/dev/null
  done
  for s in "${SIDECARS[@]}"; do
    [ "$MODE" = leak-on-quit ] && [ "$s" = mem-mcp ] && continue
    wait "${PIDS[$s]}" 2>/dev/null
  done
  exit 0
}

[ "$MODE" = no-sweep ] || sweep
trap stop_all TERM INT
if [ "$MODE" = lock-held ]; then
  D="${XDG_DATA_HOME:-$HOME/.local/share}/citrate-core-fake"
  mkdir -p "$D/logs/sidecars" "$D/db"
  echo "citrate: IO error: lock $D/db/LOCK: Resource temporarily unavailable" >>"$D/logs/sidecars/citrate.log"
  ( exec 9>>"$D/db/LOCK"; exec sleep 100000 ) </dev/null >/dev/null 2>&1 &
  PIDS[lock]=$!
  SIDECARS=(ipfs mem-mcp lock)
  spawn ipfs; spawn mem-mcp
elif [ "$MODE" = node-exits ]; then
  # citrate first, alone for its 3 s, and the others only after it has exited: the harness's 1 s
  # ticks then see citrate while the required set is incomplete, and never see all three together.
  spawn citrate; sleep 4; spawn ipfs; spawn mem-mcp
elif [ "$MODE" = keyring-dies-startup ] && [ ! -e "$HOME/.fake-keyring-killed" ]; then
  # First run only: the keyring goes down during start-up, before the keychain is read, so this
  # run never starts citrate (as the real app); the harness's retry finds the marker and passes.
  kr="$(secrets_owner)"
  [ -n "$kr" ] && : >"$HOME/.fake-keyring-killed" && kill -KILL "$kr" 2>/dev/null
  sleep 1
  for s in "${SIDECARS[@]}"; do spawn "$s"; done
else
  for s in "${SIDECARS[@]}"; do spawn "$s"; done
fi
if [ "$MODE" = dup-no-restart ]; then
  "$BIN/citrate" 100000 </dev/null >/dev/null 2>&1 &
  EXTRA=$!
  trap 'kill -TERM "$EXTRA" 2>/dev/null; wait "$EXTRA" 2>/dev/null; stop_all' TERM INT
fi
while :; do
  wait -n 2>/dev/null
  for s in "${SIDECARS[@]}"; do
    if ! kill -0 "${PIDS[$s]}" 2>/dev/null; then
      case "$MODE" in no-restart|dup-no-restart) ;; node-never|node-exits) [ "$s" = citrate ] || spawn "$s" ;; *) spawn "$s" ;; esac
    fi
  done
  sleep 0.2
done
