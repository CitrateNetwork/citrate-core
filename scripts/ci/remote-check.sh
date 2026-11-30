#!/usr/bin/env bash
# created: 2026-11-30 | branch: feat/v60-l0-wp15c-remote-check
# author: Larry Klosowski (L0 lane, L0-WP15; Claude Opus 5.5)
# status: active
#
# L0-WP15 part 2: check Rust for the PUSHED head of this branch on a Linux build host, never on
# the Mac (owner rule). The host clones CitrateNetwork/citrate-core from GitHub into a fresh
# directory named after the commit and the run, runs `cargo fmt --check`, `cargo clippy -D
# warnings` and the lib tests at that exact commit, prints the summary and the test count, and
# removes the directory (and its target dir) whatever happens. Runs queue on a lock file.
# GitHub CI stays the authority; this is advice before a push is reviewed.
#
#   scripts/ci/remote-check.sh [--host <ssh host>] [--branch <name>] [--print]
#
#   --host    ssh host (default $REMOTE_CHECK_HOST, else citrate-core-linux-build)
#   --branch  the branch whose pushed head is checked (default: the current branch)
#   --print   plan only: print the ssh argv, the run directory and the remote script; send nothing
#
# Safety: refuses a dirty tree and a head that is not the branch's head on origin (the host would
# test something else). Only the commit id, the branch name and the run directory reach the host,
# as positional arguments of a fixed script read from stdin; the host and branch must be plain
# names. No environment is forwarded (no SendEnv, no agent forwarding), BatchMode is on and the
# host key must already be known (StrictHostKeyChecking=yes). The host stops if /root/DISK_LOW
# exists, /root has under 25 GB free or under 3 GB of memory is available (swarm build-host rules).
# Exit: 0 all green, 1 a check failed on the host, 2 refused or usage.
set -euo pipefail

HOST="${REMOTE_CHECK_HOST:-citrate-core-linux-build}"
BRANCH=""
PRINT=0
die() { echo "remote-check: $*" >&2; exit 2; }
while [ $# -gt 0 ]; do
  case "$1" in
    --host) [ $# -ge 2 ] || die "--host needs a value"; HOST="$2"; shift 2 ;;
    --branch) [ $# -ge 2 ] || die "--branch needs a value"; BRANCH="$2"; shift 2 ;;
    --print) PRINT=1; shift ;;
    -h|--help) sed -n '7,16p' "$0"; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

[[ "$HOST" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "host '$HOST' is not a plain host name"
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || die "not inside a git checkout"
[ -n "$BRANCH" ] || BRANCH="$(git symbolic-ref --quiet --short HEAD)" || die "detached HEAD: pass --branch"
[[ "$BRANCH" =~ ^[A-Za-z0-9][A-Za-z0-9._/-]*$ ]] && [[ "$BRANCH" != *..* ]] || die "branch '$BRANCH' is not a plain branch name"
[ -z "$(git status --porcelain --untracked-files=no)" ] || die "uncommitted changes: commit and push first (the host checks the pushed commit)"

SHA="$(git rev-parse HEAD)"
REMOTE_SHA="$(git ls-remote origin "refs/heads/$BRANCH" | awk '{print $1}')"
[ "$REMOTE_SHA" = "$SHA" ] || die "HEAD $SHA is not pushed as origin/$BRANCH (origin has ${REMOTE_SHA:-nothing}): push it first, through the pre-push gate"

RUN="$(date -u +%s)-$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')"
DIR="/root/swarm/remote-check/${SHA:0:12}-$RUN"
SSH=(ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=20 -o ForwardAgent=no -o ClearAllForwardings=yes "$HOST" bash -s -- "$SHA" "$BRANCH" "$DIR")

# The remote script: fixed text, arguments only as $1..$3.
read -r -d '' REMOTE <<'REMOTE_EOF' || true
set -uo pipefail
SHA="$1"; BRANCH="$2"; DIR="$3"
[ -e /root/DISK_LOW ] && { echo "remote-check: /root/DISK_LOW exists on this host; use another host"; exit 2; }
free_gb="$(df -BG --output=avail /root | tail -1 | tr -dc 0-9)"
[ "${free_gb:-0}" -ge 25 ] || { echo "remote-check: only ${free_gb} GB free under /root (need 25)"; exit 2; }
avail_gb="$(free -g | awk '/^Mem:/{print $7}')"
[ "${avail_gb:-0}" -ge 3 ] || { echo "remote-check: only ${avail_gb} GB of memory available (need 3; rustc gets OOM-killed): use the other host"; exit 2; }
mkdir -p /root/swarm/remote-check
exec 9>/root/swarm/remote-check/.lock
flock 9
trap 'rm -rf -- "$DIR"' EXIT
git clone --quiet --filter=blob:none https://github.com/CitrateNetwork/citrate-core.git "$DIR" || exit 2
cd "$DIR" && git checkout --quiet --detach "$SHA" || exit 2
export CARGO_TARGET_DIR="$DIR/target" CARGO_INCREMENTAL=0
rc=0; summary=()
step() { local name="$1"; shift; if "$@" >"$DIR/$name.log" 2>&1; then summary+=("PASS $name"); else summary+=("FAIL $name"); rc=1; tail -40 "$DIR/$name.log"; fi; }
step fmt cargo +1.96.0 fmt --all -- --check
step clippy cargo +1.96.0 clippy --locked --all-targets -- -D warnings
step test bash -c 'cd src-tauri && cargo +1.96.0 test --locked --lib'
echo "remote-check $BRANCH @ ${SHA:0:12} on $(hostname):"
printf '  %s\n' "${summary[@]}"
grep -h '^test result:' "$DIR/test.log" 2>/dev/null | sed 's/^/  /'
exit "$rc"
REMOTE_EOF

if [ "$PRINT" -eq 1 ]; then
  echo "commit: $SHA"
  echo "branch: $BRANCH"
  echo "dir: $DIR"
  echo "ssh argv: ${SSH[*]}"
  echo "remote script:"
  printf '%s\n' "$REMOTE"
  exit 0
fi
printf '%s\n' "$REMOTE" | env -i PATH="$PATH" HOME="$HOME" SSH_AUTH_SOCK="${SSH_AUTH_SOCK:-}" "${SSH[@]}"
