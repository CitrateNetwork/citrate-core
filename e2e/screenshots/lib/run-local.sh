#!/usr/bin/env bash
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
#
# run-local.sh: on a Linux build host, run the real Citrate Core app on a private Xvfb display and
# capture the docs screens with capture.py. Called by ../shoot.sh (which ships the checkout to the
# host); it can also be run directly on a Linux host that has the tools listed in ../README.md.
#
#   run-local.sh --deb PKG.deb [--app-exe EXE] --work DIR --out DIR
#                [--profile DIR] [--sign-in --save-profile DIR] [--phase fresh|signed-in|all]
#
# --deb        the released package whose sidecars (node, agents, model server) the app runs with
# --app-exe    a branch build of the app executable put in place of the package's (optional)
# --work       a new, empty folder for this run; the app's HOME is inside it. Removed by the caller.
# --profile    a saved signed-in profile (a HOME made by --sign-in --save-profile) copied into the
#              run; without it the run starts from a fresh profile and only the first-run screens
#              can be captured
# --sign-in    owner-only: start the app on a fresh profile, print the sign-in address, ask the
#              person at the terminal to paste the browser's final address (the loopback callback)
#              after signing in with the QA account in their own browser, deliver it to the app from
#              inside the run's network, then save the profile to --save-profile (mode 0700) and stop.
#              The saved profile holds a session for the QA account; keep it on the host, never copy
#              it into a repository.
#
# The app never runs in the caller's session: everything below starts as PID 1's children in a new
# PID namespace (unshare --pid --fork --kill-child), with its own Xvfb display, session bus and
# keyring, and a HOME inside --work. When the run ends the kernel ends every process left in it.
# The network is the run's own (slirp4netns, below), --sign-in included: the app's node syncs from the
# live network, read-only (a fresh profile holds no validator key and produces no blocks).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ "${SHOTS_INNER:-}" != 1 ]; then
  DEB="" APP_EXE="" WORK="" OUT="" PROFILE="" SIGN_IN=0 SAVE_PROFILE="" PHASE="all"
fi
while [ $# -gt 0 ]; do
  case "$1" in
    --deb) DEB="$2"; shift 2 ;;
    --app-exe) APP_EXE="$2"; shift 2 ;;
    --work) WORK="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --profile) PROFILE="$2"; shift 2 ;;
    --sign-in) SIGN_IN=1; shift ;;
    --save-profile) SAVE_PROFILE="$2"; shift 2 ;;
    --phase) PHASE="$2"; shift 2 ;;
    --inner) shift; break ;;
    *) echo "run-local.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done

if [ "${SHOTS_INNER:-}" != 1 ]; then
  [ -n "$DEB" ] && [ -f "$DEB" ] || { echo "--deb PKG.deb is required" >&2; exit 2; }
  [ -n "$WORK" ] && [ -n "$OUT" ] || { echo "--work and --out are required" >&2; exit 2; }
  [ "$SIGN_IN" = 0 ] || [ -n "$SAVE_PROFILE" ] || { echo "--sign-in needs --save-profile DIR" >&2; exit 2; }
  # A profile folder is only ever /root/citrate-shots-profile*, made by --sign-in (its marker file);
  # refused here, before anything starts, as sign-in.py refuses it again before it writes.
  if [ -n "$SAVE_PROFILE" ]; then python3 -I "$HERE/profile_path.py" check-save "$SAVE_PROFILE" || exit 2; fi
  if [ -n "$PROFILE" ]; then python3 -I "$HERE/profile_path.py" check-use "$PROFILE" || exit 2; fi
  for t in unshare Xvfb dbus-daemon WebKitWebDriver python3 dpkg-deb; do
    command -v "$t" >/dev/null || { echo "missing tool: $t (see e2e/screenshots/README.md)" >&2; exit 2; }
  done
  # --sign-in needs the run's own network: on the host network the app's node finds 127.0.0.1:8545
  # taken by a host node (2026-12-22: the devnet-qa node on citrate-core-linux-build) and never starts.
  if [ "$SIGN_IN" = 1 ]; then
    command -v slirp4netns >/dev/null || { echo "missing tool: slirp4netns (--sign-in runs in its own network)" >&2; exit 2; }
  fi
  mkdir -p "$WORK" "$OUT"
  WORK="$(cd "$WORK" && pwd)" OUT="$(cd "$OUT" && pwd)"
  [ -z "$(ls -A "$WORK")" ] || { echo "--work $WORK is not empty" >&2; exit 2; }
  echo "unpack $(basename "$DEB")"
  dpkg-deb -x "$DEB" "$WORK/pkg"
  if [ -n "$APP_EXE" ]; then
    install -m 0755 "$APP_EXE" "$WORK/pkg/usr/bin/citrate-core"
    echo "app executable: branch build $(sha256sum <"$APP_EXE" | cut -c1-16)"
  fi
  mkdir -p "$WORK/home" "$WORK/logs"
  chmod 0700 "$WORK/home"
  if [ -n "$PROFILE" ]; then
    [ -d "$PROFILE/home" ] || { echo "--profile $PROFILE has no home/ (make one with --sign-in --save-profile)" >&2; exit 2; }
    cp -a "$PROFILE/home/." "$WORK/home/"
    [ -f "$PROFILE/keyring-pass" ] && install -m 0600 "$PROFILE/keyring-pass" "$WORK/keyring-pass"
    echo "profile: copied a saved signed-in profile"
  fi
  export SHOTS_INNER=1 DEB APP_EXE WORK OUT PROFILE SIGN_IN SAVE_PROFILE PHASE HERE
  # Own network namespace: the app's node binds its own 127.0.0.1:8545 (a build host often runs
  # another node there) and reaches the live network through slirp4netns (user-mode NAT; no host
  # network setting is changed). Without slirp4netns the app runs on the host network.
  # --sign-in runs here too: its loopback callback is pasted by the person at the terminal and
  # delivered by sign-in.py from inside this namespace, so no ssh tunnel reaches the app's port.
  if command -v slirp4netns >/dev/null; then
    export SHOTS_NET=slirp
    # A job started with & in a script reads /dev/null unless told otherwise: give it this stdin, so
    # sign-in.py can ask for the pasted address on the terminal (shoot.sh passes ssh -t).
    unshare --pid --fork --kill-child --mount-proc --net -- "$0" --inner <&0 &
    upid=$!
    inner=""
    for _ in $(seq 1 50); do inner="$(pgrep -P "$upid" | head -n1 || true)"; [ -n "$inner" ] && break; sleep 0.1; done
    [ -n "$inner" ] || { echo "the run's namespace did not start" >&2; kill "$upid" 2>/dev/null; exit 2; }
    slirp4netns --configure --mtu=65520 --disable-host-loopback "$inner" tap0 >"$WORK/logs/slirp.log" 2>&1 &
    spid=$!
    rc=0
    wait "$upid" || rc=$?
    kill "$spid" 2>/dev/null || true
    exit "$rc"
  fi
  export SHOTS_NET=host
  exec unshare --pid --fork --kill-child --mount-proc -- "$0" --inner
fi

# ---- inside the PID namespace -------------------------------------------------------------------
# Refuse to go on unless the run folder is the one prepared above: every path below (HOME, the
# runtime dir, the opener shim) is made inside it, and an empty value would point them at the host.
case "${WORK:-}" in /?*/?*) ;; *) echo "run-local.sh: WORK is not an absolute run folder ('${WORK:-}')" >&2; exit 2 ;; esac
[ -d "$WORK/pkg/usr/bin" ] && [ -d "$WORK/home" ] || { echo "run-local.sh: $WORK is not a prepared run folder" >&2; exit 2; }
[ -n "${OUT:-}" ] && [ -d "$OUT" ] || { echo "run-local.sh: OUT is not set" >&2; exit 2; }
# A private /tmp: the display's lock and socket, and anything the app writes there, stay in the run.
mount -t tmpfs -o mode=1777,size=2g tmpfs /tmp
cd "$WORK"
if [ "$SHOTS_NET" = slirp ]; then
  ip link set lo up
  for _ in $(seq 1 100); do ip -4 addr show tap0 2>/dev/null | grep -q inet && break; sleep 0.1; done
  ip -4 addr show tap0 | grep -q inet || { echo "slirp4netns did not configure tap0 (logs/slirp.log)" >&2; exit 2; }
  # The host's resolver may be 127.0.0.53, which is not reachable from here: use slirp's DNS.
  printf 'nameserver 10.0.2.3\n' >"$WORK/resolv.conf"
  mount --bind "$WORK/resolv.conf" /etc/resolv.conf
  echo "network: own namespace via slirp4netns"
fi
export HOME="$WORK/home"
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share" XDG_CACHE_HOME="$HOME/.cache" XDG_STATE_HOME="$HOME/.local/state"
export XDG_RUNTIME_DIR="$WORK/run"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR"
chmod 0700 "$XDG_RUNTIME_DIR"
export NO_AT_BRIDGE=1 LANG=C.UTF-8 TZ=UTC

# A display number nobody else uses: the lock file and socket in this run's private /tmp, and the
# abstract socket, which is shared with the host when the run is on the host network.
DISP=""
for n in $(seq 90 140); do
  [ -e "/tmp/.X11-unix/X$n" ] || [ -e "/tmp/.X$n-lock" ] || grep -q "@/tmp/.X11-unix/X$n\$" /proc/net/unix || { DISP=":$n"; break; }
done
[ -n "$DISP" ] || { echo "no free X display between :90 and :140" >&2; exit 2; }
Xvfb "$DISP" -screen 0 1920x1200x24 -nolisten tcp >"$WORK/logs/xvfb.log" 2>&1 &
export DISPLAY="$DISP"
for _ in $(seq 1 50); do [ -e "/tmp/.X11-unix/X${DISP#:}" ] && break; sleep 0.2; done
[ -e "/tmp/.X11-unix/X${DISP#:}" ] || { echo "Xvfb did not come up on $DISP (logs/xvfb.log)" >&2; exit 2; }
echo "display $DISP up"

DBUS_SESSION_BUS_ADDRESS="$(dbus-daemon --session --fork --print-address=1 --nopidfile)"
export DBUS_SESSION_BUS_ADDRESS
# A throwaway keyring for the app's secrets. Its password is random per run (or the saved profile's,
# kept next to it on the host, 0600); it is never in the repository.
if [ ! -f "$WORK/keyring-pass" ]; then
  (umask 077; head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' >"$WORK/keyring-pass")
fi
if command -v gnome-keyring-daemon >/dev/null; then
  gnome-keyring-daemon --unlock --components=secrets <"$WORK/keyring-pass" >"$WORK/logs/keyring.env" 2>"$WORK/logs/keyring.log" || true
  echo "keyring: gnome-keyring-daemon started (throwaway, this HOME only)"
else
  echo "keyring: gnome-keyring-daemon missing; the app's keyring calls will fail"
fi

APP="$WORK/pkg/usr/bin/citrate-core"
# The opener shim: the app opens the sign-in address through xdg-open. Here it is only written to
# a file (no browser runs on the build host); --sign-in prints it for the owner.
mkdir -p "$WORK/bin"
cat >"$WORK/bin/xdg-open" <<EOF
#!/bin/sh
printf '%s\n' "\$1" >>"$WORK/opened-urls"
EOF
chmod +x "$WORK/bin/xdg-open"
export PATH="$WORK/bin:$PATH"
export TAURI_WEBVIEW_AUTOMATION=true

PORT=$((4500 + RANDOM % 400))
WebKitWebDriver --host=127.0.0.1 --port="$PORT" >"$WORK/logs/webdriver.log" 2>&1 &
echo "webdriver on 127.0.0.1:$PORT"

if [ "$SIGN_IN" = 1 ]; then
  exec python3 -I -u "$HERE/sign-in.py" --driver "http://127.0.0.1:$PORT" --app "$APP" --opened "$WORK/opened-urls" \
    --home "$HOME" --save "$SAVE_PROFILE" --keyring-pass-file "$WORK/keyring-pass" --out "$OUT"
fi

rc=0
python3 -I -u "$HERE/capture.py" --driver "http://127.0.0.1:$PORT" --app "$APP" \
  --screens "$HERE/../screens.json" --out "$OUT" --phase "$PHASE" || rc=$?
# Copy the app's own log lines that say why a screen may have been empty (no secrets: the node and
# app logs are not copied, only their sizes are listed).
ls -la "$WORK/logs" >"$OUT/run-logs.txt" 2>&1 || true
exit "$rc"
