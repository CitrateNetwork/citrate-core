#!/usr/bin/env bash
# created: 2026-11-28 | branch: feat/v60-lq-wp08c-bench-operator-hardening
# author: Larry Klosowski + Claude Opus 5.5 (LQ-WP08c)
# status: active
#
# Shared by the Rule 6 operator scripts (sourced by bench-host-run.sh on the benchmark host; tested
# by scripts/ci/lq/bench-host.test.mjs with stand-ins for ss and /proc). The host is shared, so a run
# trusts the node on its fixed RPC port only when that port's one listener is the pid this run
# started, executing the binary this run built. LQ_PROC overrides /proc for the tests.

# The pids listening on TCP port $1 (any local address), one per line.
port_pids() {
  ss -Htlnp 2>/dev/null | awk -v p="$1" '{ n = split($4, a, ":"); if (a[n] == p) print }' \
    | grep -o 'pid=[0-9]*' | cut -d= -f2 | sort -u
}

# Fails when anything listens on port $1 (a node left behind, or someone else's).
assert_port_free() {
  local pids; pids=$(port_pids "$1" | tr '\n' ' ')
  [ -z "${pids// /}" ] && return 0
  echo "bench: port $1 is already in use (pid ${pids% }); refusing to start a node there" >&2
  return 1
}

# Fails unless the only listener on port $1 is pid $2 and pid $2 runs the executable $3.
assert_port_ours() {
  local port=$1 pid=$2 exe=$3 pids got
  pids=$(port_pids "$port" | tr '\n' ' '); pids=${pids% }
  if [ "$pids" != "$pid" ]; then
    echo "bench: the listener on port $port (pid ${pids:-none}) is not this run's node (pid $pid)" >&2
    return 1
  fi
  got=$(readlink "${LQ_PROC:-/proc}/$pid/exe" 2>/dev/null || true)
  if [ "$got" != "$exe" ]; then
    echo "bench: pid $pid on port $port runs ${got:-an unreadable executable}, not $exe" >&2
    return 1
  fi
}

# Fails unless binary $1 still has the sha256 recorded for it in $W/sha256.txt at build time (the
# host is shared; nothing may swap a binary between the build and a run).
verify_binary() {
  local name want got
  name=$(basename "$1")
  want=$(awk -v f="$name" '$2 == f { print $1 }' "$W/sha256.txt" 2>/dev/null)
  got=$( (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1" 2>/dev/null) | cut -d' ' -f1)
  if [ -z "$want" ] || [ "$got" != "$want" ]; then
    echo "bench: $name changed since it was built (sha256 ${got:-unreadable}, recorded ${want:-none})" >&2
    return 1
  fi
}

# Fails unless the bytes pid $1 is running (/proc/<pid>/exe) have the sha256 recorded for binary $2
# in $W/sha256.txt: the check is on what runs, not on a path.
verify_running() {
  local want got
  want=$(awk -v f="$2" '$2 == f { print $1 }' "$W/sha256.txt" 2>/dev/null)
  got=$( (sha256sum "${LQ_PROC:-/proc}/$1/exe" 2>/dev/null || shasum -a 256 "${LQ_PROC:-/proc}/$1/exe" 2>/dev/null) | cut -d' ' -f1)
  if [ -z "$want" ] || [ "$got" != "$want" ]; then
    echo "bench: pid $1 runs bytes that are not $2 (sha256 ${got:-unreadable}, recorded ${want:-none})" >&2
    return 1
  fi
}

# Removes every throwaway signer key file (keys-*) in workdir $1, overwriting it first.
shred_keys() {
  local f
  for f in "$1"/keys-*; do
    [ -e "$f" ] || continue
    shred -u "$f" 2>/dev/null || rm -f "$f"
  done
}
