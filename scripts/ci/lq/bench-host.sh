#!/usr/bin/env bash
# created: 2026-11-28 | branch: feat/v60-lq-wp08-bench-ratchet
# author: Larry Klosowski + Claude Opus 5.5 (LQ-WP08)
# status: active
#
# Rule 6 operator script (LQ-WP08). Runs from an operator checkout of citrate-core; drives the
# benchmark host over SSH. Owner decision 2026-11-30 06:45Z: the host is citrate-core-linux-build
# (build host 1; 2026-11-28 it was citrate-core-linux-build-2), and every run happens on it in its own
# network namespace (unshare --net, loopback only; bench-host-run.sh). There is no CI workflow for this: the
# planset adds none, and CI holds no SSH key to a fleet host. CI checks the committed record instead
# (scripts/ci/lq/bench-ratchet.py check, run by scripts/ci/lq/bench-ratchet.test.mjs).
#
# usage: scripts/ci/lq/bench-host.sh --chain <citrate-chain checkout> --base <rev> [--head <rev>]
#          [--host citrate-core-linux-build] [--rounds 3] [--signers "64 256"] [--wait-idle <min>]
#   Writes the runs to release/evidence/chain/<rev under test, 12>/ via bench-ratchet.py record
#   (bench.json, bench.md); the raw run files stay in .bench-runs/<id>/ (git-ignored; kept
#   or deleted by the operator, their sha256 is in bench.json). Exit 0 pass, 1 a run or threshold failed, 2 usage or a host refusal.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$(cd "$here/../../.." && pwd)
HOST=citrate-core-linux-build WAIT=0 ROUNDS=3 SIGNERS="64 256" CHAIN="" BASE="" HEAD=""
usage() { sed -n '12,16p' "$0" >&2; exit 2; }
while [ $# -gt 0 ]; do
  case $1 in
    --chain) CHAIN=$2; shift 2 ;; --base) BASE=$2; shift 2 ;; --head) HEAD=$2; shift 2 ;;
    --host) HOST=$2; shift 2 ;; --rounds) ROUNDS=$2; shift 2 ;; --signers) SIGNERS=$2; shift 2 ;;
    --wait-idle) WAIT=$2; shift 2 ;;
    *) usage ;;
  esac
done
[ -n "$CHAIN" ] && [ -n "$BASE" ] || usage
[[ $ROUNDS =~ ^[1-9][0-9]*$ ]] && [ "$ROUNDS" -ge 3 ] || { echo "bench-host: --rounds must be >= 3 (the ratchet's minimum)" >&2; exit 2; }
[[ $SIGNERS =~ ^[1-9][0-9]*(\ [1-9][0-9]*)*$ ]] && [[ $WAIT =~ ^[0-9]+$ ]] || usage
# A host name or ssh alias only: never an option (-o...), a user, a port, a path or shell text, since
# it reaches ssh and scp as an argument.
[[ $HOST =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,252}$ ]] || { echo "bench-host: --host must be a host name or ssh alias (letters, digits, '.', '_', '-')" >&2; exit 2; }
# The host and method check accepts, asked of bench-ratchet.py (their one source) before any ssh, so
# a run that would be refused at the end is refused at the start.
python3 -I "$here/bench-ratchet.py" preflight --host "$HOST" --signers "$SIGNERS" --rounds "$ROUNDS" || exit 2
[ -s "$here/bench-requirements.txt" ] || { echo "bench-host: scripts/ci/lq/bench-requirements.txt is missing" >&2; exit 2; }
[ ! -e "$HOME/citrate-swarm/PAUSE" ] || { echo "bench-host: PAUSE is set; not starting" >&2; exit 2; }
res() { git -C "$CHAIN" rev-parse --verify --quiet "$1^{commit}" || { echo "bench-host: $CHAIN has no rev $1" >&2; exit 2; }; }
BASE=$(res "$BASE"); [ -z "$HEAD" ] || HEAD=$(res "$HEAD")
UNDER=${HEAD:-$BASE}; ID=lq-bench-${BASE:0:12}${HEAD:+-${HEAD:0:12}}-$(date -u +%Y%m%dT%H%M%SZ)
W=/root/swarm/$ID; LOCAL=$repo/.bench-runs/$ID
# The funding helper's packages: hash-pinned wheels only (bench-requirements.txt), into a venv made
# fresh for this run, so nothing an earlier install left is reused.
VENV=$W/venv
ssh_() { ssh -o BatchMode=yes "$HOST" "$@"; }

# The host must have room and be idle at the start (a shared host can get busy mid-run; each run's
# start load is recorded in progress.txt and carried into the record).
ssh_ 'test ! -e /root/DISK_LOW' || { echo "bench-host: $HOST has /root/DISK_LOW" >&2; exit 2; }
# Room for two node builds and the runs (swarm rule): at least 25 GB free on /root and 3 GB available
# memory, checked before anything is copied.
room=$(ssh_ "df -BG --output=avail /root | tail -1 | tr -dc 0-9; echo ' '\$(awk '/^MemAvailable:/{print int(\$2/1048576)}' /proc/meminfo)") \
  || { echo "bench-host: cannot read df/free on $HOST" >&2; exit 2; }
read -r disk_g mem_g <<<"$room"
[ "${disk_g:-0}" -ge 25 ] && [ "${mem_g:-0}" -ge 3 ] \
  || { echo "bench-host: $HOST has ${disk_g:-?} GB free on /root and ${mem_g:-?} GB memory available; needs 25 GB and 3 GB" >&2; exit 2; }
# --wait-idle <minutes>: poll every minute until the host is idle, up to that long.
# Builds, nodes (another run's citrate-base/head included) and another run's harness all count.
busy() { ssh_ "a=\$(pgrep -c -x 'cargo|rustc|citrate|citrate-bench|citrate-base|citrate-head'); b=\$(pgrep -c -f '[b]ench-host-run.sh'); echo \$(( \${a:-0} + \${b:-0} ))"; }
busy=$(busy); waited=0
while [ "$busy" != 0 ] && [ "$waited" -lt "$WAIT" ]; do sleep 60; waited=$((waited + 1)); busy=$(busy); done
[ "$busy" = 0 ] || { echo "bench-host: $HOST is busy ($busy cargo/rustc/citrate processes); Rule 6 needs it idle" >&2; exit 2; }

echo "bench-host: $ID on $HOST (base ${BASE:0:12}${HEAD:+, head ${HEAD:0:12}}; $ROUNDS rounds; signers $SIGNERS)"
ssh_ "mkdir -p $W"
scp -q "$here/bench-requirements.txt" "$HOST:$W/"
ssh_ "python3 -m venv $VENV && $VENV/bin/pip install -q --require-hashes --only-binary=:all: --no-deps -r $W/bench-requirements.txt"
git -C "$CHAIN" archive --format=tar "$BASE" | ssh_ "mkdir -p $W/src-base && tar -x -C $W/src-base"
[ -z "$HEAD" ] || git -C "$CHAIN" archive --format=tar "$HEAD" | ssh_ "mkdir -p $W/src-head && tar -x -C $W/src-head"
scp -q "$here/bench-host-run.sh" "$here/bench-host-lib.sh" "$here/bench-fund.py" "$HOST:$W/"
# An operator abort (Ctrl-C, TERM) stops the host run, whose EXIT trap stops the node and shreds the
# signer keys; this side shreds any key file left as well.
abort() {
  trap - INT TERM
  echo "bench-host: aborted; stopping the host run and shredding its key files" >&2
  ssh_ "test -s $W/run.pid && kill -TERM -- -\$(cat $W/run.pid) 2>/dev/null; sleep 8; for f in $W/keys-*; do test -e \$f && shred -u \$f; done; true" || true
  exit 130
}
trap abort INT TERM
# setsid: the run is its own process group, so the abort above stops the node and the bench with it.
ssh_ "setsid nohup bash $W/bench-host-run.sh $W $ROUNDS '$SIGNERS' $VENV/bin/python > $W/run.log 2>&1 < /dev/null & echo \$! > $W/run.pid"
echo "bench-host: started; polling $HOST:$W (builds then runs; about 1 h for 2 arms x 3 rounds x 2 signer counts)"
# Until a verdict, or until the run is gone (it then has no DONE, which counts as a failure).
while ! ssh_ "test -e $W/DONE || test -e $W/FAILED || ! kill -0 \$(cat $W/run.pid) 2>/dev/null"; do sleep 60; ssh_ "tail -1 $W/progress.txt 2>/dev/null" || true; done

mkdir -p "$LOCAL"
scp -q "$HOST:$W/runs/*" "$HOST:$W/sha256.txt" "$HOST:$W/toolchain.txt" "$HOST:$W/progress.txt" "$LOCAL/" 2>/dev/null || true
scp -q "$HOST:$W/host_spec.txt" "$HOST:$W/DONE" "$LOCAL/" 2>/dev/null || true
if ssh_ "test -e $W/FAILED || test ! -e $W/DONE"; then
  ssh_ "cat $W/FAILED 2>/dev/null || echo 'FAILED: the run is gone without a verdict'; tail -20 $W/run.log"
  ssh_ "for f in $W/keys-*; do test -e \$f && shred -u \$f; done; rm -rf $W/target $W/src-base $W/src-head $W/devnet-* $W/venv"
  echo "bench-host: the host run failed; partial results in $LOCAL; logs left in $HOST:$W" >&2
  exit 1
fi
trap - INT TERM
ssh_ "rm -rf $W"

sha() { awk -v f="citrate-$1" '$2==f{print $1}' "$LOCAL/sha256.txt"; }
python3 - "$LOCAL" "$BASE" "$HEAD" "$HOST" "$ROUNDS" "$SIGNERS" "$(sha base)" "$(sha head)" "$(sha bench)" <<'PY'
import json, sys
d, base, head, host, rounds, signers, sb, sh, sbench = sys.argv[1:10]
order = f"{rounds} rounds; each round runs {signers.replace(' ', ' then ')} signers" + ("; arm order base, head on even rounds and head, base on odd" if head else "")
meta = {"created": open(f"{d}/DONE").read().strip()[:10],
        "host": host, "host_spec": open(f"{d}/host_spec.txt").read().strip(), "toolchain": open(f"{d}/toolchain.txt").read().strip(),
        "base": {"rev": base, "sha256": sb}, "head": {"rev": head, "sha256": sh} if head else None,
        "method": {"target_tps": 300, "duration_secs": 60, "per_signer_max_inflight": 16, "cooldown_secs": 300, "nofile": 65536,
                   "order": order, "bench_rev": base, "bench_sha256": sbench, "build_path": "/root/swarm/lq-bench-build"}}
json.dump(meta, open(f"{d}/meta.json", "w"), indent=2)
PY
python3 -I "$here/bench-ratchet.py" record --runs "$LOCAL" --out "$repo/release/evidence/chain/${UNDER:0:12}"
