#!/usr/bin/env bash
# created: 2026-11-30 | branch: feat/v60-l0-wp16-unfinished-registry
# author: Larry Klosowski (L0 lane; Claude Opus 5.5)
# status: active
#
#   scripts/ci/judge-base.sh <event> <event base sha> <ref>
#
# Prints the commit a diff-based lint (copy lint, unfinished registry) judges HEAD against, so only
# lines the change itself adds are judged:
#   pull_request  the merge commit's first parent (the base it was merged into; base.sha can be older)
#   merge_group   the event base (the queue's base)
#   push to refs/heads/main     the event base (event.before)
#   push to any other ref       the merge base of HEAD and origin/main (fetched first when possible).
#                 Only the local pre-push gate replays such a push (ci.yml runs push on main only);
#                 judging it against the branch's old head read every line a merge of main brought
#                 in as the branch's own (incident 2026-11-30, every lane's merges refused).
# Anything else: the event base. Prints nothing when there is no base (the lint then runs whole).
set -uo pipefail
EVENT="${1:-}"; BASE="${2:-}"; REF="${3:-}"
ZERO=0000000000000000000000000000000000000000
case "$EVENT" in
  pull_request)
    git cat-file -p HEAD | awk '/^parent /{print $2; exit}'
    ;;
  push)
    if [ "$REF" != "refs/heads/main" ]; then
      # Main as it is now (a stale FETCH_HEAD from another fetch is never used), else the local
      # origin/main.
      fresh=""
      git fetch --quiet --no-tags origin main 2>/dev/null && fresh="$(git rev-parse --verify --quiet FETCH_HEAD)"
      for m in $fresh refs/remotes/origin/main; do
        if git cat-file -e "$m^{commit}" 2>/dev/null && mb="$(git merge-base HEAD "$m" 2>/dev/null)" && [ -n "$mb" ]; then
          echo "$mb"; exit 0
        fi
      done
    fi
    [ -n "$BASE" ] && [ "$BASE" != "$ZERO" ] && echo "$BASE"
    ;;
  *)
    [ -n "$BASE" ] && [ "$BASE" != "$ZERO" ] && echo "$BASE"
    ;;
esac
exit 0
