#!/usr/bin/env bash
# cx-ownership-check.sh — the mechanical race-guard for the CX planset (01_SCOPE §5.1).
#
# A feature WP must only touch files its lane OWNS (.agentile/cx-ownership.map, from
# 02_ARCHITECTURE §3.3). This asserts that a branch's diff vs a base ref is a subset of its
# lane's owned set. Run in CI / before every merge:
#
#     scripts/cx-ownership-check.sh <lane> [base-ref]      # default base = origin/main
#     scripts/cx-ownership-check.sh --map v60 <lane> [base-ref]
#     scripts/cx-ownership-check.sh --lane-of <branch>     # feat/v60-l<N>-wpNN-<slug> -> l<N>
#     scripts/cx-ownership-check.sh --guard <branch> <base-ref>  # lane-guard.yml's whole decision
#         (env LG_LABELS, LG_CHARACTERIZATION, LG_PR = the PR number, LG_AUTHOR = the PR author login)
#     scripts/cx-ownership-check.sh --seam-of <branch>     # feat/v60-l0-wp03-<slug> -> l0-wp03
#     scripts/cx-ownership-check.sh --selftest             # unit-checks the matcher, no git
#
# Maps: cx (default; lanes s0..s7, s0 = scaffold, owns the spine; see the map header) and v60
# (.agentile/v60-ownership.map, lanes l0..l9 and lq; read by lane-guard.yml, written into
# .github/CODEOWNERS by scripts/gen-codeowners.mjs).
set -euo pipefail
# lane-guard-api: 2 (lane-guard.yml calls --guard when the base's copy of this script carries this line)
# lane-guard-api 2 since L0-WP01o: --guard also judges branches with no lane and reads LG_PR, LG_AUTHOR.

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# The checkout whose diff is judged. lane-guard runs the base's copy of this script and map from a
# temp dir (so a PR cannot change the rules it is judged by) and points this at the PR checkout.
DIFF_ROOT="${CX_DIFF_ROOT:-$REPO_ROOT}"
# The commit judged: lane-guard passes the event sha, so a moved HEAD cannot shrink the diff.
DIFF_HEAD="${CX_DIFF_HEAD:-HEAD}"
MAP_NAME=cx
MAP="$REPO_ROOT/.agentile/cx-ownership.map"
V60_LANES=()
V60_RES=()
V60_CREATE_LANES=()
V60_CREATE_RES=()
# L0 seam exemption (swarm lead decision 2026-11-27, 09_SWARM_EXECUTION 1-2). Set by --guard only
# when every condition holds; SEAM_PATHS are this WP's exact paths from the allowlist.
SEAM_ALLOW=.agentile/v60-seams.allow
SEAM_WP=""
SEAM_PATHS=()
ALLOWED_BY=""

use_map() { # cx | v60
  case "$1" in
    cx)  MAP_NAME=cx;  MAP="$REPO_ROOT/.agentile/cx-ownership.map" ;;
    v60) MAP_NAME=v60; MAP="$REPO_ROOT/.agentile/v60-ownership.map"; load_v60 ;;
    *) echo "unknown map '$1' (cx | v60)" >&2; return 2 ;;
  esac
}

# v60 globs follow CODEOWNERS: '**' spans '/', '*' and '?' stay inside one path segment.
# Sets GLOB_ERE (no output): load_v60 converts every map row, and a $(...) per row forked one
# subshell per row (about 470 per run, most of a lane-guard run's time; on a loaded CI runner
# the lane-guard tests in scripts/codeowners.test.mjs ran past vitest's 5 s timeout).
GLOB_ERE=""
glob_to_ere() {
  local g="$1" re="" c i n=${#1}
  for ((i = 0; i < n; i++)); do
    c="${g:i:1}"
    case "$c" in
      '*') if [[ "${g:i+1:1}" == '*' ]]; then re+='.*'; i=$((i + 1)); else re+='[^/]*'; fi ;;
      '?') re+='[^/]' ;;
      '.'|'+'|'('|')'|'{'|'}'|'['|']'|'^'|'$'|'|'|'\') re+="\\$c" ;;
      *) re+="$c" ;;
    esac
  done
  GLOB_ERE="$re"
}

load_v60() {
  local l pat
  [[ -f "$MAP" ]] || { echo "missing $MAP" >&2; return 2; }
  V60_LANES=(); V60_RES=(); V60_CREATE_LANES=(); V60_CREATE_RES=()
  while read -r l pat || [[ -n "${l:-}" ]]; do # '||': keep a last row with no trailing newline
    [[ -z "${l:-}" || "${l:0:1}" == "#" ]] && continue
    # CODEOWNERS reads 'dir/' as the directory, this matcher as a literal path: refuse the form.
    [[ "$pat" == */ ]] && { echo "v60 map: glob '$pat' ends in '/'; write '${pat}**'" >&2; return 2; }
    if [[ "$l" == create:* ]]; then # seed grant: never an owner, see v60_may_create
      glob_to_ere "$pat"
      V60_CREATE_LANES+=("${l#create:}"); V60_CREATE_RES+=("^${GLOB_ERE}\$")
      continue
    fi
    glob_to_ere "$pat"
    V60_LANES+=("$l"); V60_RES+=("^${GLOB_ERE}\$")
  done < "$MAP"
}

# The lanes (comma list) of the LAST matching non-'*' row; empty when no row claims the file.
v60_owner() {
  local file="$1" i owner=""
  for ((i = 0; i < ${#V60_LANES[@]}; i++)); do
    [[ "${V60_LANES[i]}" == "*" ]] && continue
    [[ "$file" =~ ${V60_RES[i]} ]] && owner="${V60_LANES[i]}"
  done
  printf '%s' "$owner"
}

# What a bot branch may change beyond the '*' files (L0-WP01o). BOT_KIND is set by --guard.
#   deps (dependabot/*, renovate/* opened by that bot): an existing Cargo.lock or package-lock.json
#     (status M: a bot never adds one, so a new file that only looks like a lockfile is refused);
#   lq-record (bot/lq-ratchet-<12 hex> opened by github-actions[bot], lq-compare.yml's record job):
#     .agentile/coverage/ratchet.json only.
BOT_KIND=""
bot_may_change() { # <file> <status>
  case "$BOT_KIND" in
    deps)
      [[ "$2" == M ]] || return 1
      case "${1##*/}" in Cargo.lock | package-lock.json) return 0 ;; esac ;;
    lq-record) [[ "$1" == .agentile/coverage/ratchet.json && "$2" == M ]] && return 0 ;;
  esac
  return 1
}

# 'create:<lanes> <glob>' rows: those lanes may ADD a matching file absent at the base (L0 seeding
# another lane's registration point, section 2.2). Editing or deleting it stays with its owner.
v60_may_create() {
  local lane="$1" file="$2" i
  for ((i = 0; i < ${#V60_CREATE_LANES[@]}; i++)); do
    [[ ",${V60_CREATE_LANES[i]}," == *",$lane,"* && "$file" =~ ${V60_CREATE_RES[i]} ]] && return 0
  done
  return 1
}

v60_always_allowed() {
  local file="$1" i
  for ((i = 0; i < ${#V60_LANES[@]}; i++)); do
    [[ "${V60_LANES[i]}" == "*" && "$file" =~ ${V60_RES[i]} ]] && return 0
  done
  return 1
}

# Branch -> lane for lane-guard. Prints the lane and returns 0; returns 1 for a branch the guard
# does not govern (not feat/v60-*); returns 2 for a feat/v60-* branch that is neither
# feat/v60-l<N>-wpNN[a-z]-<slug> nor feat/v60-chain-<slug>. The chain lane gets 'chain': here it is
# held to the frozen paths only, and LQ's chain-touch guard judges the rest.
lane_of() {
  local b="$1"
  [[ "$b" == feat/v60-* ]] || return 1
  if [[ "$b" =~ ^feat/v60-chain-[a-z0-9][a-z0-9.-]*$ ]]; then printf chain; return 0; fi
  if [[ "$b" =~ ^feat/v60-(l[0-9]|lq)-wp[0-9]{2}[a-z]?-[a-z0-9][a-z0-9.-]*$ ]]; then
    printf '%s' "${BASH_REMATCH[1]}"; return 0
  fi
  return 2
}

# Returns 0 if $file is allowed for $lane. $3 is the file's git status in the diff (A added,
# D deleted, M or anything else modified; default M).
# cx: in [[ str == pat ]], '*' spans '/', so a trailing '**' or '*' matches any subpath; a file is
# allowed by any of the lane's globs plus the always-allowed '*' globs. The status is not used.
# v60: the owner is the last matching row (see v60_owner); '*' rows are always allowed; a 'create:'
# row also allows an added file; frozen files are allowed to no lane; 'chain' may touch any file
# that is not frozen. 'none' (a branch with no lane, L0-WP01o) owns nothing: it may touch only the
# '*' process files and a file no row claims (the fallback 'l0 **' row claims every other file for
# L0), 'bot' (a dependabot or renovate branch opened by that bot) also lockfiles, and either one a
# file the seam allowlist lists for its PR number when the no-lane seam exemption holds.
file_allowed() {
  local lane="$1" file="$2" status="${3:-M}" l pat owner p
  ALLOWED_BY=""
  if [[ "$MAP_NAME" == v60 ]]; then
    v60_always_allowed "$file" && return 0
    owner="$(v60_owner "$file")"
    [[ "$owner" == frozen ]] && return 1
    [[ "$lane" == chain ]] && return 0
    if [[ "$lane" == none || "$lane" == bot ]]; then
      [[ -z "$owner" ]] && return 0
      [[ "$lane" == bot ]] && bot_may_change "$file" "$status" && return 0
      if [[ -n "$SEAM_WP" ]]; then
        # The PR adds its own pr-<number> rows to the allowlist, reviewed with the change (as an L0
        # seam PR does); with the exemption on, that one L0 file is allowed too.
        [[ "$file" == "$SEAM_ALLOW" ]] && { ALLOWED_BY=seam; return 0; }
        for p in ${SEAM_PATHS[@]+"${SEAM_PATHS[@]}"}; do
          [[ "$file" == "$p" ]] && { ALLOWED_BY=seam; return 0; }
        done
      fi
      return 1
    fi
    [[ ",$owner," == *",$lane,"* ]] && return 0
    [[ "$status" == A ]] && v60_may_create "$lane" "$file" && return 0
    # The seam exemption: only an L0 branch, only exact listed paths, never a frozen one (above).
    if [[ -n "$SEAM_WP" && "$lane" == l0 ]]; then
      for p in ${SEAM_PATHS[@]+"${SEAM_PATHS[@]}"}; do
        [[ "$file" == "$p" ]] && { ALLOWED_BY=seam; return 0; }
      done
    fi
    return 1
  fi
  while read -r l pat || [[ -n "${l:-}" ]]; do
    [[ -z "${l:-}" || "${l:0:1}" == "#" ]] && continue
    if [[ "$l" == "$lane" || "$l" == "*" ]]; then
      # shellcheck disable=SC2053
      [[ "$file" == $pat ]] && return 0
    fi
  done < "$MAP"
  return 1
}

# Branch -> seam WP id. Prints l0-wpNN[a-z] and returns 0 for an L0 seam branch (WP01 to WP10 and
# their lettered follow-ups); returns 1 for any other branch.
seam_of() {
  [[ "$1" =~ ^feat/v60-l0-wp(0[1-9]|10)([a-z]?)-[a-z0-9][a-z0-9.-]*$ ]] || return 1
  printf 'l0-wp%s%s' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"
}

# Reads $SEAM_ALLOW from the judged commit (never the work tree) into SEAM_PATHS, keeping the rows
# of key $1. Row format: '<key> <path>', key = l0-wpNN[a-z] (an L0 seam WP) or pr-<number> (a PR
# from a branch with no lane, L0-WP01o; a PR number is never reused), path exact (no globs, no '.' or '..'
# segments, no leading or trailing '/'). Any malformed row fails the whole file (exit 2).
# $2 (optional): the base ref. A pr-<number> row counts only when this PR's own diff adds it (it is
# not in the base's allowlist), so another PR cannot stage rows for it that its reviewer never sees.
load_seam_allow() {
  local wp="$1" base="${2:-}" text row_wp row_path extra n=0 based=""
  SEAM_PATHS=()
  if [[ "$wp" == pr-* && -n "$base" ]]; then
    based="$(cd "$DIFF_ROOT" && git show "$base:$SEAM_ALLOW" 2>/dev/null | awk 'NF >= 2 && $1 !~ /^#/ {print $1 " " $2}')" || based=""
  fi
  if ! text="$(cd "$DIFF_ROOT" && git show "$DIFF_HEAD:$SEAM_ALLOW" 2>/dev/null)"; then
    echo "seam: $SEAM_ALLOW is not in the judged commit, so no other lane's file is listed"
    return 0
  fi
  while read -r row_wp row_path extra || [[ -n "${row_wp:-}" ]]; do
    n=$((n + 1))
    [[ -z "${row_wp:-}" || "${row_wp:0:1}" == "#" ]] && continue
    if [[ ! "$row_wp" =~ ^(l0-wp(0[1-9]|10)[a-z]?|pr-[1-9][0-9]*)$ || -z "${row_path:-}" || -n "${extra:-}" ]]; then
      echo "$SEAM_ALLOW:$n: allowlist row must be '<l0-wpNN[a-z] | pr-<number>> <path>'" >&2; return 2
    fi
    if [[ "$row_path" == *[\*\?\[]* || "$row_path" == /* || "$row_path" == */ ||
      "/$row_path/" == */./* || "/$row_path/" == */../* || "$row_path" == *//* ]]; then
      echo "$SEAM_ALLOW:$n: '$row_path' must be an exact path (no globs, no '.' or '..', no leading or trailing '/')" >&2
      return 2
    fi
    if [[ "$row_wp" == "$wp" ]]; then
      if [[ -n "$based" ]] && printf '%s\n' "$based" | grep -Fxq -- "$row_wp $row_path"; then
        echo "seam: '$row_wp $row_path' is already in the base allowlist; it counts only when this PR adds it"
        continue
      fi
      SEAM_PATHS+=("$row_path")
    fi
  done <<<"$text"
  echo "seam: $SEAM_ALLOW lists ${#SEAM_PATHS[@]} path(s) for $wp"
}

selftest() {
  local fails=0
  check() { # <expect pass|fail> <lane> <file> [git status: A added, M modified (default), D deleted]
    local st="${4:-M}"
    if file_allowed "$2" "$3" "$st"; then local got=pass; else local got=fail; fi
    if [[ "$got" != "$1" ]]; then echo "  SELFTEST FAIL: lane=$2 file=$3 status=$st want=$1 got=$got"; fails=1
    else echo "  ok: lane=$2 file=$3 status=$st -> $got"; fi
  }
  echo "cx-ownership-check --selftest"
  use_map cx
  check pass s1 src-tauri/src/model.rs           # s1 owns model.rs
  check pass s1 src/surfaces/Models.tsx          # s1 owns its surface
  check pass s1 src/bridge/tauri/models.ts       # s1 owns its bridge impl
  check fail s1 src/surfaces/Groups.tsx          # Groups belongs to s3 -> RACE, must fail
  check fail s1 src/bridge/domains.ts            # the spine belongs to s0 only -> must fail
  check fail s1 src-tauri/src/lib.rs             # the command registry is s0-frozen -> must fail
  check pass s3 src-tauri/src/comms.rs           # s3 owns comms.rs
  check fail s3 src-tauri/src/storage.rs         # storage is s2 -> must fail
  check pass s0 src/bridge/domains.ts            # s0 owns the whole spine
  check pass s0 src-tauri/src/lib.rs
  check pass s2 .agentile/sprints/active/sprint-cx-s2/SPRINT.md   # always-allowed
  check fail s4 src/surfaces/Train.tsx           # Train is s5 -> must fail

  # v60 map (.agentile/v60-ownership.map): the LAST matching row owns a file, '*' stays inside one
  # path segment and '**' spans segments (the CODEOWNERS rules, so both files agree).
  use_map v60
  check fail l5 src/shell/store.ts               # hotspot: owner l0 -> a lane PR must fail
  check pass l4 src/shell/actions/l4/pins.ts     # a lane's own action module
  check fail l4 src/shell/actions/l1/turn.ts     # another lane's action module
  check pass l0 src-tauri/src/lib.rs
  check fail l1 src-tauri/permissions/l2-commands.toml
  check pass l1 src-tauri/src/hermes_mcp.rs
  check pass l1 src-tauri/src/model_proxy_http.rs
  # L0-WP08b (seam for L8): each lane pins its own registered routes in its own route test file, and
  # L8 shares the setup card list with L3 (it adds its card's import there).
  check pass l8 src/shell/routes/l8.test.tsx A
  check fail l3 src/shell/routes/l8.test.tsx A
  check pass l3 src/shell/routes/l3.test.tsx A
  check pass l8 src/setup/cards/index.ts
  check pass l3 src/setup/cards/index.ts
  check fail l8 src/setup/cards/joinGroup.ts
  check fail l6 src/setup/cards/index.ts
  # L0-WP07g: each lane registers its launch hooks in its own src/shell/launch/l<N>.ts.
  check pass l1 src/shell/launch/l1.ts
  check fail l2 src/shell/launch/l1.ts
  check pass l0 src/shell/launch/registry.ts
  check fail l1 src/shell/launch/registry.ts
  # L0-WP01q: L1's dev-only ACP test agent crate (tests build it; no bundle ships it).
  check pass l1 crates/citrate-acp-test-agent/Cargo.toml A
  check pass l1 crates/citrate-acp-test-agent/src/main.rs A
  check pass l1 crates/citrate-acp-test-agent/src/main.rs
  check fail l0 crates/citrate-acp-test-agent/src/main.rs # L1's now: L0 no longer edits it
  check fail l2 crates/citrate-acp-test-agent/src/main.rs
  check fail l1 crates/citrate-other/Cargo.toml A # only the named crate moves; crates/** stays L0
  check pass l0 crates/citrate-other/Cargo.toml A
  check fail l5 src-tauri/src/model_proxy_http.rs # L5's model rows must not reach L1's proxy
  check pass l2 src-tauri/src/hic/engine.rs
  check pass l2 kit/src/ceremony.rs              # D-12: ceremony code is L2
  check pass l3 src/onboarding/Onboarding.tsx
  check fail l3 src/onboarding/LocalModelControls.tsx # the later, narrower L5 row wins
  check pass l5 src/onboarding/LocalModelControls.tsx
  check fail l5 src-tauri/src/media_intake.rs    # L4's file, not under L5's media rows
  check pass l4 src-tauri/src/social.rs          # shared row: L4 and L6
  check pass l6 src-tauri/src/social.rs
  check pass l6 components/src/mcp_subregistry.rs
  check fail l2 components/src/mcp_subregistry.rs
  check pass l7 src-tauri/src/cluster_mesh.rs
  check pass l7 release/signoffs/CL-S4_PRIVATE_LINKS_ADDENDUM.md
  check fail l7 release/signoffs/CL-S4.json      # signed records stay L0 (owner-pinned review)
  check pass l8 src/fl/RoundsRoute.tsx
  check fail l8 src-tauri/src/fl_rounds/inner.rs # '*' in fl_*.rs must not cross '/'
  # L0-WP01n (seam for L4-WP02): the one L8 snapshot that captures L4's group thread is shared
  # l4,l8; the test that writes it and every other src/fl snapshot stay L8's alone.
  check pass l4 src/fl/__snapshots__/groupRoundCardsFlagOff.test.tsx.snap
  check pass l8 src/fl/__snapshots__/groupRoundCardsFlagOff.test.tsx.snap
  check fail l4 src/fl/groupRoundCardsFlagOff.test.tsx
  check fail l4 src/fl/__snapshots__/flFoundation.test.tsx.snap A
  check fail l5 src/fl/__snapshots__/groupRoundCardsFlagOff.test.tsx.snap
  # L0-WP01w (seam for L4-WP16, collapsible step cards): the Hermes chat board test is shared l0,l4
  # because WP16 changes its "finished run collapses" case; every other src/components test stays put.
  check pass l4 src/components/hermesChatBoard.test.tsx
  check pass l0 src/components/hermesChatBoard.test.tsx
  check fail l4 src/components/hermesChatBranch.test.tsx
  check fail l1 src/components/hermesChatBoard.test.tsx
  check pass l2 src-tauri/formal/WebSigningBudgetB3.tla A # L0-WP01g: the new B-3 model files
  check pass l2 src-tauri/formal/WebSigningBudgetB3_Deploys.cfg
  check pass l2 src-tauri/formal/WebSigningBudgetB3.md
  check fail l2 src-tauri/formal/WebSigningBudget.tla    # the base model stays L0's
  check fail l2 src-tauri/formal/WebSigningBudget_Live.cfg
  check fail l2 src-tauri/formal/tlc_expect.py
  check pass l0 src-tauri/formal/WebSigningBudget.tla
  check fail l0 src-tauri/formal/WebSigningBudgetB3.tla M
  check pass l9 src-tauri/src/pqc_seal.rs
  check pass lq scripts/ci/lq/chain-touch.mjs
  check fail l0 .agentile/coverage/TRIPWIRES.md  # LQ's, inside L0's coverage dir
  check pass l3 src/shell/places.ts              # L3 since WP08 (the route registry)
  check fail l0 src/shell/PlaceView.tsx
  check pass l0 src/shell/routes/registry.ts     # the registry stays L0
  check fail l3 src/shell/routes/l6.tsx          # a lane route file is its own lane's
  # L0-WP01m (seam for L3-WP09): the tests of L3's route table and PlaceView, and the Hermes
  # surfaces L3 moves under Agent and Settings, are L3's; HermesLearn.tsx stays unclaimed (L5's per
  # the L8 lane file 2.2), and the L0 route registry and its tests stay L0's.
  check pass l3 src/shell/places.test.ts
  # L0-WP01z (seam for L3-WP07, coach retirement): L3 owns the coach IA test it replaces, and shares
  # truthNotRunning.test.tsx with L0 (one case reads L3's setup copy). Each lane may ADD an ADR whose
  # name carries its lane id (a ratchet ADR for its own removed tests); editing ADRs stays reviewed.
  check pass l3 src/shell/coachIa.test.tsx D
  check pass l3 src/surfaces/truthNotRunning.test.tsx
  check pass l0 src/surfaces/truthNotRunning.test.tsx
  check fail l4 src/surfaces/truthNotRunning.test.tsx
  check pass l3 docs/adr/ADR-2026-11-29-l3-coach-retired.md A
  check fail l3 docs/adr/ADR-2026-11-29-l3-coach-retired.md M
  check fail l3 docs/adr/ADR-2026-11-29-l4-other.md A
  check pass l8 docs/adr/ADR-2026-11-29-l8-rounds.md A
  check fail l3 docs/adr/ADR-2026-11-29-lq-judge-tests-superseded.md
  check pass l3 src/shell/places.v060.test.ts A
  check pass l3 src/shell/placeView.render.test.tsx
  check pass l3 src/shell/placeView.settingsSections.test.tsx
  check pass l3 src/shell/placeView.controlsWeb.test.tsx
  check pass l3 src/surfaces/hermes/HermesControls.tsx
  check pass l3 src/surfaces/hermes/ControlsPanel.tsx
  check pass l3 src/surfaces/hermes/controlsPanel.test.tsx
  check pass l3 src/surfaces/hermes/hermesWork.test.tsx
  check pass l3 src/surfaces/hermes/HermesWork.tsx
  check pass l3 src/surfaces/hermes/ControlsRecords.tsx
  check pass l3 src/surfaces/hermes/controlsRecords.test.tsx
  check pass l3 src/surfaces/hermes/HermesSetupCard.tsx
  check fail l0 src/shell/places.test.ts         # moved to L3: L0 no longer edits it
  check fail l4 src/shell/placeView.render.test.tsx
  check fail l3 src/surfaces/hermes/HermesLearn.tsx
  check fail l3 src/surfaces/hermes/hermesLearn.test.tsx # L8-WP16 edits it; Agent > Learn is L5's
  check fail l3 src/shell/routes/registry.test.ts
  check fail l3 src/shell/routes/bootstrap.test.tsx
  check fail l3 fixtures/seams/routes-resolve.a826e441.json
  check fail l0 src-tauri/addresses/40204.json   # frozen: no lane branch may touch it
  check fail l1 .agentile/v60-ownership.map      # only L0 edits the map
  check pass l0 .agentile/v60-seams.allow        # the seam allowlist is L0's (fallback row)
  check fail l3 .agentile/v60-seams.allow
  check pass l4 .agentile/sprints/active/v60/SPRINT.md # always allowed
  check pass l0 src/surfaces/Unclaimed.tsx       # unclaimed paths fall back to L0
  check fail l9 src/surfaces/Unclaimed.tsx
  # L0 seeds the per-lane registration points (section 2.2, WP03 to WP08): it may ADD one that does
  # not exist at the base; editing or deleting it afterwards is the owning lane's alone.
  check pass l0 src-tauri/src/commands/l1.rs A
  check pass l0 src-tauri/permissions/l3-commands.toml A
  check pass l0 src/bridge/lanes/l5.ts A
  check pass l0 src/shell/actions/l4/x.ts A
  check pass l0 src-tauri/src/lanes/l2/hooks.rs A
  check pass l0 src/shell/routes/l6.tsx A
  check fail l0 src-tauri/src/commands/l1.rs M   # exists at the base: L1's file
  check fail l0 src/bridge/lanes/l5.ts D         # deleting is not creating
  check fail l2 src-tauri/src/commands/l1.rs A   # only L0 seeds another lane's point
  check fail l0 src-tauri/src/provider_new.rs A  # L1 code, not a registration point
  check fail l0 src-tauri/addresses/40204.json A # frozen beats the seed grant
  check pass l1 src-tauri/src/commands/l1.rs A   # the lane may add its own point too
  # Chain lane branches in this repo: frozen paths only (LQ's chain-touch guard covers the rest).
  check fail chain src-tauri/addresses/40204.json
  check fail chain src-tauri/network/profiles.json
  check pass chain src-tauri/src/node_pin.rs
  # No lane (L0-WP01o): a branch that is not feat/v60-* owns no file. It may change the '*' process
  # files only (the fallback row gives every unclaimed path to L0); frozen files never; no seed
  # grant. A bot branch (dependabot or renovate, opened by that bot) may also change lockfiles.
  check fail none src/surfaces/Unclaimed.tsx     # unclaimed paths are L0's (fallback row)
  check fail none src/agent/sidecarProvider.ts   # the Steer port's fallback-L0 edits (#963)
  check pass none .agentile/sprints/active/v60/SPRINT.md
  check fail none src/shell/store.ts
  check fail none src/shell/actions/l4/pins.ts
  check fail none src/shell/routes/l6.tsx A
  check fail none src-tauri/addresses/40204.json
  check fail none Cargo.lock
  BOT_KIND=deps
  check pass bot Cargo.lock
  check fail bot ci/characterization.d/package-lock.json A # a new "lockfile" is not a bump
  check fail bot .agentile/coverage/ratchet.json
  check pass bot package-lock.json
  check pass bot tools/mcp-mirror/package-lock.json
  check fail bot package.json
  check fail bot src-tauri/Cargo.toml
  check fail bot src/shell/store.ts
  check fail bot src-tauri/addresses/40204.json
  check fail bot src/surfaces/Unclaimed.tsx
  BOT_KIND=lq-record
  check pass bot .agentile/coverage/ratchet.json
  check fail bot Cargo.lock
  check fail bot .agentile/coverage/tripwires.json
  BOT_KIND=""

  # Branch name -> lane (lane-guard.yml). 1 = not a lane branch (skip), 2 = malformed v60 branch.
  lane_case() { # <want lane|none|bad> <branch>
    local got rc=0
    got="$(lane_of "$2")" || rc=$?
    case "$rc" in 0) ;; 1) got=none ;; *) got=bad ;; esac
    if [[ "$got" != "$1" ]]; then echo "  SELFTEST FAIL: branch=$2 want=$1 got=$got"; fails=1
    else echo "  ok: branch=$2 -> $got"; fi
  }
  lane_case l5 feat/v60-l5-wp02-hf-caps
  lane_case lq feat/v60-lq-wp04-chain-touch
  lane_case l0 feat/v60-l0-wp24-release-0.6.0
  lane_case l2 feat/v60-l2-wp99b-split-example
  lane_case none fix/055-sidecar-flake
  lane_case chain feat/v60-chain-r1008-pin       # chain lane: frozen paths here, the rest in LQ's guard
  lane_case bad 'feat/v60-chain-$(id)'
  lane_case bad feat/v60-l5-hf-caps              # no wp number
  lane_case bad feat/v60-L5-wp02-hf-caps
  lane_case bad feat/v60-l10-wp01-x
  lane_case bad 'feat/v60-l5-wp02-$(id)'

  # Branch -> seam WP (the exemption's condition (a)): L0 WP01 to WP10 and lettered follow-ups.
  seam_case() { # <want wp|none> <branch>
    local got
    got="$(seam_of "$2")" || got=none
    if [[ "$got" != "$1" ]]; then echo "  SELFTEST FAIL: seam branch=$2 want=$1 got=$got"; fails=1
    else echo "  ok: seam branch=$2 -> $got"; fi
  }
  seam_case l0-wp03 feat/v60-l0-wp03-command-registry
  seam_case l0-wp01b feat/v60-l0-wp01b-seam-exemption
  seam_case l0-wp10 feat/v60-l0-wp10-deps
  seam_case none feat/v60-l0-wp11-ratchets
  seam_case none feat/v60-l0-wp00-x
  seam_case none feat/v60-l5-wp03-x
  seam_case none feat/v60-l0-wp03ab-x
  seam_case none 'feat/v60-l0-wp03-$(id)'
  if [[ $fails -eq 0 ]]; then echo "SELFTEST: PASS"; else echo "SELFTEST: FAIL"; return 1; fi
}

# lane-guard.yml's decision for one PR (moved here from the workflow so it is tested end to end by
# scripts/cx-ownership-check.test.sh). <branch> is the PR's head ref, <base> the commit it merges
# into; the judged commit is CX_DIFF_HEAD in CX_DIFF_ROOT. Exit 0 pass, non-zero fail.
guard() {
  local branch="${1:?--guard needs a branch}" base="${2:?--guard needs a base ref}" lane rc=0 wp=""
  local labelled=0 pr="${LG_PR:-}" author="${LG_AUTHOR:-}"
  # LG_LABELS: the PR's labels, one per line (lane-guard.yml reads them from the API at run time).
  if printf '%s\n' "${LG_LABELS:-}" | grep -Fxq seam; then labelled=1; fi
  wp="$(seam_of "$branch")" || wp=""
  lane="$(lane_of "$branch")" || rc=$?
  case "$rc" in
    0) ;;
    1)
      # L0-WP01o: every branch is judged. One that is not feat/v60-* has no lane and owns no file:
      # only the '*' process files, unless a seam (pr-<number> rows) lists the path. A dependabot or
      # renovate branch opened by that same bot (the author login comes from the API, the branch
      # name alone proves nothing) may also change lockfiles.
      lane=none
      if [[ "$branch" =~ ^(dependabot|renovate)/ && "$author" == "${BASH_REMATCH[1]}[bot]" ]]; then
        lane=bot; BOT_KIND=deps
      elif [[ "$branch" =~ ^bot/lq-ratchet-[0-9a-f]{12}$ && "$author" == "github-actions[bot]" ]]; then
        lane=bot; BOT_KIND=lq-record
      fi
      # The branch is PR-controlled text and is not printed here (before the command pause).
      echo "no lane: the branch is not a feat/v60-* lane branch; it owns no file (seam rows for its PR aside)"
      ;;
    *) echo "::error::v60 branch name must be feat/v60-l<N>-wpNN-<slug> (L0_INTEGRATION_SEAMS 3.6)"; return 1 ;;
  esac
  if [[ $labelled -eq 1 && -z "$wp" && "$lane" != none && "$lane" != bot ]]; then
    echo "::error::label 'seam' is reserved for L0 seam branches feat/v60-l0-wp01..wp10[a-z]-<slug> and branches with no lane; remove it"
    return 1
  fi
  echo "lane: $lane"
  use_map v60
  # The seam key: the WP for an L0 seam branch, pr-<number> for a branch with no lane.
  local key=""
  if [[ -n "$wp" ]]; then key="$wp"
  elif [[ "$lane" == none || "$lane" == bot ]] && [[ "$pr" =~ ^[1-9][0-9]*$ ]]; then key="pr-$pr"; fi
  # (a) branch, (b) label, (d) characterization green; (c) is the allowlist, applied per file.
  local seam=0
  if [[ -n "$wp" || ( $labelled -eq 1 && ( "$lane" == none || "$lane" == bot ) ) ]]; then
    if [[ $labelled -eq 0 ]]; then
      echo "seam: $wp has no 'seam' label, so other lanes' files are not exempt"
    elif [[ -z "$key" ]]; then
      echo "::warning::seam: exemption withheld: no PR number for a branch with no lane"
    elif [[ "${LG_CHARACTERIZATION:-}" != success ]]; then
      echo "::warning::seam: exemption withheld for $key: the seam characterization job is not green (${LG_CHARACTERIZATION:-no result})"
    else
      seam=1
    fi
  fi
  # Changed paths and allowlist rows are PR-controlled text: pause workflow commands while they print.
  local pause="" out=0
  if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
    pause="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
    echo "::stop-commands::$pause"
  fi
  if [[ $seam -eq 1 ]]; then
    if load_seam_allow "$key" "$base"; then SEAM_WP="$key"; else out=2; fi
  fi
  [[ $out -eq 0 ]] && { check_diff "$lane" "$base" "$branch" || out=$?; }
  [[ -n "$pause" ]] && echo "::$pause::"
  return "$out"
}

main() {
  if [[ "${1:-}" == "--selftest" ]]; then selftest; return; fi
  if [[ "${1:-}" == "--lane-of" ]]; then lane_of "${2:?--lane-of needs a branch name}"; return; fi
  if [[ "${1:-}" == "--seam-of" ]]; then seam_of "${2:?--seam-of needs a branch name}"; return; fi
  if [[ "${1:-}" == "--guard" ]]; then guard "${2:-}" "${3:-}"; return; fi
  if [[ "${1:-}" == "--map" ]]; then use_map "${2:?--map needs cx or v60}"; shift 2; fi
  local lane="${1:?usage: cx-ownership-check.sh [--map cx|v60] <lane> [base-ref] | --lane-of <branch> | --guard <branch> <base> | --selftest}"
  check_diff "$lane" "${2:-origin/main}"
}

# One owner decision on a specific PR head for a single minChainRev transition.
# No generic frozen path grant. The trusted base supplies this code in both events.
# Keep all other ownership, consensus, workflow, approval and release checks.
profile_0611_decision() {
  [[ "$1" == feat/v60-l0-wp56-chain-pin-0611 && "$2" =~ ^[0-9a-f]{40}$ &&
     "$DIFF_HEAD" =~ ^[0-9a-f]{40}$ && "$GITHUB_ACTIONS" == true &&
     "${REPO:-}" == CitrateNetwork/citrate-core && "${LG_PR:-}" =~ ^[1-9][0-9]*$ &&
     "${LG_AUTHOR:-}" == SaulBuilds && ( "${EVENT:-}" == pull_request || "${EVENT:-}" == merge_group ) ]] || return 1
  # -I excludes the checkout from Python's import path. Read Git objects, never
  # a checked-out script, credential, config file or PR-provided command.
  python3 -IB - "$DIFF_ROOT" "$1" "$2" "$DIFF_HEAD" "$LG_PR" <<'PY'
import json, re, subprocess, sys

root, branch, base, judged, number = sys.argv[1:]
repo = "CitrateNetwork/citrate-core"
path = "src-tauri/network/profiles.json"
old = "04cf01cf10c599e046b319a91a80639eb40d4492"
new = "1d1a38932c90125f98531efb5627e63b118bc30b"

def need(ok):
    if not ok:
        raise SystemExit(1)

def run(*args):
    return subprocess.check_output(args, cwd=root, stderr=subprocess.DEVNULL, timeout=30).decode().strip()

def git(*args):
    return run("git", "--no-replace-objects", *args)

def api(endpoint, *flags):
    return json.loads(run("gh", "api", "--hostname", "github.com", *flags, f"repos/{repo}/{endpoint}"))

def owner(user):
    return user["login"] == "SaulBuilds" and user["id"] == 150186062 and user["type"] == "User"

def source():
    pr = api(f"pulls/{number}")
    need(pr["number"] == int(number) and pr["state"] == "open" and pr["draft"] is False)
    need(owner(pr["user"]) and pr["base"]["ref"] == "main" and pr["head"]["ref"] == branch)
    need(pr["base"]["repo"]["full_name"] == pr["head"]["repo"]["full_name"] == repo)
    need(re.fullmatch("[0-9a-f]{40}", pr["head"]["sha"]))
    return pr["head"]["sha"]

try:
    need(git("rev-parse", judged + "^1") == base)
    for commit, blob in ((base, old), (judged, new)):
        need(git("ls-tree", commit, "--", path) == f"100644 blob {blob}\t{path}")
    cut = json.loads(git("show", judged + ":release/network-cut.json"))
    need(cut["profile"] == "genesis-2026-12" and cut["chainRev"] == "9a95422aded99bf86ad360a1f0a791e029313130")
    git("diff", "--quiet", base, judged, "--", ".agentile/v60-ownership.map",
        "scripts/cx-ownership-check.sh", ".github/workflows/lane-guard.yml",
        "release/chain-touch.json", "release/consensus-reviewers.json")
    head = source()
    git("merge-base", "--is-ancestor", base, head)
    need(git("rev-parse", head + "^{tree}") == git("rev-parse", judged + "^{tree}"))
    pages = api(f"issues/{number}/comments?per_page=100", "--paginate", "--slurp")
    marker = "core-0611-profile"
    decisions = [c for page in pages for c in page if c.get("user") and owner(c["user"])
                 and c["body"].startswith(marker)]
    # A later owner refusal, edited approval, missing record or stale SHA fails.
    decision = max(decisions, key=lambda c: int(c["id"]))
    need(decision["body"] == f"{marker} approve {repo}#{number} {head} {old} {new}")
    need(decision["created_at"] == decision["updated_at"] and not decision.get("performed_via_github_app"))
    need(source() == head)
    print(f"Owner minChainRev decision for {repo}#{number} at {head}, comment {int(decision['id'])}")
except (OSError, subprocess.SubprocessError, ValueError, TypeError, KeyError, AttributeError):
    raise SystemExit(1)
PY
}

# The diff between <base> and CX_DIFF_HEAD must stay inside <lane>'s owned set (current map).
check_diff() {
  local lane="$1" base="$2"
  local f st i list offenders=() changed=() statuses=() seamed=()
  # -z: paths arrive raw and NUL-delimited (no C-quoting of non-ASCII names, no newline splitting).
  # --no-renames: a rename lists both paths (D old, A new), so moving another lane's file out still
  # names it. --name-status: an added file (A) is absent at the base, which a 'create:' row needs.
  list="$(mktemp)"
  if ! (cd "$DIFF_ROOT" && { git diff -z --no-renames --name-status "${base}...${DIFF_HEAD}" >"$list" 2>/dev/null ||
    git diff -z --no-renames --name-status "$base" "$DIFF_HEAD" >"$list" 2>/dev/null; }); then
    rm -f "$list"; echo "cannot diff against '$base' in $DIFF_ROOT" >&2; return 2
  fi
  while IFS= read -r -d '' st && IFS= read -r -d '' f; do
    if [[ -n "$f" ]]; then statuses+=("${st:0:1}"); changed+=("$f"); fi
  done <"$list"
  rm -f "$list"
  [[ ${#changed[@]} -eq 0 ]] && { echo "no changes vs $base — nothing to check"; return 0; }
  for ((i = 0; i < ${#changed[@]}; i++)); do
    f="${changed[i]}"
    if ! file_allowed "$lane" "$f" "${statuses[i]}"; then
      if [[ "$MAP_NAME" == v60 && "$lane" == l0 && "$f" == src-tauri/network/profiles.json &&
            "${statuses[i]}" == M && "${3:-}" != "" && "${GITHUB_ACTIONS:-}" == true ]] &&
         profile_0611_decision "$3" "$base"; then
        continue
      fi
      if [[ "$MAP_NAME" == v60 ]]; then offenders+=("$f (owner: $(v60_owner "$f"))"); else offenders+=("$f"); fi
    elif [[ "$ALLOWED_BY" == seam ]]; then
      seamed+=("$f (owner: $(v60_owner "$f"))")
    fi
  done
  if [[ ${#seamed[@]} -gt 0 ]]; then
    echo "seam exemption ($SEAM_WP): other lanes' files listed in $SEAM_ALLOW:"
    printf '  %s\n' "${seamed[@]}"
  fi
  if [[ ${#offenders[@]} -gt 0 ]]; then
    echo "OWNERSHIP VIOLATION — lane '$lane' touched files it does not own (race risk):" >&2
    printf '  %s\n' "${offenders[@]}" >&2
    if [[ "$MAP_NAME" == v60 ]]; then
      if [[ "$lane" == none || "$lane" == bot ]]; then
        echo "Fix: use the owning lane's feat/v60-l<N>-wpNN-<slug> branch, or carry the 'seam' label with .agentile/v60-seams.allow rows 'pr-<this PR number> <path>' (L0-WP01o)." >&2
      else
        echo "Fix: move the change into the owning lane, or ask L0 for a seam PR (L0_INTEGRATION_SEAMS §2)." >&2
      fi
    else
      echo "Fix: move the change into the owning lane, or open a serialized spine-PR (01 §5.2)." >&2
    fi
    return 1
  fi
  local IFS=,
  echo "ownership OK — lane '$lane' diff vs $base is within its owned set (${changed[*]})"
}
main "$@"
