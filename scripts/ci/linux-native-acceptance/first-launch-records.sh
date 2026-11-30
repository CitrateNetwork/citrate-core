#!/usr/bin/env bash
# created: 2026-11-30 | branch: feat/v60-l0-wp21c-acceptance-first-launch-records | author: Larry Klosowski (Claude Opus 5.5, RUNTIME-PROOF lane)
# status: active
#
# first-launch-records.sh — after the branch-build acceptance run (LQ-WP15), check what the packaged
# app WROTE, not only that it launched. Reads the run dir the harness kept (K1L_KEEP=1) and the log
# dir it wrote; runs nothing from the package. Per package kind (deb, appimage) with a HOME:
#
#   node-db      the bundled node wrote its chain database under the app's data dir
#                (<data>/ai.citrate.core/node/**: a RocksDB CURRENT file next to a MANIFEST-*)
#   gate-persist the D-4 gate store attached its keyring-sealed persistence at start-up (L2-WP12:
#                deploy_gate_persist::attach_at_startup logs a `[deploy-gate]` line only when it
#                could not, so no such failure line may appear in the app's logs)
#
# It also writes first-launch-tree-<kind>.txt to the log dir: every path under that HOME with its
# size (names and sizes only, never contents), the evidence for the runtime-proof inventory.
#
# Usage: first-launch-records.sh RUN_DIR LOG_DIR   (exit 0 all PASS, 1 any FAIL, 2 bad input)
# Self-test: first-launch-records.sh --self-test   (builds fake trees; any OS with bash)
set -uo pipefail

APP_ID="ai.citrate.core"
GATE_FAIL='^\[deploy-gate\] .*(kept in memory only|none were restored|no gate records were restored)'

check_kind() { # run logdir kind -> prints PASS/FAIL lines, returns 1 on any FAIL
  local run="$1" logs="$2" kind="$3" home data bad=0 cur
  home="$run/home-$kind"
  data="$home/.local/share/$APP_ID"
  (cd "$home" && find . -mindepth 1 \( -type f -printf '%s %p\n' -o -type d -printf 'dir %p\n' \)) 2>/dev/null |
    sort -k2 >"$logs/first-launch-tree-$kind.txt"
  cur="$(find "$data/node" -name CURRENT -type f 2>/dev/null | head -n 1)"
  if [ -n "$cur" ] && compgen -G "$(dirname "$cur")/MANIFEST-*" >/dev/null; then
    echo "PASS $kind node-db: the node wrote its chain database (${cur#"$home"/})"
  else
    echo "FAIL $kind node-db: no RocksDB (CURRENT + MANIFEST-*) under ${data#"$run"/}/node"
    bad=1
  fi
  local hits
  hits="$(cat "$logs"/app-"$kind"-*.log 2>/dev/null | grep -E "$GATE_FAIL" | sort -u)"
  if ! compgen -G "$logs/app-$kind-*.log" >/dev/null; then
    echo "FAIL $kind gate-persist: no app log for $kind in $logs"; bad=1
  elif [ -n "$hits" ]; then
    echo "FAIL $kind gate-persist: the gate store did not attach its sealed persistence:"
    printf '    | %s\n' "$hits"; bad=1
  else
    echo "PASS $kind gate-persist: no gate persistence failure in the app logs"
  fi
  return "$bad"
}

main() {
  local run="$1" logs="$2" kind n=0 rc=0
  [ -d "$run" ] && [ -d "$logs" ] || { echo "usage: $0 RUN_DIR LOG_DIR" >&2; return 2; }
  for kind in deb appimage; do
    [ -d "$run/home-$kind" ] || continue
    n=$((n + 1))
    check_kind "$run" "$logs" "$kind" || rc=1
  done
  [ "$n" -gt 0 ] || { echo "FAIL no home-<kind> dir under $run (was the run dir kept? K1L_KEEP=1)"; return 1; }
  return "$rc"
}

self_test() {
  local t fails=0 out rc
  t="$(mktemp -d "${TMPDIR:-/tmp}/k1l-records-st.XXXXXX")" || return 2
  mk() { # dir: a run with a node db and a clean log
    mkdir -p "$1/run/home-deb/.local/share/$APP_ID/node/chain" "$1/logs"
    : >"$1/run/home-deb/.local/share/$APP_ID/node/chain/CURRENT"
    : >"$1/run/home-deb/.local/share/$APP_ID/node/chain/MANIFEST-000005"
    echo "[node] started" >"$1/logs/app-deb-fresh.log"
  }
  expect() { # name want-rc want-grep dir
    out="$(main "$4/run" "$4/logs")"; rc=$?
    if [ "$rc" -eq "$2" ] && grep -qE "$3" <<<"$out"; then echo "self-test $1: ok"
    else echo "self-test $1: WRONG (rc=$rc)"; printf '    %s\n' "$out"; fails=$((fails + 1)); fi
  }
  mk "$t/good"; expect good 0 '^PASS deb node-db' "$t/good"
  mk "$t/nodb"; rm -f "$t/nodb/run/home-deb/.local/share/$APP_ID/node/chain/CURRENT"
  expect no-node-db 1 '^FAIL deb node-db' "$t/nodb"
  mk "$t/gate"; echo "[deploy-gate] keyring unavailable; gate records are kept in memory only" >>"$t/gate/logs/app-deb-fresh.log"
  expect gate-memory-only 1 '^FAIL deb gate-persist' "$t/gate"
  mk "$t/nolog"; rm -f "$t/nolog/logs/app-deb-fresh.log"
  expect no-app-log 1 '^FAIL deb gate-persist: no app log' "$t/nolog"
  mk "$t/nohome"; rm -rf "$t/nohome/run/home-deb"
  expect not-kept 1 'K1L_KEEP=1' "$t/nohome"
  rm -rf -- "${t:?}"
  [ "$fails" -eq 0 ] && { echo "SELF-TEST: PASS"; return 0; }
  echo "SELF-TEST: FAIL ($fails)"; return 1
}

case "${1:-}" in
  --self-test) self_test; exit $? ;;
  *) main "${1:-}" "${2:-}"; exit $? ;;
esac
