#!/usr/bin/env bash
# created: 2026-11-28 | branch: feat/v60-lq-wp08-bench-ratchet
# author: Larry Klosowski + Claude Opus 5.5 (LQ-WP08)
# status: active
#
# Runs ON the benchmark host (scripts/ci/lq/bench-host.sh copies it there and starts it). Builds the
# node per arm and citrate-bench from the base tree, then runs the Rule 6 method (the 2026-11-22 run,
# citrate-chain benchmarks/2026-11-22-fd-limit-bounded-rocksdb.md): one `citrate devnet` node per
# run, loopback only, fresh data dir, signed transfers at 300 tx/s for 60 s, interleaved rounds.
#
# usage: bench-host-run.sh <workdir> <rounds> "<signer counts>" <python with eth-account>
#   <workdir>/src-base (and src-head) hold `git archive` trees; writes <workdir>/runs/ and DONE or FAILED.
# Throwaway signer keys live in a 0600 file under the workdir for one run and are shredded after it,
# and on every exit (a failure, an INT or a TERM from bench-host.sh's abort) by the EXIT trap. The node
# on the fixed RPC port is trusted only while it is this run's pid running this run's binary.
# Owner decision 2026-11-30 06:45Z: the runs (node, funder, bench client) happen in their own network
# namespace (unshare --net, loopback only), which exists only for the run; the builds run before it,
# outside it, since cargo needs the network. Never the app binary, never the Mac.
set -uo pipefail
W=$1; ROUNDS=$2; SIGNERS=$3; PY=$4
PORT=18745 TPS=300 DUR=60 COOL=300 INFLIGHT=16 NOFILE=65536
RUNS=$W/runs; mkdir -p "$RUNS"
B=/root/swarm/lq-bench-build
# shellcheck source=bench-host-lib.sh
source "$(dirname "$0")/bench-host-lib.sh"
NODE_PID="" HAVE_LOCK=""
stop_node() {
  [ -n "$NODE_PID" ] || return 0
  kill -INT "$NODE_PID" 2>/dev/null; sleep 5; kill -0 "$NODE_PID" 2>/dev/null && kill "$NODE_PID"; wait "$NODE_PID" 2>/dev/null
  NODE_PID=""
}
on_exit() {
  stop_node
  shred_keys "$W"
  # The fixed build dir is this run's only while it holds the lock (never another run's).
  [ -z "$HAVE_LOCK" ] || rm -rf "$B"
  # A run that ends without a verdict (a signal, an error) still leaves one, so the operator's
  # poll ends.
  [ -e "$W/DONE" ] || [ -e "$W/FAILED" ] || echo "FAILED: the run exited before it finished (signal or error)" > "$W/FAILED"
}
trap on_exit EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
fail() { echo "FAILED: $*" | tee "$W/FAILED" >&2; exit 1; }
# One Rule 6 run at a time on the host, for the whole run (builds included). Stage 2 (inside the
# network namespace, below) starts with fd 9 closed (the exec drops stage 1's hold) and flock
# retakes it at once; if another run took it in between, stage 2 fails closed here.
exec 9>/root/swarm/lq-bench.lock
flock -n 9 || fail "another Rule 6 run holds /root/swarm/lq-bench.lock"
HAVE_LOCK=1
# shellcheck disable=SC1090
source ~/.cargo/env
# One fixed build path for every arm, the harness and every run (the lock above makes it this run's
# alone), so the paths compiled into a binary are the same each time: one citrate-chain rev builds to
# one sha256 on this host, whichever arm or run built it (bench-ratchet.py check requires that across
# records with method.build_path; B is set at the top). GIT_CEILING_DIRECTORIES: the node's build.rs
# runs git, which must never find a repository above the archived tree.
export CARGO_TARGET_DIR=$B/target CARGO_INCREMENTAL=0 GIT_CEILING_DIRECTORIES=$B
fresh() { rm -rf "$B"; mkdir -p "$B"; cp -a "$W/src-$1" "$B/src"; }
ARMS=(base); [ -d "$W/src-head" ] && ARMS=(base head)

# Stage 1 (host network): the builds.
if [ -z "${LQ_BENCH_NETNS:-}" ]; then
for arm in "${ARMS[@]}"; do
  # 9>&- on every child: none inherits the lock, so an orphan (after a SIGKILL of this script) never
  # holds it.
  fresh "$arm"
  (cd "$B/src" && cargo build --release --locked -p citrate-node --bin citrate) 9>&- > "$W/build-$arm.log" 2>&1 \
    || fail "node build ($arm), see $W/build-$arm.log"
  cp "$CARGO_TARGET_DIR/release/citrate" "$W/citrate-$arm"
done
fresh base
(cd "$B/src/tools/citrate-bench" && cargo build --release --locked) 9>&- > "$W/build-bench.log" 2>&1 \
  || fail "citrate-bench build, see $W/build-bench.log"
cp "$CARGO_TARGET_DIR/release/citrate-bench" "$W/citrate-bench"
rm -rf "$B"
(cd "$W" && sha256sum citrate-* > "$W/sha256.txt")
(cd "$W/src-base" && rustc --version) > "$W/toolchain.txt"
# Stage 2 (owner decision 2026-11-30 06:45Z): every run happens in a fresh network namespace with only
# loopback up, so the devnet node can reach and be reached by nothing outside it. Stage 2 is also
# PID 1 of its own pid namespace (--pid --fork), and --kill-child SIGKILLs it when unshare dies, so a
# SIGKILL of the stage process (OOM killer, kill -9, a lost session) takes the node with it: when a
# namespace's PID 1 ends, the kernel kills every process in it (TOK-CONS2 / R1 on #1389; host 1 smoke
# 2026-11-30: the stand-in node survived under --net alone and died under these flags). SIGKILL, not
# TERM: a namespace's PID 1 drops a signal it has no handler for. unshare --fork ignores INT, QUIT
# and TERM and its child would keep them ignored (bash cannot trap a signal ignored at start), so
# env --default-signal resets them for stage 2 (R1 B1). --mount gives stage 2 a private mount
# namespace for its /proc mounts below. exec keeps the pid (run.pid, the operator's abort, which
# signals the whole process group). fd 9 is closed for unshare, so only stage 2 holds the lock.
command -v unshare >/dev/null && command -v ip >/dev/null || fail "unshare and ip (iproute2) are required for the isolated runs"
exec env LQ_BENCH_NETNS=1 unshare --net --pid --fork --kill-child --mount -- env --default-signal=INT,QUIT,TERM bash "$0" "$@" 9>&-
fi
# Stage 2: inside the namespace. First the two /proc mounts, in stage 2's private mount namespace (both
# end with it, nothing is left on the host): the host's /proc bound to $HOSTPROC, so the per-run
# 'others' count sees the host's cargo and rustc (R1 B2: a namespace's /proc shows none, and the
# record would claim a quiet host); then the namespace's own proc on /proc, so $! and /proc/<pid>
# agree for verify_running and assert_port_ours.
HOSTPROC=$W/hostproc
mkdir -p "$HOSTPROC" && mount --make-rprivate / && mount --bind /proc "$HOSTPROC" \
  || fail "cannot bind the host /proc in the run's mount namespace"
mount -t proc proc /proc || fail "cannot mount the run's own /proc"
host_others() { # cargo and rustc processes on the host, read from the host's /proc
  local n=0 f c
  for f in "$HOSTPROC"/[0-9]*/comm; do read -r c 2>/dev/null <"$f" || continue; case "$c" in cargo|rustc) n=$((n + 1)) ;; esac; done
  echo "$n"
}
# Bring up loopback, and refuse to run if any other interface is up.
ip link set lo up || fail "cannot bring up loopback in the run's network namespace"
others=$(ip -o link show up | awk -F': ' '$2 != "lo" {print $2}')
[ -z "$others" ] || fail "the run's network namespace has interfaces other than loopback up: $others"
echo "netns $(readlink /proc/self/ns/net) (unshare --net, loopback only)" >> "$W/progress.txt"

one_run() { # arm signers round
  local arm=$1 s=$2 r=$3 tag="$1-$2-r$3"
  local data; data=$(mktemp -d "$W/devnet-$tag.XXXX")
  local keys=$W/keys-$tag.txt
  ulimit -n $NOFILE || { echo "bench: cannot raise the open-file limit to $NOFILE" >&2; return 1; }
  # The binaries are the ones built for this run (sha256.txt), unchanged since.
  verify_binary "$W/citrate-$arm" && verify_binary "$W/citrate-bench" || return 1
  # Nothing may already listen on the run's ports: a node left behind or another job's would answer
  # in place of this run's node.
  assert_port_free $PORT && assert_port_free $((PORT + 12000)) || return 1
  # What else is on the host at the start of this run (recorded, never hidden).
  echo "$tag start load $(cut -d' ' -f1-3 /proc/loadavg) others $(host_others)" >> "$W/progress.txt"
  "$W/citrate-$arm" --data-dir "$data" --rpc-addr 127.0.0.1:$PORT --p2p-addr 127.0.0.1:$((PORT + 12000)) \
    --coinbase 0x00000000000000000000000000000000000000c0 devnet 9>&- > "$W/node-$tag.log" 2>&1 &
  NODE_PID=$!
  local up=0
  for _ in $(seq 1 120); do
    curl -s -m 2 -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"eth_blockNumber","params":[]}' \
      "http://127.0.0.1:$PORT" | grep -q result && { up=1; break; }
    sleep 1
  done
  [ $up -eq 1 ] || { echo "bench: node did not answer on 127.0.0.1:$PORT within 120 s ($tag)" >&2; stop_node; rm -rf "$data"; return 1; }
  # The answering node is this run's: its pid owns the port and runs this arm's binary.
  assert_port_ours $PORT $NODE_PID "$W/citrate-$arm" && verify_running $NODE_PID citrate-$arm || { stop_node; rm -rf "$data"; return 1; }
  local rc=0
  "$PY" "$W/bench-fund.py" "http://127.0.0.1:$PORT" "$s" "$keys" 9>&- > "$W/fund-$tag.log" 2>&1 || rc=$?
  # The harness bytes are re-checked right before it starts.
  [ $rc -ne 0 ] || verify_binary "$W/citrate-bench" || rc=1
  if [ $rc -eq 0 ]; then
    "$W/citrate-bench" bench --rpc-url "http://127.0.0.1:$PORT" --private-keys-file "$keys" --expected-chain-id 1337 \
      --target-tps $TPS --duration-secs $DUR --cooldown-secs $COOL --per-signer-max-inflight $INFLIGHT \
      9>&- > "$RUNS/bench-$tag.txt" 2>&1 || rc=$?
    # Still the same node at the end, so no other process answered part of the run.
    [ $rc -ne 0 ] || assert_port_ours $PORT $NODE_PID "$W/citrate-$arm" || rc=1
  fi
  shred_keys "$W"
  stop_node
  rm -rf "$data"
  echo "$tag exit $rc" >> "$W/progress.txt"
  return $rc
}

# Interleaved: each round runs every signer count on both arms, and the arm order alternates by
# round, so slow drift on the host does not land on one arm.
for r in $(seq 0 $((ROUNDS - 1))); do
  for s in $SIGNERS; do
    order=("${ARMS[@]}"); [ $((r % 2)) -eq 1 ] && [ ${#ARMS[@]} -eq 2 ] && order=(head base)
    for arm in "${order[@]}"; do one_run "$arm" "$s" "$r" || fail "run $arm-$s-r$r (see $W/progress.txt, fund/node logs)"; done
  done
done
echo "$(nproc) vCPU, $(free -g | awk '/^Mem:/{print $2}') GB, $(. /etc/os-release && echo "$PRETTY_NAME"), kernel $(uname -r), runs in unshare --net (loopback only)" > "$W/host_spec.txt"
date -u +%Y-%m-%dT%H:%M:%SZ > "$W/DONE"
