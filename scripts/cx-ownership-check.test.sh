#!/usr/bin/env bash
# created: 2026-11-27 | branch: feat/v60-l0-wp01b-seam-exemption
# author: Larry Klosowski (L0 lane, L0-WP01b, L0-WP01o; Claude Opus 5.5)
# status: active
#
# End-to-end tests for lane-guard's decision (`cx-ownership-check.sh --guard`), run by the
# `lane-guard selftest` job. Each case builds a commit in a scratch git repo and runs the guard the
# way lane-guard.yml does: the checker and map from a separate policy dir (the real map of this
# checkout), the judged commit by sha, labels and the characterization result through env.
#
# Two groups:
#   characterization: what the guard did before the seam exemption, for every branch shape; these
#     must never change.
#   seam: the L0 seam exemption (swarm lead decision 2026-11-27, 09_SWARM_EXECUTION 1-2). A
#     feat/v60-l0-wp(01..10)[a-z]-<slug> branch labelled `seam`, with the characterization job
#     green, may change another lane's file only when .agentile/v60-seams.allow lists that exact
#     path for its WP.
#   no lane (L0-WP01o, gap found 2026-11-29): a branch that is not feat/v60-* is "no lane" and owns
#     no file. It may change only the '*' process files (the fallback row gives every path no other
#     row claims to L0), unless
#     the PR carries `seam`, the characterization job is green, and .agentile/v60-seams.allow lists
#     the exact path for `pr-<number>`. A dependabot or renovate branch opened by that bot may also
#     change lockfiles (Cargo.lock, package-lock.json).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

POLICY="$WORK/policy"
mkdir -p "$POLICY/scripts" "$POLICY/.agentile"
cp "$HERE/scripts/cx-ownership-check.sh" "$POLICY/scripts/"
cp "$HERE/.agentile/v60-ownership.map" "$POLICY/.agentile/"

REPO="$WORK/pr"
git init -q "$REPO"
g() { git -C "$REPO" -c user.name=lane-guard-test -c user.email=test@invalid -c commit.gpgsign=false "$@"; }

# The base: one file per owner the cases need (owners from the real map).
put() { mkdir -p "$REPO/$(dirname "$1")"; printf '%s\n' "${2:-x}" >"$REPO/$1"; }
put src/shell/store.ts                    # l0
put src/shell/actions/l4/pins.ts          # l4
put src-tauri/src/cluster_tests.rs        # l7
put src-tauri/src/faucet_tests.rs         # l2
put src/fl/datasetBridge.test.ts          # l8
put src-tauri/addresses/40204.json        # frozen
put src-tauri/network/profiles.json       # frozen
put src/surfaces/Unclaimed.tsx            # no row claims it (fallback l0 only)
put Cargo.lock                            # l0 (L0 section 2.1)
put package-lock.json                     # l0
put src-tauri/Cargo.toml                  # l0
put tools/mcp-mirror/package-lock.json    # l6
put .agentile/sprints/active/v60/SPRINT.md # '*' (always allowed)
put .agentile/coverage/ratchet.json       # l0,lq
g add -A && g commit -qm base
BASE="$(g rev-parse HEAD)"

fails=0
n=0

# case <want pass|fail> <name> <branch> <labels, comma list> <characterization> [expect-in-output]
# PR=<number> and AUTHOR=<login> before the call set the PR number and author (LG_PR, LG_AUTHOR).
# The case's changes are applied by the caller to the work tree first (see `edit` and `allow`) and
# committed here; NO_COMMIT=1 judges the current HEAD and leaves the work tree uncommitted.
case_() {
  local want="$1" name="$2" branch="$3" labels="$4" char="$5" expect="${6:-}" head out rc=0 got
  [[ -n "${NO_COMMIT:-}" ]] || { g add -A && g commit -qm "$name" --allow-empty; }
  head="$(g rev-parse HEAD)"
  out="$(LG_LABELS="$(printf '%s' "$labels" | tr ',' '\n')" LG_CHARACTERIZATION="$char" \
    LG_PR="${PR:-}" LG_AUTHOR="${AUTHOR:-}" LG_SOURCE_HEAD="${SOURCE_HEAD:-}" \
    CX_DIFF_ROOT="$REPO" CX_DIFF_HEAD="$head" GITHUB_ACTIONS='' \
    bash "$POLICY/scripts/cx-ownership-check.sh" --guard "$branch" "$BASE" 2>&1)" || rc=$?
  if [[ $rc -eq 0 ]]; then got=pass; else got=fail; fi
  n=$((n + 1))
  if [[ "$got" != "$want" ]]; then
    echo "  TEST FAIL: $name: want=$want got=$got (branch=$branch labels=$labels char=$char)"
    printf '%s\n' "$out" | sed 's/^/      | /'
    fails=$((fails + 1))
  elif [[ -n "$expect" && "$out" != *"$expect"* ]]; then
    echo "  TEST FAIL: $name: $got as wanted, but the output does not name '$expect'"
    printf '%s\n' "$out" | sed 's/^/      | /'
    fails=$((fails + 1))
  else
    echo "  ok: $name -> $got"
  fi
  # Every case starts again from the base.
  g reset -q --hard "$BASE"
  g clean -qfdx
}
edit() { local f; for f in "$@"; do put "$f" "changed by the case"; done; }
allow() { mkdir -p "$REPO/.agentile"; printf '%s\n' "$@" >>"$REPO/.agentile/v60-seams.allow"; }

echo "cx-ownership-check --guard: characterization (behaviour before the seam exemption)"
edit src/shell/actions/l4/pins.ts
case_ pass char-own-lane-file feat/v60-l4-wp07-pins "" ""
edit src/shell/store.ts
case_ fail char-lane-touches-hotspot feat/v60-l5-wp02-hf-caps "" "" "src/shell/store.ts (owner: l0)"
# Before L0-WP01o a branch that is not feat/v60-* passed with a notice whatever it touched (the gap
# the Steer port went through, #963 to #965). It is now judged as no lane: see the last group.
edit src/shell/store.ts src-tauri/addresses/40204.json
case_ fail char-not-a-v60-branch fix/055-sidecar-flake "" "" "src/shell/store.ts (owner: l0)"
edit src/shell/store.ts
case_ fail char-malformed-v60-branch feat/v60-l5-hf-caps "" "" "branch name must be"
edit src-tauri/addresses/40204.json
case_ fail char-chain-touches-frozen feat/v60-chain-r1008-pin "" "" "40204.json (owner: frozen)"
edit src-tauri/network/profiles.json
PR=2060 AUTHOR=SaulBuilds SOURCE_HEAD=54a11f9d65c96c6644aa970d6d47543538726eaa \
  case_ fail profile-approval-does-not-cover-other-blobs feat/v60-l0-wp48-core-0610-pins "" "" "profiles.json (owner: frozen)"
edit src-tauri/src/cluster_tests.rs
case_ pass char-chain-touches-other feat/v60-chain-r1008-pin "" ""
edit src/shell/store.ts
case_ pass char-l0-own-file feat/v60-l0-wp11-ratchets "" ""
edit src-tauri/src/cluster_tests.rs
case_ fail char-l0-foreign-file feat/v60-l0-wp11-ratchets "" "" "cluster_tests.rs (owner: l7)"
edit src/shell/store.ts src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
case_ fail char-seam-branch-no-label feat/v60-l0-wp03-command-registry "" success "cluster_tests.rs (owner: l7)"
edit src/shell/store.ts
case_ pass char-seam-branch-own-files feat/v60-l0-wp03-command-registry "" ""

echo "cx-ownership-check --guard: L0 seam exemption"
# The four cases the swarm lead named (2026-11-27).
edit src/shell/store.ts src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
case_ fail seam-pr-without-label feat/v60-l0-wp03-command-registry "lane:l0" success "cluster_tests.rs (owner: l7)"
edit src/shell/store.ts src-tauri/src/cluster_tests.rs src-tauri/src/faucet_tests.rs
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
case_ fail seam-pr-unlisted-foreign-file feat/v60-l0-wp03-command-registry seam success "faucet_tests.rs (owner: l2)"
edit src/shell/store.ts
case_ fail non-seam-branch-with-label feat/v60-l0-wp11-ratchets seam success "label 'seam'"
edit src/shell/store.ts src-tauri/src/cluster_tests.rs src/fl/datasetBridge.test.ts
allow "# L0-WP03 (lanes/L0_INTEGRATION_SEAMS.md): structural tests that read the handler list" \
  "l0-wp03 src-tauri/src/cluster_tests.rs" "l0-wp03 src/fl/datasetBridge.test.ts"
case_ pass seam-pr-correct feat/v60-l0-wp03-command-registry "lane:l0,seam" success "seam exemption (l0-wp03)"
# The rest of the boundary.
edit src/shell/actions/l4/pins.ts
case_ fail non-seam-lane-branch-with-label feat/v60-l4-wp03-pins seam success "label 'seam'"
edit src/shell/store.ts
PR=55 case_ fail non-v60-branch-with-label fix/055-sidecar-flake seam success "src/shell/store.ts (owner: l0)"
edit src/shell/store.ts
case_ fail seam-range-ends-at-wp10 feat/v60-l0-wp11-ratchets seam success "label 'seam'"
edit src-tauri/src/cluster_tests.rs
allow "l0-wp10 src-tauri/src/cluster_tests.rs"
case_ pass seam-wp10 feat/v60-l0-wp10-deps seam success
edit src-tauri/src/cluster_tests.rs
allow "l0-wp01b src-tauri/src/cluster_tests.rs"
case_ pass seam-follow-up-letter feat/v60-l0-wp01b-seam-exemption seam success
edit src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
case_ fail seam-follow-up-needs-own-rows feat/v60-l0-wp03a-acl-split seam success "cluster_tests.rs (owner: l7)"
edit src-tauri/src/cluster_tests.rs
allow "l0-wp04 src-tauri/src/cluster_tests.rs"
case_ fail seam-other-wp-rows-do-not-count feat/v60-l0-wp03-command-registry seam success "cluster_tests.rs (owner: l7)"
edit src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
case_ fail seam-characterization-red feat/v60-l0-wp03-command-registry seam failure "characterization"
edit src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
case_ fail seam-characterization-missing feat/v60-l0-wp03-command-registry seam "" "characterization"
edit src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
case_ fail seam-label-must-be-exact feat/v60-l0-wp03-command-registry "seam-ish,Seam" success "cluster_tests.rs (owner: l7)"
edit src-tauri/addresses/40204.json
allow "l0-wp03 src-tauri/addresses/40204.json"
case_ fail seam-never-reaches-frozen feat/v60-l0-wp03-command-registry seam success "40204.json (owner: frozen)"
edit src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/*_tests.rs"
case_ fail seam-allowlist-takes-no-globs feat/v60-l0-wp03-command-registry seam success "exact path"
edit src-tauri/src/cluster_tests.rs
allow "l0-wp03 src-tauri/src/../src/cluster_tests.rs"
case_ fail seam-allowlist-takes-no-dot-segments feat/v60-l0-wp03-command-registry seam success "exact path"
edit src-tauri/src/cluster_tests.rs
allow "l3-wp03 src-tauri/src/cluster_tests.rs"
case_ fail seam-allowlist-rows-are-l0-wps feat/v60-l0-wp03-command-registry seam success "allowlist row"
edit src-tauri/src/cluster_tests.rs
case_ fail seam-no-allowlist-file feat/v60-l0-wp03-command-registry seam success "cluster_tests.rs (owner: l7)"
# The allowlist is read from the judged commit, not from the work tree.
edit src-tauri/src/cluster_tests.rs
g add -A && g commit -qm "no allowlist in the commit"
allow "l0-wp03 src-tauri/src/cluster_tests.rs"
NO_COMMIT=1 case_ fail seam-allowlist-from-the-judged-commit feat/v60-l0-wp03-command-registry seam success "cluster_tests.rs (owner: l7)"

echo "cx-ownership-check --guard: branches with no lane (L0-WP01o)"
edit src/shell/store.ts
case_ fail nolane-l0-hotspot fix/691-steer-2-chat "" "" "src/shell/store.ts (owner: l0)"
edit src/shell/actions/l4/pins.ts
case_ fail nolane-lane-file fix/691-steer-3-branch-history "" "" "pins.ts (owner: l4)"
edit src-tauri/addresses/40204.json
case_ fail nolane-frozen chore/address-book "" "" "40204.json (owner: frozen)"
edit src/surfaces/Unclaimed.tsx
case_ fail nolane-fallback-l0-file docs/some-fix "" "" "Unclaimed.tsx (owner: l0)"
edit .agentile/sprints/active/v60/SPRINT.md
case_ pass nolane-process-file docs/sprint-note "" "" "no lane"
put src/shell/routes/l6.tsx "a new registration point"
case_ fail nolane-no-seed-grant fix/seed-l6 "" "" "routes/l6.tsx (owner: l6)"
edit src/shell/store.ts
case_ fail nolane-feat-but-not-v60 feat/059-windows "" "" "src/shell/store.ts (owner: l0)"
edit src/shell/store.ts
case_ fail nolane-v60-lookalike fix/v60-l1-proxy-review-followups "" "" "src/shell/store.ts (owner: l0)"
# The no-lane seam: label, green characterization, and rows for this PR's number.
edit src/shell/store.ts src/shell/actions/l4/pins.ts
allow "# #9001: the Steer follow-up" "pr-9001 src/shell/store.ts" "pr-9001 src/shell/actions/l4/pins.ts"
PR=9001 case_ pass nolane-seam-correct fix/691-steer-4 seam success "seam exemption (pr-9001)"
edit src/shell/store.ts src/shell/actions/l4/pins.ts
allow "pr-9001 src/shell/store.ts"
PR=9001 case_ fail nolane-seam-unlisted-file fix/691-steer-4 seam success "pins.ts (owner: l4)"
edit src/shell/store.ts
allow "pr-9002 src/shell/store.ts"
PR=9001 case_ fail nolane-seam-other-pr-rows fix/691-steer-4 seam success "src/shell/store.ts (owner: l0)"
edit src/shell/store.ts
allow "pr-9001 src/shell/store.ts"
PR=9001 case_ fail nolane-seam-no-label fix/691-steer-4 "" success "src/shell/store.ts (owner: l0)"
edit src/surfaces/Unclaimed.tsx
allow "pr-9001 src/shell/store.ts"
case_ fail nolane-allowlist-edit-needs-the-seam fix/691-steer-4 "" "" ".agentile/v60-seams.allow (owner: l0)"
edit src/shell/store.ts
allow "pr-9001 src/shell/store.ts"
PR=9001 case_ fail nolane-seam-characterization-red fix/691-steer-4 seam failure "characterization"
edit src/shell/store.ts
allow "pr-9001 src/shell/store.ts"
case_ fail nolane-seam-needs-pr-number fix/691-steer-4 seam success "src/shell/store.ts (owner: l0)"
edit src/shell/store.ts
allow "pr-9001 src/shell/store.ts"
PR='9001 x' case_ fail nolane-seam-pr-number-is-digits fix/691-steer-4 seam success "src/shell/store.ts (owner: l0)"
edit src-tauri/addresses/40204.json
allow "pr-9001 src-tauri/addresses/40204.json"
PR=9001 case_ fail nolane-seam-never-frozen fix/691-steer-4 seam success "40204.json (owner: frozen)"
edit src/shell/store.ts
allow "pr-9001 src/shell/*.ts"
PR=9001 case_ fail nolane-seam-rows-are-exact fix/691-steer-4 seam success "exact path"
edit src/shell/store.ts
allow "pr-09001 src/shell/store.ts"
PR=9001 case_ fail nolane-seam-row-key-shape fix/691-steer-4 seam success "allowlist row"
# Rows already in the base allowlist (staged by an earlier PR) do not count for this PR.
mkdir -p "$REPO/.agentile"; printf '%s\n' "pr-9001 src/shell/store.ts" >"$REPO/.agentile/v60-seams.allow"
g add -A && g commit -qm "an earlier PR stages rows for #9001"
STAGED_BASE="$(g rev-parse HEAD)"
edit src/shell/store.ts
g add -A && g commit -qm "#9001 edits the store, adding no rows"
out="$(LG_LABELS=seam LG_CHARACTERIZATION=success LG_PR=9001 CX_DIFF_ROOT="$REPO" CX_DIFF_HEAD="$(g rev-parse HEAD)" \
  GITHUB_ACTIONS='' bash "$POLICY/scripts/cx-ownership-check.sh" --guard fix/691-steer-4 "$STAGED_BASE" 2>&1)" && rc=0 || rc=$?
n=$((n + 1))
if [[ $rc -ne 0 && "$out" == *"already in the base allowlist"* && "$out" == *"store.ts (owner: l0)"* ]]; then
  echo "  ok: nolane-seam-staged-rows-do-not-count -> fail"
else
  echo "  TEST FAIL: nolane-seam-staged-rows-do-not-count (rc=$rc)"; printf '%s\n' "$out" | sed 's/^/      | /'; fails=$((fails + 1))
fi
g reset -q --hard "$BASE"; g clean -qfdx
# pr-<n> rows are for branches with no lane only: an L0 seam branch uses its WP's rows.
edit src-tauri/src/cluster_tests.rs
allow "pr-9001 src-tauri/src/cluster_tests.rs"
PR=9001 case_ fail l0-seam-ignores-pr-rows feat/v60-l0-wp03-command-registry seam success "cluster_tests.rs (owner: l7)"
# A lane branch still may not carry the label, PR number or not.
edit src/shell/actions/l4/pins.ts
allow "pr-9001 src/shell/actions/l4/pins.ts"
PR=9001 case_ fail lane-branch-label-still-refused feat/v60-l4-wp03-pins seam success "label 'seam'"
# Bots: a dependabot or renovate branch opened by that bot may also change lockfiles.
edit Cargo.lock package-lock.json tools/mcp-mirror/package-lock.json
AUTHOR='dependabot[bot]' case_ pass bot-lockfiles dependabot/cargo/zip-9.0.6 "" "" "lane: bot"
edit Cargo.lock
AUTHOR='renovate[bot]' case_ pass bot-renovate-lockfile renovate/zip-9.x "" ""
edit Cargo.lock src-tauri/Cargo.toml
AUTHOR='dependabot[bot]' case_ fail bot-manifest-is-owned dependabot/cargo/zip-9.0.6 "" "" "src-tauri/Cargo.toml (owner: l0)"
edit Cargo.lock
AUTHOR='SaulBuilds' case_ fail bot-branch-name-alone dependabot/cargo/zip-9.0.6 "" "" "Cargo.lock (owner: l0)"
edit Cargo.lock
AUTHOR='renovate[bot]' case_ fail bot-author-must-match-branch dependabot/cargo/zip-9.0.6 "" "" "Cargo.lock (owner: l0)"
edit Cargo.lock
AUTHOR='dependabot[bot]' case_ fail bot-author-alone fix/zip-bump "" "" "Cargo.lock (owner: l0)"
put ci/characterization.d/package-lock.json "{}"
AUTHOR='dependabot[bot]' case_ fail bot-no-new-lockfile dependabot/npm_and_yarn/x "" "" "package-lock.json (owner: l0)"
edit .agentile/coverage/ratchet.json
AUTHOR='github-actions[bot]' case_ pass bot-lq-record bot/lq-ratchet-0123456789ab "" "" "lane: bot"
edit .agentile/coverage/ratchet.json src/shell/store.ts
AUTHOR='github-actions[bot]' case_ fail bot-lq-record-only-ratchet bot/lq-ratchet-0123456789ab "" "" "src/shell/store.ts (owner: l0)"
edit .agentile/coverage/ratchet.json
AUTHOR='SaulBuilds' case_ fail bot-lq-record-needs-actions-author bot/lq-ratchet-0123456789ab "" "" "ratchet.json (owner: l0,lq)"
edit Cargo.lock
AUTHOR='github-actions[bot]' case_ fail bot-lq-record-no-lockfiles bot/lq-ratchet-0123456789ab "" "" "Cargo.lock (owner: l0)"
edit src-tauri/addresses/40204.json
AUTHOR='dependabot[bot]' case_ fail bot-never-frozen dependabot/npm_and_yarn/x "" "" "40204.json (owner: frozen)"

# The Steer port (#963, #964, #965) went through the gap; its merged edits are retroactive rows in
# the real allowlist. Each PR's own file list, judged with those rows, passes; any other PR number
# does not, so the rows grant nothing to a new PR.
steer_963=(src-tauri/permissions/l1-commands.toml src-tauri/src/commands/l1.rs src-tauri/src/hermes.rs
  src-tauri/src/hermes_session_tests.rs src/agent/harness.ts src/agent/learnLauncher.ts
  src/agent/sidecarProvider.steer.test.ts src/agent/sidecarProvider.ts
  src/bridge/contracts/agentSteer.contract.test.ts src/bridge/domains/agentHarness.ts src/bridge/lanes/l1.ts
  src/bridge/sim/l1.ts src/bridge/tauri/agent.ts src/bridge/tauri/invoke.ts src/bridge/tauri/l1.ts)
steer_964=(src/agent/runTimeline.ts src/components/AgentChat.tsx src/components/hermesChatBoard.test.tsx
  src/shell/actions/l1/turn.ts src/shell/slices/chatHistory.ts src/shell/state.ts
  src/shell/steerMidRun.store.test.ts src/shell/store.ts)
steer_965=(src-tauri/src/hermes.rs src-tauri/src/hermes_session_tests.rs src/agent/sidecarProvider.branch.test.ts
  src/agent/sidecarProvider.ts src/bridge/contracts/agentSteer.contract.test.ts src/bridge/lanes/l1.ts
  src/bridge/sim/l1.ts src/bridge/tauri/l1.ts src/shell/actions/l4/chatHistory.ts
  src/shell/actions/l4/threadEdit.ts src/shell/branchChat.store.test.ts src/shell/store.ts)
retro() { # <pr> <branch> <want> <pr number judged> files...
  local pr="$1" branch="$2" want="$3" judged="$4"; shift 4
  edit "$@"
  cp "$HERE/.agentile/v60-seams.allow" "$REPO/.agentile/v60-seams.allow" 2>/dev/null ||
    { mkdir -p "$REPO/.agentile"; cp "$HERE/.agentile/v60-seams.allow" "$REPO/.agentile/"; }
  PR="$judged" case_ "$want" "steer-retro-$pr-as-pr-$judged" "$branch" seam success
}
retro 963 fix/691-steer-1-session-api pass 963 "${steer_963[@]}"
retro 964 fix/691-steer-2-chat pass 964 "${steer_964[@]}"
retro 965 fix/691-steer-3-branch-history pass 965 "${steer_965[@]}"
retro 964 fix/691-steer-2-chat fail 9964 "${steer_964[@]}"
retro 965 fix/691-steer-3-branch-history fail 964 "${steer_965[@]}"

if [[ $fails -eq 0 ]]; then echo "GUARD TESTS: PASS ($n cases)"; else echo "GUARD TESTS: FAIL ($fails of $n)"; exit 1; fi
